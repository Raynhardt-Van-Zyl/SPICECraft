use super::types::*;
use super::{
    node_fields::split_ports,
    origin::{DefinitionOrigin, Origin},
    source::message_of,
    ControlBlock, NetlistParser,
};
use crate::circuit::is_ground;
use crate::expression::EvalContext;
use crate::netlist::{
    fault::Place,
    subcircuit::parameters::{declared_names, HEADER},
    ModelSpec, SubcircuitSpec,
};
use crate::{Result, SpicError};
use std::collections::{HashMap, HashSet};

pub(crate) struct NetlistCatalog {
    pub(crate) params: HashMap<String, f64>,
    pub(crate) temperature_c: Option<f64>,
    pub(super) temperature_operand: Option<String>,
    pub(crate) initial_voltages: Vec<(String, f64)>,
    pub(crate) subcircuit_defs: Vec<SubcircuitSpec>,
    pub(crate) control_block: Option<ControlBlock>,
    pub(crate) analyses: Vec<AnalysisDirective>,
    pub(crate) default_ac_source: Option<(f64, f64)>,
    pub(crate) models: Vec<ModelSpec>,
    pub(crate) parameter_declarations: std::result::Result<Vec<Vec<String>>, String>,
    pub(crate) step_directives: Vec<Vec<String>>,
    /// Why the analyses of the deck do not allow a parameter sweep.
    pub(crate) incompatible_step_analysis: Option<String>,
    pub(super) malformed_analysis: Option<String>,
    pub(super) origin: Origin,
}

impl<'a> NetlistParser<'a> {
    pub(crate) fn collect_catalog(&self) -> Result<NetlistCatalog> {
        let catalog = self.collect_catalog_impl(false, |_, model| Ok(model))?;
        if let Some(message) = catalog.malformed_analysis {
            return Err(SpicError::Parse(message));
        }
        Ok(catalog)
    }

    pub(super) fn collect_prepared_catalog(&self) -> Result<NetlistCatalog> {
        self.collect_catalog_impl(true, |_, model| Ok(model))
    }

    pub(super) fn collect_catalog_impl(
        &self,
        prepared: bool,
        review_model: impl FnMut(usize, ModelSpec) -> Result<ModelSpec>,
    ) -> Result<NetlistCatalog> {
        let mut card = None;
        self.read_catalog(prepared, review_model, &mut card)
            .map_err(|error| match card {
                Some(card) => self.locate(card, None, error),
                None => error,
            })
    }

    /// Keep `card` at the one that an error would be about.
    fn read_catalog(
        &self,
        prepared: bool,
        mut review_model: impl FnMut(usize, ModelSpec) -> Result<ModelSpec>,
        card: &mut Option<usize>,
    ) -> Result<NetlistCatalog> {
        let mut params: HashMap<String, f64> = HashMap::new();
        let mut subcircuit_defs = Vec::new();
        let mut subcircuit_lines: Vec<String> = Vec::new();
        let mut in_subckt = false;
        let mut current_subckt_name = String::new();
        let mut current_subckt_nodes: Vec<String> = Vec::new();
        let mut control_block: Option<ControlBlock> = None;
        let mut in_control = false;
        let mut control_lines: Vec<String> = Vec::new();
        let mut analyses: Vec<AnalysisDirective> = Vec::new();
        let mut disto_output = None;
        let mut default_ac_source: Option<(f64, f64)> = None;
        let mut model_lines = Vec::new();
        let mut temperature = None;
        let mut initial_conditions = Vec::new();
        let mut parameter_declarations = Ok(Vec::new());
        let mut step_directives = Vec::new();
        let mut incompatible_step_analysis = None;
        let mut malformed_analysis = None;
        let mut origin = Origin::new(self.source.clone());
        let mut definition = DefinitionOrigin::default();

        let lines = self.logical_lines()?;
        let title = lines.iter().position(|line| !line.trim().is_empty());
        for (index, line) in lines.iter().enumerate() {
            *card = Some(index);
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('*') {
                continue;
            }

            let upper = trimmed.to_uppercase();
            let keyword = upper.split_whitespace().next();
            let directive = upper
                .split(';')
                .next()
                .and_then(|line| line.split_whitespace().next());
            let sweep_keyword = directive.filter(|_| !in_control && !in_subckt);
            // The condition may follow without a space.
            let keyword_alone = directive.and_then(|name| name.split('(').next());
            if let Some(keyword) = keyword_alone.filter(|name| !in_control && changes_circuit(name))
            {
                return Err(SpicError::Parse(format!(
                    "unsupported directive '{keyword}' on line {}",
                    self.source.authored_line(index)
                )));
            }
            if !in_control && directive == Some(".IC") {
                if in_subckt {
                    return Err(SpicError::Parse(".IC must be a top-level directive".into()));
                }
                initial_conditions.push((index, trimmed));
                continue;
            }
            if !in_control && (keyword == Some(".TEMP") || sweep_keyword == Some(".TEMP")) {
                if in_subckt || temperature.is_some() {
                    return Err(SpicError::Parse(
                        "only one top-level .TEMP directive is supported".into(),
                    ));
                }
                let statement = trimmed.split(';').next().unwrap_or_default();
                let operands = super::lines::split_operands(&statement[5..], false)
                    .map_err(|message| SpicError::Parse(format!("invalid .TEMP: {message}")))?;
                let [operand] = operands.as_slice() else {
                    return Err(SpicError::Parse(
                        ".TEMP requires one temperature in °C".into(),
                    ));
                };
                temperature = Some((index, *operand));
                origin.temperature = Some((index, trimmed.to_owned()));
                continue;
            }
            let non_dc_analysis = sweep_keyword.filter(|keyword| {
                !matches!(keyword.trim_start_matches('.'), "OP" | "STEP")
                    && Self::is_analysis_directive(keyword)
            });
            if let Some(keyword) = sweep_keyword {
                if parameter_declarations.is_ok() {
                    if keyword == ".SUBCKT" {
                        parameter_declarations = Err(self.locate_message(
                            index,
                            format!(
                                "parameter sweep does not support subcircuits (found '{keyword}')"
                            ),
                        ));
                    } else if keyword.starts_with('.')
                        && !supports_parameter_sweep_directive(keyword)
                    {
                        parameter_declarations = Err(self.locate_message(
                            index,
                            format!("parameter sweep does not support directive '{keyword}'"),
                        ));
                    }
                }
            }
            if incompatible_step_analysis.is_none() {
                incompatible_step_analysis = non_dc_analysis.map(|keyword| {
                    self.locate_message(
                        index,
                        format!(
                            ".STEP PARAM supports DC operating-point analysis only (found '{keyword}')"
                        ),
                    )
                });
            }

            if keyword == Some(".PARAM") {
                if in_subckt {
                    subcircuit_lines.push(trimmed.to_string());
                    definition.body.push(index);
                    continue;
                }
                let operands = Self::parse_param_line(trimmed, &mut params)?;
                origin.parameters.push((index, trimmed.to_owned()));
                if let Ok(declarations) = &mut parameter_declarations {
                    if in_control {
                        parameter_declarations = Err(self.locate_message(
                            index,
                            "parameter sweeps do not support .PARAM inside .CONTROL".into(),
                        ));
                    } else if operands.is_empty() {
                        parameter_declarations = Err(self.locate_message(
                            index,
                            "parameter sweep requires a value in each .PARAM declaration".into(),
                        ));
                    } else {
                        declarations.push(operands);
                    }
                }
                continue;
            }

            if keyword == Some(".PRINT") && !in_control {
                let parts = Self::split_line_before_comment(trimmed);
                if parts
                    .get(1)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("DISTO"))
                {
                    let probe = parts[2..].join(" ");
                    let Some((node, _, "")) = Self::voltage_probe(&probe)
                        .filter(|(_, reference, _)| reference.is_none_or(is_ground))
                    else {
                        return Err(SpicError::Parse(".PRINT DISTO requires V(node)".into()));
                    };
                    if in_subckt || disto_output.is_some() {
                        return Err(SpicError::Parse(
                            "only one top-level .PRINT DISTO is supported".into(),
                        ));
                    }
                    disto_output = Some((index, node.to_owned()));
                    origin.disto_output = Some((index, trimmed.to_owned()));
                    continue;
                }
            }
            if let Some(
                directive @ (".STEP" | ".MEAS" | ".MEASURE" | ".FOUR" | ".PZ" | ".SENS" | ".DISTO"),
            ) = keyword
            {
                if in_control {
                    control_lines.push(trimmed.to_string());
                    continue;
                }
                if in_subckt {
                    return Err(SpicError::Parse(format!(
                        "{directive} must be a top-level directive"
                    )));
                }
                if directive == ".STEP" {
                    step_directives.push(directive_operands(trimmed));
                }
            }

            if in_control && directive == Some(".MODEL") && parameter_declarations.is_ok() {
                parameter_declarations = Err(self.locate_message(
                    index,
                    "parameter sweeps do not support .MODEL inside .CONTROL".into(),
                ));
            }
            if keyword == Some(".MODEL") || sweep_keyword == Some(".MODEL") {
                let definition = in_subckt.then_some(subcircuit_defs.len());
                model_lines.push((trimmed, index, definition));
                continue;
            }

            if let Some((magnitude, phase)) = Self::parse_legacy_ac_source(trimmed, &params) {
                // Unlike a word of a title, an expression cannot mean zero.
                let is_call = |value: &str| {
                    let mut names = value.match_indices('(');
                    names.any(|(at, _)| value[..at].ends_with(|c: char| c.is_alphanumeric()))
                };
                for value in Self::split_line(trimmed)
                    .iter()
                    .skip(1)
                    .take(2)
                    .filter(|_| title != Some(index))
                {
                    if value.starts_with(['{', '\'']) || is_call(value) {
                        Self::scalar_value(value, &params).map_err(|error| {
                            SpicError::Parse(format!(
                                "invalid value '{value}' on 'AC', line {}: {error}",
                                self.source.authored_line(index)
                            ))
                        })?;
                    }
                }
                default_ac_source = Some((magnitude, phase));
                continue;
            }

            match Self::parse_analysis_directive(trimmed, &params) {
                Ok(Some(directive)) => {
                    analyses.push(directive);
                    origin.analyses.push((index, trimmed.to_owned()));
                    continue;
                }
                Err(SpicError::Parse(message))
                    if matches!(sweep_keyword, Some(".AC" | ".TRAN" | ".TRANS")) =>
                {
                    if malformed_analysis.is_none() {
                        malformed_analysis = Some(self.locate_message(index, message));
                    }
                }
                Err(error) => return Err(error),
                Ok(None) => {}
            }
            if let Some(keyword) = non_dc_analysis.filter(|_| parameter_declarations.is_ok()) {
                parameter_declarations = Err(self.locate_message(
                    index,
                    format!(
                        "parameter sweep does not support malformed analysis directive '{keyword}'"
                    ),
                ));
            }

            if upper.starts_with(".CONTROL") {
                in_control = true;
                control_lines.clear();
                continue;
            }

            if upper.starts_with(".ENDC") {
                if in_control {
                    let mut cb = ControlBlock::new();
                    for ctrl_line in &control_lines {
                        if let Some(cmd) = ControlBlock::parse_command(ctrl_line) {
                            cb.commands.push(cmd);
                        }
                    }
                    control_block = Some(cb);
                }
                in_control = false;
                continue;
            }

            if in_control {
                control_lines.push(trimmed.to_string());
                continue;
            }

            if upper.starts_with(".SUBCKT") {
                if in_subckt {
                    return Err(SpicError::Parse(format!(
                        "nested .SUBCKT definition inside '{current_subckt_name}' is unsupported"
                    )));
                }
                let parts = Self::split_line_before_comment(trimmed);
                if parts.len() >= 2 {
                    in_subckt = true;
                    current_subckt_name = parts[1].to_string();
                    let (ports, defaults) = parts[2..].split_at(Self::port_count(&parts[2..]));
                    // Assembly refuses ports that cannot be split.
                    let ports = split_ports(ports).unwrap_or_else(|_| ports.to_vec());
                    current_subckt_nodes = ports.iter().map(|s| s.to_string()).collect();
                    subcircuit_lines.clear();
                    definition = DefinitionOrigin {
                        header: (index, trimmed.to_owned()),
                        ..DefinitionOrigin::default()
                    };
                    if !defaults.is_empty() {
                        let defaults = strip_params_keyword(&defaults.join(" ")).to_owned();
                        subcircuit_lines.push(format!("{HEADER} {defaults}"));
                        definition.body.push(index);
                    }
                }
                continue;
            }

            if upper.starts_with(".ENDS") || upper.starts_with(".ENDE") {
                if in_subckt {
                    subcircuit_defs.push(SubcircuitSpec::from_body_lines(
                        std::mem::take(&mut current_subckt_name),
                        std::mem::take(&mut current_subckt_nodes),
                        std::mem::take(&mut subcircuit_lines),
                    ));
                    origin.definitions.push(std::mem::take(&mut definition));
                    in_subckt = false;
                }
                continue;
            }

            if in_subckt && !trimmed.starts_with(';') {
                subcircuit_lines.push(trimmed.to_string());
                definition.body.push(index);
            }
        }
        *card = None;

        // A bare .MODEL in a prepared parameter deck has no model to
        // assemble. Record a sweep rejection while allowing the
        // nominal operating point. Never discard a named or malformed model.
        if prepared && (!params.is_empty() || !step_directives.is_empty()) {
            model_lines.retain(|(line, index, _)| {
                let named = !directive_operands(line).is_empty();
                if !named && parameter_declarations.is_ok() {
                    parameter_declarations = Err(self.locate_message(
                        *index,
                        "parameter sweep requires a name and device type in .MODEL".into(),
                    ));
                }
                named
            });
        }
        // Model values can reference globals declared later in the deck.
        // Resolve once for both the typed and source assembly paths.
        // Keep source order through review so strict diagnostics can recover
        // the original card, including continuation lines, in any scope.
        let locals = model_lines.iter().any(|(_, _, scope)| scope.is_some());
        let declared = if locals {
            declared_names(&subcircuit_defs).map_err(|fault| {
                if let Some(Place::Definition { name, card: at, .. }) = fault.place.as_deref() {
                    let mut specs = subcircuit_defs.iter();
                    let spec = specs.position(|spec| spec.name == *name);
                    let origin = spec.and_then(|index| origin.definitions.get(index));
                    *card = origin.and_then(|origin| origin.body.get((*at)?).copied());
                }
                fault.error
            })?
        } else {
            HashSet::new()
        };
        let context = EvalContext {
            params: params.clone(),
            ..EvalContext::default()
        };
        let parsed = Self::parse_models(
            model_lines
                .iter()
                .map(|&(line, _, scope)| (line, scope.is_some())),
            &context,
            &declared,
            |model, parsed| {
                let (line, index, _) = model_lines[model];
                let parsed = parsed.map_err(|(fragment, error)| {
                    let offset = line.substr_range(fragment).map(|range| range.start);
                    self.locate(index, offset, error)
                })?;
                review_model(model, parsed)
            },
        )?;
        let models = if !locals {
            origin.models = model_lines.iter().map(|&(_, index, _)| index).collect();
            parsed
        } else {
            let mut globals = Vec::new();
            for ((_, index, scope), model) in model_lines.into_iter().zip(parsed) {
                if let Some(definition) = scope {
                    *card = Some(index);
                    if let Some(origin) = origin.definitions.get_mut(definition) {
                        origin.models.push(index);
                    }
                    let definition = subcircuit_defs.get_mut(definition).ok_or_else(|| {
                        SpicError::Parse(format!(
                            "missing .ENDS after local model '{}' in '{current_subckt_name}'",
                            model.name
                        ))
                    })?;
                    definition.models.push(model);
                } else {
                    origin.models.push(index);
                    globals.push(model);
                }
            }
            globals
        };
        if let Some((index, node)) = disto_output {
            *card = Some(index);
            let mut sweeps = analyses.iter_mut().filter_map(|analysis| match analysis {
                AnalysisDirective::DistoSweep(sweep) => Some(sweep),
                _ => None,
            });
            let (Some(sweep), None) = (sweeps.next(), sweeps.next()) else {
                return Err(SpicError::Parse(
                    ".PRINT DISTO requires exactly one .DISTO sweep".into(),
                ));
            };
            sweep.reference_signal = Some(node);
        }
        let temperature_c = temperature
            .map(|(index, operand)| {
                *card = Some(index);
                let temperature = Self::scalar_value(operand, &params).map_err(|message| {
                    SpicError::Parse(format!("invalid .TEMP '{operand}': {message}"))
                })?;
                if !temperature.is_finite() || temperature <= -273.15 {
                    return Err(SpicError::Parse(format!(
                        ".TEMP '{operand}' must be finite and above absolute zero"
                    )));
                }
                Ok(temperature)
            })
            .transpose()?;
        let mut initial_voltages = Vec::new();
        for (index, line) in initial_conditions {
            *card = Some(index);
            let mut offsets = Vec::new();
            Self::parse_initial_voltages(line, &params, &mut initial_voltages, &mut offsets)?;
            let position = origin.initial_cards.len();
            origin.initial_cards.push((index, line.to_owned()));
            let entries = offsets.into_iter().map(|offset| (position, offset));
            origin.initial_voltages.extend(entries);
        }
        Ok(NetlistCatalog {
            params,
            temperature_c,
            temperature_operand: temperature.map(|(_, operand)| operand.to_owned()),
            initial_voltages,
            subcircuit_defs,
            control_block,
            analyses,
            default_ac_source,
            models,
            parameter_declarations,
            step_directives,
            incompatible_step_analysis,
            malformed_analysis,
            origin,
        })
    }

    /// Locate an error that only matters for some analyses.
    pub(super) fn locate_message(&self, card: usize, message: String) -> String {
        message_of(&self.locate(card, None, SpicError::Parse(message)))
    }
}

/// Remove the optional `PARAMS:` before the assignments of a `.SUBCKT` or
/// X card.
pub(crate) fn strip_params_keyword(text: &str) -> &str {
    match text.split_once(':') {
        Some((keyword, rest)) if keyword.trim().eq_ignore_ascii_case("PARAMS") => rest.trim(),
        _ => text,
    }
}

fn directive_operands(line: &str) -> Vec<String> {
    NetlistParser::split_line_before_comment(line)
        .into_iter()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

/// Ignoring one of these would solve another circuit.
fn changes_circuit(keyword: &str) -> bool {
    matches!(keyword, ".IF" | ".ELSEIF" | ".ELSE" | ".ENDIF" | ".GLOBAL")
}

fn supports_parameter_sweep_directive(keyword: &str) -> bool {
    matches!(
        keyword,
        ".PARAM" | ".MODEL" | ".TITLE" | ".ENDS" | ".ENDE" | ".CONTROL" | ".ENDC" | ".END"
    ) || NetlistParser::is_analysis_directive(keyword)
}
