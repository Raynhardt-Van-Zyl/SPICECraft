use super::types::VoltageSourceDefinition;
use super::NetlistParser;
use crate::Result;
use std::borrow::Cow;
use std::collections::HashMap;

impl<'a> NetlistParser<'a> {
    pub(crate) fn collect_voltage_source_defs(
        lines: &[Cow<'_, str>],
        params: &HashMap<String, f64>,
    ) -> Result<HashMap<String, VoltageSourceDefinition>> {
        let mut voltage_source_defs: HashMap<String, VoltageSourceDefinition> = HashMap::new();

        for line in lines {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with('.') {
                continue;
            }
            let parts: Vec<&str> = Self::split_line_before_comment(trimmed);
            if parts.len() < 4 {
                continue;
            }
            let element_id = parts[0].to_uppercase();
            if !element_id.starts_with('V') {
                continue;
            }
            let source = Self::parse_independent_source(&parts[3..], params)?;
            voltage_source_defs.insert(
                element_id,
                VoltageSourceDefinition {
                    node_p_name: parts[1].to_string(),
                    node_n_name: parts[2].to_string(),
                    source,
                },
            );
        }

        Ok(voltage_source_defs)
    }

    pub(crate) fn collect_inductor_values(
        lines: &[Cow<'_, str>],
        params: &HashMap<String, f64>,
    ) -> Result<HashMap<String, f64>> {
        let mut inductor_values: HashMap<String, f64> = HashMap::new();

        for line in lines {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with('.') {
                continue;
            }
            let parts: Vec<&str> = Self::split_line_before_comment(trimmed);
            if parts.len() < 4 {
                continue;
            }
            let element_id = parts[0].to_uppercase();
            if element_id.starts_with('L') {
                let (inductance, _) = Self::parse_passive(&parts, params)?;
                inductor_values.insert(element_id, inductance);
            }
        }

        Ok(inductor_values)
    }
}
