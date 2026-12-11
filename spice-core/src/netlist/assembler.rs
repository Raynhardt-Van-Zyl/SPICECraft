pub(super) mod behavioral;
mod direct;
mod executable;
mod models;
mod nodes;
mod subcircuits;
pub(crate) mod transmission;

use super::{parameter_sweep::TrialValues, AnalysisSpec, NetlistDocument};
use crate::{
    circuit::Circuit,
    parser::{AnalysisDirective, ControlBlock, NetlistParser},
    Result, SpicError,
};

pub struct AssemblyResult {
    pub circuit: Circuit,
    pub analyses: Vec<AnalysisSpec>,
    pub control_block: Option<ControlBlock>,
}

pub fn assemble_document(document: &NetlistDocument) -> Result<AssemblyResult> {
    assemble_with_trial(document, None)
}

pub(super) fn assemble_with_trial(
    document: &NetlistDocument,
    trial: Option<&TrialValues>,
) -> Result<AssemblyResult> {
    if let Some(assembly_result) = direct::assemble_typed_document(document, trial) {
        return assembly_result;
    }

    Err(SpicError::Circuit(
        "typed document contains component kinds that are not directly assembled yet".to_string(),
    ))
}

pub fn assemble_document_with_source_fallback(
    document: &NetlistDocument,
) -> Result<AssemblyResult> {
    match assemble_document(document) {
        Ok(assembly_result) => Ok(assembly_result),
        Err(typed_error) if !document.source_text.trim().is_empty() => {
            assemble_source_text(document).map_err(|source_error| {
                SpicError::Circuit(format!(
                    "typed assembly failed ({typed_error}); source-text fallback failed ({source_error})"
                ))
            })
        }
        Err(error) => Err(error),
    }
}

fn assemble_source_text(document: &NetlistDocument) -> Result<AssemblyResult> {
    let mut parser = NetlistParser::new(&document.source_text);
    let parsed_netlist = parser.parse_executable()?;
    let analyses = if document.analyses.is_empty() {
        parsed_netlist
            .analyses
            .into_iter()
            .map(AnalysisSpec::from)
            .collect()
    } else {
        document.analyses.clone()
    };

    Ok(AssemblyResult {
        circuit: parsed_netlist.circuit,
        analyses,
        control_block: document
            .control_block
            .clone()
            .or(parsed_netlist.control_block),
    })
}

pub(crate) fn analysis_specs_to_directives(
    analyses: impl IntoIterator<Item = AnalysisSpec>,
) -> Vec<AnalysisDirective> {
    analyses.into_iter().map(AnalysisDirective::from).collect()
}
