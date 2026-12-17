use super::NetlistParser;
use crate::netlist::LossyLineParams;
use std::collections::HashMap;

impl<'a> NetlistParser<'a> {
    pub(crate) fn should_skip_assembly_line(trimmed: &str, params: &HashMap<String, f64>) -> bool {
        if trimmed.is_empty() || trimmed.starts_with(['*', ';']) {
            return true;
        }

        let upper = trimmed.to_uppercase();

        if upper.starts_with(".PARAM")
            || upper.starts_with(".SUBCKT")
            || upper.starts_with(".ENDS")
            || upper.starts_with(".ENDE")
            || upper.starts_with(".CONTROL")
            || upper.starts_with(".ENDC")
            || upper.starts_with(".MODEL")
            || Self::is_analysis_directive(trimmed)
            || Self::parse_legacy_ac_source(trimmed, params).is_some()
        {
            return true;
        }

        upper.starts_with(".TITLE") || upper.starts_with(".END") || upper.starts_with('.')
    }

    pub(crate) fn parse_lossy_line_params(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> LossyLineParams {
        let mut line_params = LossyLineParams {
            resistance: 0.0,
            inductance: 0.0,
            conductance: 0.0,
            capacitance: 0.0,
            delay: 0.0,
            length: 0.0,
        };

        for part in parts {
            let upper = part.to_uppercase();
            let Some((key, value)) = upper.split_once('=') else {
                continue;
            };
            let field = match key {
                "R" => &mut line_params.resistance,
                "L" => &mut line_params.inductance,
                "G" => &mut line_params.conductance,
                "C" => &mut line_params.capacitance,
                "TD" => &mut line_params.delay,
                "LEN" => &mut line_params.length,
                _ => continue,
            };
            *field = Self::eval_param_value(value, params);
        }

        line_params
    }
}
