pub(super) mod behavioral;
mod direct;
mod executable;
mod models;
mod mutual;
mod nodes;
mod sources;
mod subcircuits;

use super::{
    fault::{Checked, Fault, Place},
    parameter_sweep::TrialValues,
    AnalysisSpec, ComponentKind, ComponentPayload, NetlistDocument, SubcircuitBodySpec,
    SubcircuitPassiveKind,
};
use crate::{
    circuit::{
        elements::{Capacitor, Inductor, Resistor},
        Circuit,
    },
    parser::{AnalysisDirective, ControlBlock, NetlistParser},
    Result, SpicError,
};

pub struct AssemblyResult {
    pub circuit: Circuit,
    pub analyses: Vec<AnalysisSpec>,
    pub control_block: Option<ControlBlock>,
}

impl SubcircuitPassiveKind {
    /// Hierarchical and legacy executable cards retain their raw operands.
    /// Resolve models and instance coefficients just as for typed cards.
    fn add_card(
        self,
        circuit: &mut Circuit,
        name: &str,
        nodes: (usize, usize),
        fields: &[&str],
        params: &std::collections::HashMap<String, f64>,
        models: &models::ModelRegistry<'_>,
    ) -> Result<()> {
        let invalid = |err| SpicError::Circuit(format!("component '{name}': {err}"));
        let values = if self == Self::Resistor {
            let spec =
                NetlistParser::parse_resistor(fields, params, |key| models.contains_model(key))
                    .map_err(invalid)?;
            if spec.model.is_some() || spec.tc1.is_some() || spec.tc2.is_some() {
                circuit.add_element(Box::new(models.resistor(name, nodes, &spec)?));
                return Ok(());
            }
            (spec.value, None)
        } else {
            NetlistParser::parse_passive(fields, params).map_err(invalid)?
        };
        self.add_to_circuit(circuit, name, nodes, values)
    }

    // Use the same construction and validation for typed, hierarchical, and
    // source fallback paths. Device magnitudes and signed ICs are independent.
    fn add_to_circuit(
        self,
        circuit: &mut Circuit,
        name: &str,
        (p, n): (usize, usize),
        (value, initial): (f64, Option<f64>),
    ) -> Result<()> {
        if !value.is_finite() || initial.is_some_and(|ic| !ic.is_finite()) {
            return Err(SpicError::Circuit(format!(
                "component '{name}' requires a finite value and finite IC"
            )));
        }
        match self {
            Self::Resistor if initial.is_some() => {
                return Err(SpicError::Circuit(format!(
                    "resistor '{name}' does not support IC"
                )));
            }
            Self::Capacitor | Self::Inductor if value < 0.0 => {
                return Err(SpicError::Circuit(format!(
                    "'{name}' requires a nonnegative capacitance or inductance, got {value}"
                )));
            }
            Self::Resistor => circuit.add_element(Box::new(Resistor::new(name, p, n, value))),
            Self::Capacitor => circuit.add_element(Box::new(Capacitor {
                initial_voltage: initial,
                ..Capacitor::new(name, p, n, value)
            })),
            Self::Inductor => circuit.add_element(Box::new(Inductor {
                initial_current: initial,
                ..Inductor::new(name, p, n, value)
            })),
        };
        Ok(())
    }
}

pub fn assemble_document(document: &NetlistDocument) -> Result<AssemblyResult> {
    Ok(assemble_checked(document)?)
}

/// Like [`assemble_document`], and say which card an error is about.
pub(crate) fn assemble_checked(document: &NetlistDocument) -> Checked<AssemblyResult> {
    assemble_with_trial(document, None)
}

pub(super) fn assemble_with_trial(
    document: &NetlistDocument,
    trial: Option<&TrialValues>,
) -> Checked<AssemblyResult> {
    direct::assemble_typed_document(document, trial)
        .unwrap_or_else(|| Err(unsupported_document(document)))
}

/// The device code stamps each port on its own and never links the two ends.
pub(crate) fn unsupported_transmission_line(name: &str) -> SpicError {
    SpicError::Circuit(format!(
        "'{name}': transmission lines (T and O cards) are not supported"
    ))
}

fn unsupported_document(document: &NetlistDocument) -> Fault {
    let mut components = document.components.iter().enumerate();
    let Some((index, component)) = components
        .find(|(_, component)| !direct::supports_direct_assembly(component, &component.payload))
    else {
        return SpicError::Circuit("netlist contains no components".into()).into();
    };
    let name = &component.name;
    let expected = match component.kind {
        // Inside a definition the generic diode needs no model name.
        ComponentKind::Diode => 4,
        _ => SubcircuitBodySpec::parse(name).map_or(0, |card| card.kind.minimum_fields()),
    };
    let actual = component.raw_fields.len();
    let error = SpicError::Circuit(if (1..expected).contains(&actual) {
        format!("'{name}' expects at least {expected} fields, got {actual}")
    } else {
        format!(
            "typed document contains component kinds or incomplete cards that cannot be assembled, starting with '{name}'"
        )
    });
    Fault::from(error).at(|| Some(Place::Component(index)))
}

/// Try the original source only if the typed assembler declines the document.
/// Once typed assembly starts, its validation errors are authoritative.
pub fn assemble_document_with_source_fallback(
    document: &NetlistDocument,
) -> Result<AssemblyResult> {
    if let Some(result) = direct::assemble_typed_document(document, None) {
        return Ok(result?);
    }

    let typed_error = unsupported_document(document).error;
    if document.source_text.trim().is_empty() {
        return Err(typed_error);
    }
    assemble_source_text(document).map_err(|source_error| {
        SpicError::Circuit(format!(
            "typed assembly failed ({typed_error}); source-text fallback failed ({source_error})"
        ))
    })
}

fn assemble_source_text(document: &NetlistDocument) -> Result<AssemblyResult> {
    let mut parser = NetlistParser::new(&document.source_text);
    // A source-only caller may have supplied no typed components at all.
    // Prefer native assembly so nested definitions and scoping are checked.
    let mut source = parser.parse_document()?;
    // Apply a caller's override before validating temperature-dependent
    // devices, including in a source-only fallback document.
    source.temperature_c = document.temperature_c.or(source.temperature_c);
    // Source-only documents inherit the parsed .IC cards. For a typed
    // document, even an explicitly cleared list replaces the source values.
    if !document.components.is_empty() || !document.initial_voltages.is_empty() {
        source
            .initial_voltages
            .clone_from(&document.initial_voltages);
    }
    if !source.subcircuits.is_empty() {
        // Keep hierarchical expansion native even alongside a legacy model-less diode.
        for component in &mut source.components {
            if component.kind == ComponentKind::Diode && component.raw_fields.len() == 3 {
                component.payload = ComponentPayload::Diode { model: None };
            }
        }
    }
    let mut result = if let Some(assembly) = direct::assemble_typed_document(&source, None) {
        assembly?
    } else {
        let parsed = parser.parse_executable(&source)?;
        // Legacy-only flat cards (e.g. a model-less diode) are valid, but the
        // legacy parser can also silently omit a malformed or unknown card.
        if !parsed
            .circuit
            .elements()
            .iter()
            .map(|e| e.get_name())
            .eq(source.components.iter().map(|c| c.name.as_str()))
        {
            return Err(SpicError::Circuit(
                "source fallback cannot assemble all components".into(),
            ));
        }
        AssemblyResult {
            circuit: parsed.circuit,
            analyses: parsed
                .analyses
                .into_iter()
                .map(AnalysisSpec::from)
                .collect(),
            control_block: parsed.control_block,
        }
    };
    if !document.analyses.is_empty() {
        result.analyses.clone_from(&document.analyses);
    }
    if document.control_block.is_some() {
        result.control_block.clone_from(&document.control_block);
    }
    Ok(result)
}

pub(crate) fn analysis_specs_to_directives(
    analyses: impl IntoIterator<Item = AnalysisSpec>,
) -> Vec<AnalysisDirective> {
    analyses.into_iter().map(AnalysisDirective::from).collect()
}
