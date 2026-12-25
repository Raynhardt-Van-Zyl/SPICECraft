mod fet;
mod globals;
mod grid;
mod models;

pub use grid::ParameterStep;

use fet::FetBinding;
use globals::GlobalBindings;
use models::ModelBindings;

use super::{
    assembler::{assemble_checked, assemble_with_trial, behavioral::BehavioralSignal},
    fault::{Checked, Fault, Place},
    AssemblyResult, ComponentKind, ComponentPayload, ControlSpec, NetlistDocument, ResistorSpec,
    SwitchControlSpec,
};
use crate::{
    expression::{affine::uses_circuit_references, EvalContext, Expr},
    parser::{
        parser::{origin::Origin, source::message_of},
        NetlistParser,
    },
    Result, SpicError,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A native netlist with retained expressions for DC parameter trials.
///
/// The nominal document remains usable when some constructs prevent a sweep.
#[derive(Clone, Debug)]
pub struct PreparedNetlist {
    document: NetlistDocument,
    origin: Arc<Origin>,
    step: std::result::Result<Option<ParameterStep>, String>,
    bindings: std::result::Result<Bindings, String>,
    malformed_analysis: Option<String>,
}

impl PreparedNetlist {
    pub(crate) fn from_parsed(
        document: NetlistDocument,
        origin: Origin,
        declarations: std::result::Result<Vec<Vec<String>>, String>,
        step: std::result::Result<Option<ParameterStep>, String>,
        malformed_analysis: Option<String>,
        temperature_operand: Option<String>,
    ) -> Self {
        let bindings = declarations.and_then(|declarations| {
            Bindings::compile(&document, declarations, temperature_operand.as_deref()).map_err(
                |fault| match fault.place.is_some() || fault.model.is_some() {
                    true => message_of(&origin.locate(&document, fault)),
                    false => message_of(&fault.error),
                },
            )
        });
        Self {
            document,
            origin: Arc::new(origin),
            step,
            bindings,
            malformed_analysis,
        }
    }

    /// Say where the card at fault was written.
    pub(crate) fn locate(&self, fault: Fault) -> SpicError {
        self.origin.locate(&self.document, fault)
    }

    /// Say which card the run of this analysis could not use.
    pub(crate) fn locate_run(&self, analysis: Option<usize>, error: SpicError) -> SpicError {
        self.origin.locate_run(&self.document, analysis, error)
    }

    /// Point at the card of an analysis or a report.
    pub(crate) fn locate_analysis(&self, analysis: usize, error: SpicError) -> SpicError {
        self.origin.locate_analysis(analysis, error)
    }

    pub(crate) fn assemble(&self) -> Result<AssemblyResult> {
        assemble_checked(&self.document).map_err(|fault| self.locate(fault))
    }

    pub(crate) fn validate_inferred_analysis(&self) -> Result<()> {
        if let Some(message) = &self.malformed_analysis {
            return Err(SpicError::Analysis(message.clone()));
        }
        Ok(())
    }

    /// Returns the nominal typed document.
    pub fn document(&self) -> &NetlistDocument {
        &self.document
    }

    /// Drops the original source text while keeping the compiled sweep operands.
    pub fn without_source_text(mut self) -> Self {
        self.document.source_text = String::new();
        self
    }

    /// Returns the parsed parameter step or its diagnostic if the directive was invalid.
    pub fn parameter_step(&self) -> Result<Option<&ParameterStep>> {
        self.step
            .as_ref()
            .map(Option::as_ref)
            .map_err(|message| SpicError::Analysis(message.clone()))
    }

    pub(crate) fn validate_target(&self, name: &str) -> Result<()> {
        self.target_bindings(name).map(|_| ())
    }

    pub(crate) fn assemble_trial(&self, name: &str, value: f64) -> Result<AssemblyResult> {
        let bindings = self.target_bindings(name)?;
        if !value.is_finite() {
            return Err(SpicError::Analysis(format!(
                "parameter sweep value for '{name}' must be finite"
            )));
        }

        self.assemble_bound(bindings, name, value)
            .map_err(|fault| self.locate(fault))
    }

    fn assemble_bound(
        &self,
        bindings: &Bindings,
        name: &str,
        value: f64,
    ) -> Checked<AssemblyResult> {
        let context = bindings
            .globals
            .trial_context(&self.document, name, value)?;
        let trial_error = |index: usize, error: &str| {
            let error = trial_error(&self.document.components[index].name, error);
            Fault::from(error).at(|| Some(Place::Component(index)))
        };
        let temperature_c = bindings
            .temperature
            .as_ref()
            .map(|expr| {
                finite_value(expr, &context)
                    .filter(|&c| c > -273.15)
                    .ok_or_else(|| {
                        let message =
                            "parameter sweep .TEMP must be finite and above absolute zero";
                        Fault::from(SpicError::Analysis(message.into()))
                            .at(|| Some(Place::Temperature))
                    })
            })
            .transpose()?;

        let mut overrides = HashMap::new();
        for (index, expression, initial) in &bindings.passives {
            let component = &self.document.components[*index];
            let value = finite_value(expression, &context)
                .ok_or_else(|| trial_error(*index, "passive value has no finite result"))?;
            if component.kind == ComponentKind::Resistor {
                if value == 0.0 {
                    return Err(trial_error(*index, "resistance must not be zero"));
                }
            } else if value < 0.0 {
                return Err(trial_error(
                    *index,
                    "capacitance or inductance must be nonnegative",
                ));
            }
            let initial = initial
                .as_ref()
                .map(|ic| {
                    finite_value(ic, &context)
                        .ok_or_else(|| trial_error(*index, "IC has no finite result"))
                })
                .transpose()?;
            let payload = match initial {
                Some(initial_condition) => ComponentPayload::InitializedPassive {
                    value,
                    initial_condition,
                },
                None => ComponentPayload::Passive { value },
            };
            overrides.insert(*index, payload);
        }

        for binding in &bindings.resistors {
            let index = binding.index;
            let evaluate = |expr: &Expr| {
                finite_value(expr, &context)
                    .ok_or_else(|| trial_error(index, "resistor expression has no finite result"))
            };
            let value = evaluate(&binding.value)?;
            if value == 0.0 {
                return Err(trial_error(index, "resistance must not be zero"));
            }
            overrides.insert(
                binding.index,
                ComponentPayload::TemperatureResistor(ResistorSpec {
                    value,
                    model: binding.model.clone(),
                    tc1: binding.tc1.as_ref().map(evaluate).transpose()?,
                    tc2: binding.tc2.as_ref().map(evaluate).transpose()?,
                }),
            );
        }

        for (index, expression) in &bindings.drives {
            let component = &self.document.components[*index];
            let value = finite_value(expression, &context)
                .ok_or_else(|| trial_error(*index, "source value or gain has no finite result"))?;
            let mut payload = component.payload.clone();
            match &mut payload {
                ComponentPayload::IndependentSource { signal } => signal.dc_value = value,
                ComponentPayload::ControlledSource { gain, .. } => *gain = value,
                _ => return Err(trial_error(*index, "invalid source binding")),
            }
            overrides.insert(*index, payload);
        }

        for binding in &bindings.fets {
            binding.evaluate(&context, &mut overrides)?;
        }

        let mut behavioral = HashMap::new();
        for (index, signal) in &bindings.behavioral {
            let expression = signal_expression(signal)?;
            expression
                .validate_behavioral(&context.params)
                .map_err(|error| trial_error(*index, &error))?;
            if !uses_circuit_references(expression) && finite_value(expression, &context).is_none()
            {
                return Err(trial_error(
                    *index,
                    "behavioral expression has no finite DC result",
                ));
            }
            behavioral.insert(*index, signal.clone());
        }

        let values = TrialValues {
            models: bindings.models.evaluate(&self.document.models, &context)?,
            params: context.params,
            temperature_c,
            overrides,
            behavioral,
        };
        assemble_with_trial(&self.document, Some(&values))
    }

    fn target_bindings(&self, name: &str) -> Result<&Bindings> {
        let bindings = self
            .bindings
            .as_ref()
            .map_err(|error| SpicError::Analysis(error.clone()))?;
        let normalized = name.to_uppercase();
        if !self.document.parameters.scalars.contains_key(&normalized) {
            return Err(SpicError::Analysis(format!(
                "parameter sweep target '{name}' is not declared"
            )));
        }
        if !bindings.targets.contains(&normalized) {
            return Err(SpicError::Analysis(format!(
                "parameter sweep target '{name}' is not used by a supported component"
            )));
        }
        Ok(bindings)
    }
}

pub(super) struct TrialValues {
    pub(super) models: Option<Vec<super::ModelSpec>>,
    pub(super) params: HashMap<String, f64>,
    pub(super) temperature_c: Option<f64>,
    pub(super) overrides: HashMap<usize, ComponentPayload>,
    pub(super) behavioral: HashMap<usize, BehavioralSignal>,
}

#[derive(Clone, Debug)]
struct ResistorBinding {
    model: Option<String>,
    index: usize,
    value: Expr,
    tc1: Option<Expr>,
    tc2: Option<Expr>,
}

#[derive(Clone, Debug, Default)]
struct Bindings {
    globals: GlobalBindings,
    models: ModelBindings,
    fets: Vec<FetBinding>,
    temperature: Option<Expr>,
    drives: Vec<(usize, Expr)>,
    resistors: Vec<ResistorBinding>,
    passives: Vec<(usize, Expr, Option<Expr>)>,
    behavioral: Vec<(usize, BehavioralSignal)>,
    targets: HashSet<String>,
}

impl Bindings {
    fn compile(
        document: &NetlistDocument,
        declarations: Vec<Vec<String>>,
        temperature_operand: Option<&str>,
    ) -> Checked<Self> {
        let mut place = None;
        let mut bindings =
            Self::compile_operands(document, declarations, temperature_operand, &mut place)
                .map_err(|error| Fault::from(SpicError::Analysis(error)).at(|| place))?;
        let context = EvalContext {
            params: document.parameters.scalars.clone(),
            ..EvalContext::default()
        };
        bindings.models = ModelBindings::compile(document, &context, &mut bindings.targets)?;
        bindings.globals.include_dependencies(&mut bindings.targets);
        Ok(bindings)
    }

    /// Keep `place` at the card that an error would be about.
    fn compile_operands(
        document: &NetlistDocument,
        declarations: Vec<Vec<String>>,
        temperature_operand: Option<&str>,
        place: &mut Option<Place>,
    ) -> std::result::Result<Self, String> {
        if !document.subcircuits.is_empty() {
            return Err("parameter sweep does not support subcircuits".into());
        }

        let mut bindings = Self {
            globals: GlobalBindings::compile(document, declarations, place)?,
            ..Self::default()
        };
        let context = EvalContext {
            params: document.parameters.scalars.clone(),
            ..EvalContext::default()
        };
        if let Some(operand) = temperature_operand {
            *place = Some(Place::Temperature);
            let expression = NetlistParser::constant_expression(operand)
                .map_err(|error| format!("parameter sweep .TEMP: {error}"))?;
            if expression.evaluate_constant(&context).ok() != document.temperature_c {
                return Err("parameter sweep cannot reproduce the nominal .TEMP".into());
            }
            parameter_names(&expression, &mut bindings.targets);
            bindings.temperature = Some(expression);
        }
        for (index, component) in document.components.iter().enumerate() {
            *place = Some(Place::Component(index));
            let fields = fields_before_comment(&component.raw_fields);
            let unsupported = || {
                format!(
                    "parameter sweep does not support component '{}'",
                    component.name
                )
            };
            let mut compile = |operand: &str, expected: f64| {
                let expression = NetlistParser::constant_expression(operand)
                    .map_err(|error| format!("{}: {error}", unsupported()))?;
                if expression.evaluate_constant(&context).ok() != Some(expected) {
                    return Err(unsupported());
                }
                parameter_names(&expression, &mut bindings.targets);
                Ok(expression)
            };
            match (&component.kind, &component.payload) {
                (ComponentKind::Resistor, ComponentPayload::TemperatureResistor(spec)) => {
                    let fields = NetlistParser::resistor_operands(&fields, spec.model.as_deref())
                        .map_err(|error| error.to_string())?;
                    let value = compile(&fields.value, spec.value)?;
                    let mut coefficient =
                        |raw: Option<&str>, expected: Option<f64>| match (raw, expected) {
                            (None, None) => Ok(None),
                            (Some(raw), Some(value)) => compile(raw, value).map(Some),
                            _ => Err(unsupported()),
                        };
                    bindings.resistors.push(ResistorBinding {
                        model: spec.model.clone(),
                        index,
                        value,
                        tc1: coefficient(fields.tc1.as_deref(), spec.tc1)?,
                        tc2: coefficient(fields.tc2.as_deref(), spec.tc2)?,
                    });
                }
                (
                    ComponentKind::Resistor | ComponentKind::Capacitor | ComponentKind::Inductor,
                    ComponentPayload::Passive { value }
                    | ComponentPayload::InitializedPassive { value, .. },
                ) => {
                    let (operand, initial) = NetlistParser::passive_operands(&fields)
                        .map_err(|error| error.to_string())?;
                    let expression = compile(&operand, *value)?;
                    let initial = match (&component.payload, initial) {
                        (ComponentPayload::Passive { .. }, None) => None,
                        (
                            ComponentPayload::InitializedPassive {
                                initial_condition, ..
                            },
                            Some(ic),
                        ) => Some(compile(&ic, *initial_condition)?),
                        _ => return Err(unsupported()),
                    };
                    bindings.passives.push((index, expression, initial));
                }
                (
                    ComponentKind::VoltageSource | ComponentKind::CurrentSource,
                    ComponentPayload::IndependentSource { signal },
                ) => {
                    let Some(operand) = fields
                        .get(3..)
                        .and_then(NetlistParser::dc_source_operand)
                        .filter(|_| {
                            signal.waveform.is_none()
                                && signal.ac_magnitude == 0.0
                                && signal.ac_phase == 0.0
                                && signal.disto_f1.is_none()
                        })
                    else {
                        return Err(format!(
                            "parameter sweep requires a DC-only value for source '{}'",
                            component.name
                        ));
                    };
                    let expression = compile(&operand, signal.dc_value)?;
                    bindings.drives.push((index, expression));
                }
                (
                    ComponentKind::VoltageControlledVoltageSource
                    | ComponentKind::VoltageControlledCurrentSource
                    | ComponentKind::CurrentControlledVoltageSource
                    | ComponentKind::CurrentControlledCurrentSource,
                    ComponentPayload::ControlledSource { control, gain },
                ) => {
                    let start = match control {
                        ControlSpec::Voltage { .. } => 5,
                        ControlSpec::Current { .. } => 4,
                    };
                    let operand = fields.get(start..).ok_or_else(unsupported)?.join(" ");
                    let expression = compile(&operand, *gain)?;
                    bindings.drives.push((index, expression));
                }
                // Unparsed trailing instance options could contain hidden
                // dependencies. Only accept cards with fully bound operands.
                (ComponentKind::Diode, ComponentPayload::Diode { model: Some(_) })
                    if fields.len() == 4 => {}
                (ComponentKind::Bjt, ComponentPayload::Bjt { model: Some(_), .. })
                    if matches!(fields.len(), 5 | 6) => {}
                (
                    ComponentKind::VoltageControlledSwitch | ComponentKind::CurrentControlledSwitch,
                    ComponentPayload::Switch { control, .. }
                    | ComponentPayload::InitiallyOnSwitch { control, .. },
                ) => {
                    let plain = match control {
                        SwitchControlSpec::Voltage { .. } => 6,
                        SwitchControlSpec::Current { .. } => 5,
                    };
                    let flags = fields.get(plain..).ok_or_else(unsupported)?;
                    let known =
                        |s: &str| s.eq_ignore_ascii_case("ON") || s.eq_ignore_ascii_case("OFF");
                    if flags.len() > 1 || !flags.iter().all(|flag| known(flag)) {
                        return Err(unsupported());
                    }
                }
                (ComponentKind::Jfet | ComponentKind::Mosfet, _) => {
                    bindings.fets.push(FetBinding::compile(
                        index,
                        component,
                        &fields,
                        &context,
                        &mut bindings.targets,
                    )?);
                }
                (ComponentKind::BehavioralSource, ComponentPayload::Raw) => {
                    let [_, _, _, specification @ ..] = fields.as_slice() else {
                        return Err(unsupported());
                    };
                    let signal = BehavioralSignal::parse(specification, &context.params)
                        .map_err(|error| format!("{}: {error}", unsupported()))?;
                    let expression = signal_expression(&signal)
                        .map_err(|error| format!("{}: {error}", unsupported()))?;
                    parameter_names(expression, &mut bindings.targets);
                    bindings.behavioral.push((index, signal));
                }
                (_, ComponentPayload::Raw) if NetlistParser::is_polynomial(&fields) => {
                    let signal = BehavioralSignal::polynomial(&fields, &context.params)
                        .ok_or_else(unsupported)?
                        .map_err(|error| format!("{}: {error}", unsupported()))?;
                    let expression = signal_expression(&signal)
                        .map_err(|error| format!("{}: {error}", unsupported()))?;
                    parameter_names(expression, &mut bindings.targets);
                    bindings.behavioral.push((index, signal));
                }
                _ => return Err(unsupported()),
            }
        }
        Ok(bindings)
    }
}

fn fields_before_comment(fields: &[String]) -> Vec<&str> {
    let mut tokens = Vec::new();
    for field in fields {
        if let Some((token, _)) = field.split_once(';') {
            if !token.is_empty() {
                tokens.push(token);
            }
            break;
        }
        tokens.push(field.as_str());
    }
    tokens
}

fn signal_expression(signal: &BehavioralSignal) -> Result<&Expr> {
    match signal {
        BehavioralSignal::Voltage(expression) | BehavioralSignal::Current(expression) => {
            Ok(expression)
        }
        BehavioralSignal::Dc(_) => Err(SpicError::Analysis(
            "parameter sweep does not support behavioral DC operands".into(),
        )),
    }
}

fn parameter_names(expression: &Expr, names: &mut HashSet<String>) {
    match expression {
        Expr::Number(_) | Expr::VoltageAt(_) | Expr::CurrentAt(_) => {}
        Expr::Parameter(name) | Expr::Var(name) => {
            names.insert(name.clone());
        }
        Expr::Neg(arg) => parameter_names(arg, names),
        Expr::Func(name, arg) => {
            if name == "TIME" {
                names.insert(name.clone());
            }
            parameter_names(arg, names);
        }
        Expr::Add(left, right)
        | Expr::Sub(left, right)
        | Expr::Mul(left, right)
        | Expr::Div(left, right)
        | Expr::Pow(left, right)
        | Expr::Func2(_, left, right) => {
            parameter_names(left, names);
            parameter_names(right, names);
        }
        Expr::Func3(_, first, second, third) => {
            parameter_names(first, names);
            parameter_names(second, names);
            parameter_names(third, names);
        }
    }
}

fn finite_value(expression: &Expr, context: &EvalContext) -> Option<f64> {
    expression
        .evaluate(context)
        .filter(|value| value.is_finite())
}

fn trial_error(component: &str, error: &str) -> SpicError {
    SpicError::Analysis(format!("parameter sweep component '{component}': {error}"))
}
