mod assembly_filter;
pub(crate) mod catalog;
mod control;
mod directives;
mod lines;
mod models;
pub(crate) mod node_fields;
pub(crate) mod origin;
mod polynomial;
mod prepass;
mod resistors;
pub(crate) mod source;
mod sources;
pub(super) mod strict;
pub(crate) mod types;
mod values;

pub use control::{ControlBlock, ControlCommand};
pub use types::{AcSweep, AnalysisDirective, ParsedNetlist};

use crate::circuit::{is_ground, Circuit};
use crate::netlist::{
    analysis_specs_to_directives, assemble_checked, AnalysisSpec, ComponentKind, ComponentPayload,
    ComponentSpec, ControlSpec, ModelSpec, NetlistDocument, ParameterSet, PreparedNetlist,
    SwitchControlSpec,
};
use crate::{Result, SpicError};
use origin::Origin;
use source::{CardText, Source, SourceMap};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

pub struct NetlistParser<'a> {
    input: &'a str,
    lines: std::result::Result<Vec<Cow<'a, str>>, String>,
    source: Arc<Source>,
}

impl<'a> NetlistParser<'a> {
    pub fn new(input: &'a str) -> Self {
        Self::named(input, "")
    }

    /// Name the source in errors, for example by its path.
    pub(super) fn named(input: &'a str, source_name: &str) -> Self {
        let input = lines::without_byte_order_mark(input);
        Self::from_expanded(input, SourceMap::single(source_name))
    }

    fn from_expanded(input: &'a str, map: SourceMap) -> Self {
        let (lines, source) = Source::read(input, map);
        Self {
            input,
            lines,
            source: Arc::new(source),
        }
    }

    fn logical_lines(&self) -> Result<&[Cow<'a, str>]> {
        self.lines
            .as_deref()
            .map_err(|message| SpicError::Parse(message.clone()))
    }

    /// Say where a card was written. Prefer the offset of the wrong field.
    fn locate(&self, card: usize, offset: Option<usize>, error: SpicError) -> SpicError {
        let Ok(lines) = self.logical_lines() else {
            return error;
        };
        let card = CardText {
            card,
            text: &lines[card],
            scope: open_definition(&lines[..card]),
            instance: None,
        };
        self.source.locate(&card, offset, error)
    }

    // Share the title decision with the legacy assembler and its source prepasses.
    pub(crate) fn title_and_body(
        &self,
        params: &HashMap<String, f64>,
        is_model: &dyn Fn(&str) -> bool,
    ) -> Result<(&str, &[Cow<'a, str>])> {
        let lines = self.logical_lines()?;
        let first = first_line(lines);
        // Every line before the first card stands alone, so the index is also
        // that of the physical line. A title may contain `$` or `//`.
        let authored = |index: usize| match &lines[index] {
            Cow::Borrowed(_) => self.input.lines().nth(index).unwrap_or_default().trim(),
            Cow::Owned(joined) => joined.trim(),
        };
        for (index, line) in lines.iter().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(['*', ';']) {
                continue;
            }
            if line
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(".TITLE"))
            {
                let title = authored(index)[6..].trim();
                return Ok((
                    if title.is_empty() { "untitled" } else { title },
                    &lines[index + 1..],
                ));
            }
            if looks_like_title_line(line, first == Some(index), params, is_model) {
                return Ok((authored(index), &lines[index + 1..]));
            }
            break;
        }
        Ok(("untitled", lines))
    }

    pub fn parse(&mut self) -> Result<Circuit> {
        Ok(self.parse_full()?.circuit)
    }

    pub fn parse_with_controls(&mut self) -> Result<(Circuit, Option<ControlBlock>)> {
        let parsed = self.parse_full()?;
        Ok((parsed.circuit, parsed.control_block))
    }

    pub fn parse_document(&mut self) -> Result<NetlistDocument> {
        Ok(self.build_document(self.collect_catalog()?)?.0)
    }

    pub fn parse_prepared_document(&mut self) -> Result<PreparedNetlist> {
        self.prepare_catalog(self.collect_prepared_catalog()?)
    }

    fn prepare_catalog(&self, mut catalog: catalog::NetlistCatalog) -> Result<PreparedNetlist> {
        let declarations = std::mem::replace(&mut catalog.parameter_declarations, Ok(Vec::new()));
        let step = Self::prepare_parameter_step(&catalog.step_directives)
            .map_err(|message| {
                // Of two cards, the second one is too many.
                let mut steps = catalog.analyses.iter();
                let last = steps.rposition(|a| matches!(a, AnalysisDirective::Step(_)));
                match last.and_then(|last| catalog.origin.analyses.get(last)) {
                    Some((card, _)) => self.locate_message(*card, message),
                    None => message,
                }
            })
            .and_then(|step| match &catalog.incompatible_step_analysis {
                Some(message) if step.is_some() => Err(message.clone()),
                _ => Ok(step),
            });
        // A prepared parameter deck can still solve its nominal circuit. Preserve
        // its analysis diagnostic even when the original source is discarded.
        let malformed_analysis = catalog.malformed_analysis.take();
        let temperature_operand = catalog.temperature_operand.take();
        if catalog.params.is_empty() && matches!(step, Ok(None)) {
            if let Some(message) = malformed_analysis {
                return Err(SpicError::Parse(message));
            }
        }
        let (document, origin) = self.build_document(catalog)?;
        Ok(PreparedNetlist::from_parsed(
            document,
            origin,
            declarations,
            step,
            malformed_analysis,
            temperature_operand,
        ))
    }

    fn build_document(
        &self,
        catalog: catalog::NetlistCatalog,
    ) -> Result<(NetlistDocument, Origin)> {
        let mut origin = catalog.origin;
        // Preserve the physical source for editing and fallback assembly.
        // Keep the existing normalized line endings and omit the final newline.
        let mut source_text = self.input.replace("\r\n", "\n");
        if source_text.ends_with('\n') {
            source_text.pop();
        }
        let is_model = |name: &str| {
            let mut models = catalog.models.iter();
            models.any(|model| model.name.eq_ignore_ascii_case(name))
        };
        let (title, body) = self.title_and_body(&catalog.params, &is_model)?;
        for (definition, cards) in catalog.subcircuit_defs.iter().zip(&origin.definitions) {
            node_fields::check_definition(definition).map_err(|(body, error)| {
                let card = body.and_then(|body| cards.body.get(body));
                self.locate(*card.unwrap_or(&cards.header.0), None, error)
            })?;
        }

        let lines = self.logical_lines()?;
        let first = first_line(lines);
        let mut in_control_block = false;
        let mut in_subcircuit = false;
        let mut components = Vec::new();
        for (index, line) in lines.iter().enumerate().skip(lines.len() - body.len()) {
            let trimmed = line.trim();
            let upper = trimmed.to_uppercase();
            if upper.starts_with(".CONTROL") {
                in_control_block = true;
                continue;
            }
            if upper.starts_with(".ENDC") {
                in_control_block = false;
                continue;
            }
            if upper.starts_with(".SUBCKT") {
                in_subcircuit = true;
                continue;
            }
            if upper.starts_with(".ENDS") || upper.starts_with(".ENDE") {
                in_subcircuit = false;
                continue;
            }
            if in_control_block {
                continue;
            }
            if in_subcircuit {
                continue;
            }
            if Self::should_skip_assembly_line(trimmed, &catalog.params) {
                continue;
            }
            let fields = Self::split_line_before_comment(trimmed);
            let Some(&name) = fields.first() else {
                continue;
            };
            let fields = node_fields::device_fields(&fields, true, first == Some(index)).map_err(
                |(field, message)| {
                    let offset = line.substr_range(field).map(|range| range.start);
                    self.locate(index, offset, SpicError::Parse(message))
                },
            )?;
            let kind = ComponentKind::from_designator(name);
            let pins = component_pins(&kind, &fields);
            let payload = component_payload(&kind, &fields, &catalog.params, &catalog.models)
                .map_err(|error| self.locate(index, None, error))?;
            origin.components.push(index);
            components.push(ComponentSpec {
                name: name.to_string(),
                kind,
                pins,
                payload,
                raw_fields: fields.iter().map(|field| field.to_string()).collect(),
                source_line: trimmed.to_string(),
            });
        }
        if let Some((ac_magnitude, ac_phase)) = catalog.default_ac_source {
            if let Some(ComponentPayload::IndependentSource { signal }) =
                components.iter_mut().find_map(|component| {
                    matches!(
                        component.kind,
                        ComponentKind::VoltageSource | ComponentKind::CurrentSource
                    )
                    .then_some(&mut component.payload)
                })
            {
                if signal.ac_magnitude == 0.0 {
                    signal.ac_magnitude = ac_magnitude;
                    signal.ac_phase = ac_phase;
                }
            }
        }

        let document = NetlistDocument {
            title: title.to_string(),
            components,
            models: catalog.models,
            temperature_c: catalog.temperature_c,
            initial_voltages: catalog.initial_voltages,
            subcircuits: catalog.subcircuit_defs,
            analyses: catalog
                .analyses
                .into_iter()
                .map(AnalysisSpec::from)
                .collect(),
            control_block: catalog.control_block,
            parameters: ParameterSet {
                scalars: catalog.params,
            },
            source_text,
        };
        Ok((document, origin))
    }

    pub fn parse_full(&mut self) -> Result<ParsedNetlist> {
        let (document, origin) = self.build_document(self.collect_catalog()?)?;
        let assembly =
            assemble_checked(&document).map_err(|fault| origin.locate(&document, fault))?;
        Ok(ParsedNetlist {
            circuit: assembly.circuit,
            analyses: analysis_specs_to_directives(assembly.analyses),
            control_block: assembly.control_block,
        })
    }
}

/// The definition that is open behind these lines.
fn open_definition<'l>(lines: &'l [Cow<'_, str>]) -> Option<&'l str> {
    let mut open = None;
    for line in lines.iter().filter(|line| line.starts_with('.')) {
        let words = NetlistParser::split_line_before_comment(line);
        let keyword = words[0].to_ascii_uppercase();
        if keyword == ".SUBCKT" {
            open = words.get(1).copied();
        } else if keyword == ".ENDS" || keyword == ".ENDE" {
            open = None;
        }
    }
    open
}

/// Index of the first line with text, which ngspice takes as the title.
fn first_line(lines: &[Cow<'_, str>]) -> Option<usize> {
    lines.iter().position(|line| !line.trim().is_empty())
}

/// Whether the default import takes this name for a model of its own.
fn is_built_in(kind: &ComponentKind, name: &str) -> bool {
    let names: &[&str] = match kind {
        ComponentKind::Diode => &["D", "DIODE"],
        ComponentKind::Bjt => &["NPN", "PNP"],
        ComponentKind::Jfet => &["NJF", "NJFET", "JFET", "PJF", "PJFET"],
        ComponentKind::Mosfet => &["NMOS", "PMOS"],
        _ => &[],
    };
    names.iter().any(|known| name.eq_ignore_ascii_case(known))
}

fn looks_like_title_line(
    line: &str,
    first: bool,
    params: &HashMap<String, f64>,
    is_model: &dyn Fn(&str) -> bool,
) -> bool {
    use ComponentKind::*;

    let fields = if first {
        NetlistParser::split_line_before_comment(line)
    } else {
        NetlistParser::split_card_before_comment(line)
    };
    let Some(name) = fields.first() else {
        return false;
    };
    if name.starts_with('.') {
        return false;
    }
    let kind = ComponentKind::from_designator(name);
    // On the first line `Diode clamp test circuit` is a title, not a diode
    // with a default model. Read `( in out ) DX` like `in out DX`. If the
    // nodes are unclear, any declared model marks a card, whose check then
    // names them.
    let ungrouped = node_fields::split_card(&fields);
    let is_known = |field: &str| is_model(field) || is_built_in(&kind, field);
    let names_a_node_or_model = || {
        let words = fields.iter().skip(1);
        words
            .map(|field| field.trim_matches(['(', ')', ',']))
            .any(|field| is_ground(field) || is_known(field))
    };
    // `Mixer, 0 dB gain` and `Q1,Q2 pair` are titles, while `S1(in,out)` is a card.
    let is_word_list = |refused: &str| refused == *name && !name.contains('(');
    let undeclared = |model: usize| {
        first
            && !name.contains(|c: char| c.is_ascii_digit())
            && match &ungrouped {
                Ok(fields) => {
                    !fields.iter().take(model).any(|field| is_ground(field))
                        && !fields.get(model).is_some_and(|field| is_known(field))
                }
                Err(_) => !names_a_node_or_model(),
            }
    };
    // `(in,out)` counts as two nodes.
    let is_shorter = |count: usize| match &ungrouped {
        Ok(fields) if first => fields.len() < count,
        Err(refused) if first => {
            fields.len() < count && (is_word_list(refused) || !names_a_node_or_model())
        }
        _ => fields.len() < count,
    };
    // An incomplete switch is a title only on the first line, like
    // `S1 bank test circuit`. Otherwise its own check reports it.
    let is_switch_title =
        |count: usize| is_shorter(4) || first && is_shorter(count) && !names_a_node_or_model();
    // A subcircuit name may be any word. Prefer a possible device there.
    // Three-terminal BJTs omit the substrate pin.
    let operand = match kind {
        Unknown(_) => return true,
        SubcircuitInstance => return false,
        Bjt => return is_shorter(5) || undeclared(4) && undeclared(5),
        Jfet => return is_shorter(4) || undeclared(4) && undeclared(5),
        Diode => return is_shorter(4) || undeclared(3),
        Mosfet => return is_shorter(6) || undeclared(5),
        // `SW in out SWITCH` without controls stays closed.
        VoltageControlledSwitch => return is_switch_title(6) || undeclared(3) && undeclared(5),
        CurrentControlledSwitch => return is_switch_title(5) || undeclared(4),
        // Import refuses both lines. On the first line a card needs clear
        // evidence, so that `Two stage amplifier with feedback` is a title.
        LosslessTransmissionLine | LossyTransmissionLine if first => {
            return !is_line_card(&kind, ungrouped.as_ref().unwrap_or(&fields));
        }
        LossyTransmissionLine => return fields.len() < 5,
        // Two winding names identify a K card even if its coefficient is
        // missing or misspelled and none of the names contains a digit.
        MutualInductor
            if fields
                .get(1..3)
                .is_some_and(|coils| coils.iter().all(|name| name.starts_with(['L', 'l']))) =>
        {
            return false;
        }
        CurrentControlledCurrentSource | CurrentControlledVoltageSource => 4,
        VoltageControlledVoltageSource | VoltageControlledCurrentSource => 5,
        Resistor | Capacitor | Inductor | MutualInductor | BehavioralSource | VoltageSource
        | CurrentSource => 3,
        _ => return fields.len() < kind.pin_count_hint() + 2,
    };

    // Explicit identifiers and numbered nodes are strong evidence of a card,
    // even with a malformed value. Leave the diagnostic to the assembler.
    let Some(value) = fields.get(operand) else {
        return !name.contains(|c: char| c.is_ascii_digit()) && !fields.contains(&"0");
    };
    if fields[..operand]
        .iter()
        .any(|field| field.contains(|c: char| c.is_ascii_digit()))
    {
        return false;
    }
    let keywords: &[&str] = match kind {
        BehavioralSource => &["DC", "V", "I"],
        VoltageSource | CurrentSource => &[
            "DC", "AC", "DISTOF1", "DISTOF2", "SIN", "PULSE", "PWL", "EXP",
        ],
        _ => &[],
    };
    if keywords
        .iter()
        .any(|keyword| value.eq_ignore_ascii_case(keyword))
    {
        return false;
    }

    // An expression can span several fields (e.g. "ABS (1)" or "GAIN + V(in)").
    // Even malformed expressions should reach the component parser.
    if matches!(
        kind,
        BehavioralSource
            | Resistor
            | Capacitor
            | Inductor
            | VoltageControlledVoltageSource
            | VoltageControlledCurrentSource
            | CurrentControlledCurrentSource
            | CurrentControlledVoltageSource
    ) && fields[operand..]
        .iter()
        .any(|part| part.contains(['(', ')', '{', '}', '=', '+', '-', '*', '/', '^']))
    {
        return false;
    }

    // Preserve literals, expressions, globals (including forward declarations)
    // and the optional extra field before a passive's value.
    let is_value = |token: &str| {
        !token.trim_end_matches('.').chars().all(char::is_alphabetic)
            || token.eq_ignore_ascii_case("TIME")
            || params.contains_key(&token.to_uppercase())
    };
    !is_value(value)
        && !(matches!(kind, Resistor | Capacitor | Inductor)
            && fields.last().is_some_and(|last| is_value(last)))
}

/// Whether the first line of a deck describes a transmission line.
///
/// Titles can contain any word, so ask for a grounded port or for values.
fn is_line_card(kind: &ComponentKind, fields: &[&str]) -> bool {
    let Some(operands) = fields.get(5..) else {
        return false;
    };
    let keys: &[&str] = match kind {
        ComponentKind::LosslessTransmissionLine => &["Z0", "TD"],
        _ => &["LEN"],
    };
    // The key and its sign may be one field or two.
    let has_key = (0..operands.len()).any(|index| {
        let (key, rest) = operands[index].split_once('=').map_or_else(
            || (operands[index], operands.get(index + 1).copied()),
            |(key, _)| (key, Some("=")),
        );
        rest.is_some_and(|rest| rest.starts_with('='))
            && keys.iter().any(|name| name.eq_ignore_ascii_case(key))
    });
    let starts_a_value = |c: char| c.is_ascii_digit() || ".{'".contains(c);
    // One number can end a title, like `TL072 inverting amplifier with gain 10`.
    // Both kinds of line need two values.
    let has_values = operands.len() > 1
        && operands
            .iter()
            .all(|field| field.starts_with(starts_a_value));
    let is_grounded = is_ground(fields[2]) && is_ground(fields[4]);
    has_key || is_grounded || has_values
}

fn component_pins(kind: &ComponentKind, fields: &[&str]) -> Vec<String> {
    let pin_count = match kind {
        _ if NetlistParser::is_polynomial(fields) => 2,
        kind => kind.pin_count_hint(),
    };
    if pin_count == usize::MAX {
        let operands = fields.get(1..).unwrap_or_default();
        operands
            .iter()
            .take(NetlistParser::port_count(operands).saturating_sub(1))
            .map(|field| field.to_string())
            .collect()
    } else {
        fields
            .iter()
            .skip(1)
            .take(pin_count)
            .map(|field| field.to_string())
            .collect()
    }
}

fn component_payload(
    kind: &ComponentKind,
    fields: &[&str],
    parameters: &HashMap<String, f64>,
    models: &[ModelSpec],
) -> Result<ComponentPayload> {
    if let Some(source) = NetlistParser::polynomial_source(fields, parameters) {
        return source.map(|_| ComponentPayload::Raw);
    }
    Ok(match kind {
        ComponentKind::Resistor if fields.len() >= 4 => {
            let resistor = NetlistParser::parse_resistor(fields, parameters, |name| {
                models
                    .iter()
                    .any(|model| model.name.eq_ignore_ascii_case(name))
            })?;
            if resistor.model.is_none() && resistor.tc1.is_none() && resistor.tc2.is_none() {
                ComponentPayload::Passive {
                    value: resistor.value,
                }
            } else {
                ComponentPayload::TemperatureResistor(resistor)
            }
        }
        ComponentKind::Capacitor | ComponentKind::Inductor if fields.len() >= 4 => {
            match NetlistParser::parse_passive(fields, parameters)? {
                (value, Some(initial_condition)) => ComponentPayload::InitializedPassive {
                    value,
                    initial_condition,
                },
                (value, None) => ComponentPayload::Passive { value },
            }
        }
        ComponentKind::VoltageSource | ComponentKind::CurrentSource if fields.len() >= 4 => {
            let signal = NetlistParser::parse_independent_source(&fields[3..], parameters)
                .map_err(|err| SpicError::Parse(format!("source '{}': {err}", fields[0])))?;
            ComponentPayload::IndependentSource { signal }
        }
        ComponentKind::Diode if fields.len() >= 4 => ComponentPayload::Diode {
            model: fields.get(3).map(|model| model.to_uppercase()),
        },
        ComponentKind::Mosfet if fields.len() >= 6 => ComponentPayload::Mosfet {
            model: fields[5].to_uppercase(),
            parameters: NetlistParser::mosfet_instance(fields[0], &fields[6..], parameters)?,
        },
        ComponentKind::Bjt if fields.len() >= 5 => {
            let substrate = if fields.len() == 5 { "0" } else { fields[4] };
            ComponentPayload::Bjt {
                substrate: substrate.to_string(),
                model: fields.last().map(|model| model.to_uppercase()),
            }
        }
        ComponentKind::Jfet if fields.len() >= 4 => {
            NetlistParser::jfet_instance(fields[0], &fields[4..], parameters)?
        }
        ComponentKind::VoltageControlledVoltageSource
        | ComponentKind::VoltageControlledCurrentSource
            if fields.len() >= 6 =>
        {
            ComponentPayload::ControlledSource {
                control: ControlSpec::Voltage {
                    positive: fields[3].to_string(),
                    negative: fields[4].to_string(),
                },
                gain: NetlistParser::parse_controlled_gain(fields, 5, parameters)?,
            }
        }
        ComponentKind::CurrentControlledCurrentSource
        | ComponentKind::CurrentControlledVoltageSource
            if fields.len() >= 5 =>
        {
            ComponentPayload::ControlledSource {
                control: ControlSpec::Current {
                    source: fields[3].to_string(),
                },
                gain: NetlistParser::parse_controlled_gain(fields, 4, parameters)?,
            }
        }
        ComponentKind::VoltageControlledSwitch if fields.len() >= 6 => {
            let control = SwitchControlSpec::Voltage {
                positive: fields[3].to_string(),
                negative: fields[4].to_string(),
            };
            NetlistParser::switch_payload(fields, 5, control)
        }
        ComponentKind::CurrentControlledSwitch if fields.len() >= 5 => {
            let control = SwitchControlSpec::Current {
                source: fields[3].to_string(),
            };
            NetlistParser::switch_payload(fields, 4, control)
        }
        ComponentKind::LosslessTransmissionLine if fields.len() >= 6 => {
            ComponentPayload::TransmissionLine {
                characteristic_impedance: Some(NetlistParser::eval_param_value(
                    fields[5], parameters,
                )),
                delay: fields
                    .get(6)
                    .map(|delay| NetlistParser::eval_param_value(delay, parameters)),
            }
        }
        ComponentKind::LossyTransmissionLine if fields.len() >= 5 => {
            let line_params = NetlistParser::parse_lossy_line_params(&fields[5..], parameters);
            ComponentPayload::LossyTransmissionLine {
                resistance: line_params.resistance,
                inductance: line_params.inductance,
                conductance: line_params.conductance,
                capacitance: line_params.capacitance,
                delay: line_params.delay,
                length: line_params.length,
            }
        }
        ComponentKind::MutualInductor => {
            let coupling = NetlistParser::parse_coupling(fields, parameters)?;
            ComponentPayload::MutualInductor {
                primary: fields[1].to_string(),
                secondary: fields[2].to_string(),
                coupling,
            }
        }
        _ => ComponentPayload::Raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple_circuit() {
        let netlist = r#"
* Simple RC circuit
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;
        let mut parser = NetlistParser::new(netlist);
        let circuit = parser.parse().unwrap();
        assert!(circuit.node_count() >= 3);
        assert!(!circuit.elements().is_empty());
    }

    #[test]
    fn test_parse_value() {
        assert!((NetlistParser::parse_value("1k") - 1000.0).abs() < 1e-10);
        assert!((NetlistParser::parse_value("1u") - 1e-6).abs() < 1e-10);
        assert!((NetlistParser::parse_value("1.5k") - 1500.0).abs() < 1e-10);
    }

    #[test]
    fn test_parse_subcircuit() {
        let netlist = r#"
* Subcircuit test
.SUBCKT INV in out
R1 in vdd 10k
R2 out 0 10k
.ENDS

X1 input output INV
V1 vdd 0 DC 5
"#;
        let mut parser = NetlistParser::new(netlist);
        let circuit = parser.parse().unwrap();
        println!(
            "Nodes: {}, Elements: {}",
            circuit.node_count(),
            circuit.elements().len()
        );
        assert!(circuit.node_count() >= 3);
        assert!(!circuit.elements().is_empty());
    }

    #[test]
    fn test_parse_with_params() {
        let netlist = r#"
* Parameter test
.PARAM RVAL=1k
.PARAM CVAL={RVAL*2}

R1 input output {RVAL}
C1 output 0 {CVAL}
V1 input 0 DC 5
"#;
        let mut parser = NetlistParser::new(netlist);
        let circuit = parser.parse().unwrap();
        println!(
            "Nodes: {}, Elements: {}",
            circuit.node_count(),
            circuit.elements().len()
        );
        assert!(circuit.node_count() >= 3);
        assert!(!circuit.elements().is_empty());
    }
}
