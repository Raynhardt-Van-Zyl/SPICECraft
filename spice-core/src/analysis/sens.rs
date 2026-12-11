use super::dc::{perturb_dc_voltage, solve_dc_voltage};
use crate::{circuit::Circuit, Result, SpicError};

#[derive(Debug, Clone)]
pub struct SensResult {
    pub output_node: String,
    pub output_voltage: f64,
    pub sensitivities: Vec<SensValue>,
}

#[derive(Debug, Clone)]
pub struct SensValue {
    pub element_name: String,
    pub parameter: String,
    pub sensitivity: f64,
    pub normalized_sensitivity: f64,
}

pub struct SensitivityAnalysis {
    pub newton: crate::solver::NewtonRaphson,
}

impl Default for SensitivityAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl SensitivityAnalysis {
    pub fn new() -> Self {
        Self {
            newton: crate::solver::NewtonRaphson::default(),
        }
    }

    pub fn run(&self, circuit: &mut Circuit, output_node: &str) -> Result<SensResult> {
        if circuit.node_count() <= 1 {
            return Err(crate::SpicError::Analysis(
                "Not enough nodes for sensitivity analysis".to_string(),
            ));
        }

        let output_node_idx = circuit.get_node_index(output_node).ok_or_else(|| {
            crate::SpicError::Analysis(format!("Node '{}' not found", output_node))
        })?;

        let output_voltage = solve_dc_voltage(circuit, output_node_idx)?;

        let mut sensitivities = Vec::new();
        let delta_p = 1e-6;

        let element_names: Vec<String> = circuit
            .elements()
            .iter()
            .map(|e| e.get_name().to_string())
            .collect();
        let base_values: Vec<f64> = circuit.elements().iter().map(|e| e.get_value()).collect();

        for (i, elem_name) in element_names.iter().enumerate() {
            let base_value = base_values[i];

            if base_value.abs() < 1e-30 {
                sensitivities.push(SensValue {
                    element_name: elem_name.to_string(),
                    parameter: "VALUE".to_string(),
                    sensitivity: 0.0,
                    normalized_sensitivity: 0.0,
                });
                continue;
            }

            let [upper, lower] = perturb_dc_voltage(
                circuit,
                output_node_idx,
                i,
                base_value,
                [base_value * (1.0 + delta_p), base_value * (1.0 - delta_p)],
            )?;
            let delta_vo = upper - lower;
            let delta_param = base_value * (2.0 * delta_p);

            let sensitivity = if delta_param.abs() > 1e-30 {
                delta_vo / delta_param
            } else {
                0.0
            };

            let normalized_sensitivity =
                if output_voltage.abs() > 1e-12 && delta_param.abs() > 1e-30 {
                    (delta_vo / output_voltage) / (2.0 * delta_p)
                } else {
                    0.0
                };
            if !delta_vo.is_finite()
                || !delta_param.is_finite()
                || !sensitivity.is_finite()
                || !normalized_sensitivity.is_finite()
            {
                return Err(SpicError::Analysis(format!(
                    "non-finite sensitivity for element '{elem_name}'"
                )));
            }

            sensitivities.push(SensValue {
                element_name: elem_name.to_string(),
                parameter: "VALUE".to_string(),
                sensitivity,
                normalized_sensitivity,
            });
        }

        Ok(SensResult {
            output_node: output_node.to_string(),
            output_voltage,
            sensitivities,
        })
    }
}

pub fn parse_sens_directive(line: &str) -> Option<(String, Option<String>)> {
    let parts: Vec<&str> = line.split_whitespace().collect();

    if parts.len() >= 2 && parts[0].to_uppercase() == ".SENS" {
        let output = parts[1].trim_matches('"').to_string();
        let source = if parts.len() > 2 {
            Some(parts[2].trim_matches('"').to_string())
        } else {
            None
        };
        return Some((output, source));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sens_directive() {
        let result = parse_sens_directive(".SENS V(OUT) V1");
        assert!(result.is_some());
        let (output, source) = result.unwrap();
        assert_eq!(output, "V(OUT)");
        assert_eq!(source, Some("V1".to_string()));
    }

    #[test]
    fn test_parse_sens_directive_no_source() {
        let result = parse_sens_directive(".SENS V(OUT)");
        assert!(result.is_some());
        let (output, source) = result.unwrap();
        assert_eq!(output, "V(OUT)");
        assert_eq!(source, None);
    }
}
