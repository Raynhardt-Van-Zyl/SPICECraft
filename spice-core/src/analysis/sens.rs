use crate::circuit::Circuit;
use crate::solver::MNAMatrix;
use crate::Result;
use nalgebra::DVector;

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
        let num_nodes = circuit.node_count();
        let num_unknowns = num_nodes.saturating_sub(1);

        if num_unknowns == 0 {
            return Err(crate::SpicError::Analysis(
                "Not enough nodes for sensitivity analysis".to_string(),
            ));
        }

        let output_node_idx = circuit.get_node_index(output_node).ok_or_else(|| {
            crate::SpicError::Analysis(format!("Node '{}' not found", output_node))
        })?;

        let mut mna = MNAMatrix::stamp_dc(circuit);
        let solution = mna.solve_dc()?;

        let output_matrix_idx = if output_node_idx == 0 {
            0
        } else {
            output_node_idx - 1
        };

        let output_voltage = if output_matrix_idx < solution.len() {
            solution[output_matrix_idx]
        } else {
            return Err(crate::SpicError::Analysis(format!(
                "Node index {} out of range",
                output_node_idx
            )));
        };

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

            circuit.elements_mut()[i].set_value(base_value * (1.0 + delta_p));
            let mut mna1 = MNAMatrix::stamp_dc(circuit);
            let op1 = mna1
                .solve_dc()
                .unwrap_or_else(|_| DVector::zeros(num_unknowns));

            circuit.elements_mut()[i].set_value(base_value * (1.0 - delta_p));
            let mut mna2 = MNAMatrix::stamp_dc(circuit);
            let op2 = mna2
                .solve_dc()
                .unwrap_or_else(|_| DVector::zeros(num_unknowns));

            circuit.elements_mut()[i].set_value(base_value);

            let idx = output_matrix_idx.min(op1.len().saturating_sub(1));
            let delta_vo = op1[idx] - op2[idx];
            let delta_param = 2.0 * base_value * delta_p;

            let sensitivity = if delta_param.abs() > 1e-30 {
                delta_vo / delta_param
            } else {
                0.0
            };

            let normalized_sensitivity = if output_voltage.abs() > 1e-12 && base_value.abs() > 1e-30
            {
                sensitivity * base_value / output_voltage
            } else {
                0.0
            };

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
