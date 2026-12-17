use super::types::*;
use super::{ControlBlock, NetlistParser};
use crate::netlist::{ModelSpec, SubcircuitSpec};
use crate::{Result, SpicError};
use std::collections::HashMap;

pub(crate) struct NetlistCatalog {
    pub(crate) params: HashMap<String, f64>,
    pub(crate) subcircuit_defs: Vec<SubcircuitSpec>,
    pub(crate) control_block: Option<ControlBlock>,
    pub(crate) analyses: Vec<AnalysisDirective>,
    pub(crate) default_ac_source: Option<(f64, f64)>,
    pub(crate) models: Vec<ModelSpec>,
    pub(crate) parameter_declarations: std::result::Result<Vec<Vec<String>>, String>,
    pub(crate) step_directives: Vec<Vec<String>>,
    pub(crate) incompatible_step_analysis: Option<String>,
    pub(super) malformed_analysis: Option<String>,
}

impl<'a> NetlistParser<'a> {
    pub(crate) fn collect_catalog(&self) -> Result<NetlistCatalog> {
        let catalog = self.collect_catalog_impl(false)?;
        if let Some(message) = catalog.malformed_analysis {
            return Err(SpicError::Parse(message));
        }
        Ok(catalog)
    }

    pub(super) fn collect_prepared_catalog(&self) -> Result<NetlistCatalog> {
        self.collect_catalog_impl(true)
    }

    fn collect_catalog_impl(&self, prepared: bool) -> Result<NetlistCatalog> {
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
        let mut default_ac_source: Option<(f64, f64)> = None;
        let mut model_lines = Vec::new();
        let mut parameter_declarations = Ok(Vec::new());
        let mut step_directives = Vec::new();
        let mut incompatible_step_analysis = None;
        let mut malformed_analysis = None;

        for line in self.lines.iter() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('*') {
                continue;
            }

            let upper = trimmed.to_uppercase();
            let keyword = upper.split_whitespace().next();
            let sweep_keyword = upper
                .split(';')
                .next()
                .and_then(|line| line.split_whitespace().next())
                .filter(|_| !in_control && !in_subckt);
            let non_dc_analysis = sweep_keyword.filter(|keyword| {
                !matches!(keyword.trim_start_matches('.'), "OP" | "STEP")
                    && Self::is_analysis_directive(keyword)
            });
            if let Some(keyword) = sweep_keyword {
                if parameter_declarations.is_ok() {
                    if matches!(keyword, ".MODEL" | ".SUBCKT") {
                        parameter_declarations = Err(format!(
                            "parameter sweep does not support models or subcircuits (found '{keyword}')"
                        ));
                    } else if keyword.starts_with('.')
                        && !supports_parameter_sweep_directive(keyword)
                    {
                        parameter_declarations = Err(format!(
                            "parameter sweep does not support directive '{keyword}'"
                        ));
                    }
                }
            }
            if incompatible_step_analysis.is_none() {
                incompatible_step_analysis = non_dc_analysis.map(str::to_owned);
            }

            if keyword == Some(".PARAM") {
                if in_subckt {
                    return Err(SpicError::Parse(format!(
                        "subcircuit '{current_subckt_name}' uses a local .PARAM directive. \
                         Only global parameters are supported."
                    )));
                }
                if let Ok(declarations) = &mut parameter_declarations {
                    if in_control {
                        parameter_declarations =
                            Err("parameter sweeps do not support .PARAM inside .CONTROL".into());
                    } else {
                        declarations.push(directive_operands(trimmed));
                    }
                }
                Self::parse_param_line(trimmed, &mut params);
                continue;
            }

            if keyword == Some(".STEP") && !in_control && !in_subckt {
                step_directives.push(directive_operands(trimmed));
            }

            if keyword == Some(".MODEL") || sweep_keyword == Some(".MODEL") {
                model_lines.push(trimmed);
                continue;
            }

            if let Some((magnitude, phase)) = Self::parse_legacy_ac_source(trimmed, &params) {
                default_ac_source = Some((magnitude, phase));
                continue;
            }

            match Self::parse_analysis_directive(trimmed, &params) {
                Ok(Some(directive)) => {
                    analyses.push(directive);
                    continue;
                }
                Err(SpicError::Parse(message))
                    if matches!(sweep_keyword, Some(".AC" | ".TRAN" | ".TRANS")) =>
                {
                    malformed_analysis.get_or_insert(message);
                }
                Err(error) => return Err(error),
                Ok(None) => {}
            }
            if let Some(keyword) = non_dc_analysis.filter(|_| parameter_declarations.is_ok()) {
                parameter_declarations = Err(format!(
                    "parameter sweep does not support malformed analysis directive '{keyword}'"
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
                let parts = Self::split_line_before_comment(trimmed);
                if parts.len() >= 2 {
                    in_subckt = true;
                    current_subckt_name = parts[1].to_string();
                    current_subckt_nodes = parts[2..].iter().map(|s| s.to_string()).collect();
                    subcircuit_lines.clear();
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
                    in_subckt = false;
                }
                continue;
            }

            if in_subckt {
                subcircuit_lines.push(trimmed.to_string());
            }
        }

        // A bare .MODEL in a prepared parameter deck has no model to
        // assemble. Keep the recorded sweep rejection, while allowing the
        // nominal operating point. Never discard a named or malformed model.
        if prepared && (!params.is_empty() || !step_directives.is_empty()) {
            model_lines.retain(|line| !directive_operands(line).is_empty());
        }
        // Model values can reference globals declared later in the deck.
        // Resolve once for both the typed and source assembly paths.
        let models = Self::parse_models(&model_lines, &params)?;
        Ok(NetlistCatalog {
            params,
            subcircuit_defs,
            control_block,
            analyses,
            default_ac_source,
            models,
            parameter_declarations,
            step_directives,
            incompatible_step_analysis,
            malformed_analysis,
        })
    }
}

fn directive_operands(line: &str) -> Vec<String> {
    NetlistParser::split_line_before_comment(line)
        .into_iter()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

fn supports_parameter_sweep_directive(keyword: &str) -> bool {
    matches!(
        keyword,
        ".PARAM" | ".TITLE" | ".ENDS" | ".ENDE" | ".CONTROL" | ".ENDC" | ".END"
    ) || NetlistParser::is_analysis_directive(keyword)
}
