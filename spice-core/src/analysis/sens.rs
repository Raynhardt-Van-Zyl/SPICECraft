use super::dc::{perturb_dc_voltage, validate_dc_trial_value, DCAnalysis};
use crate::{
    circuit::{
        elements::{
            uses_nonlinear_bias, Capacitor, CurrentSource, Inductor, Resistor, VoltageSource,
        },
        Circuit, ElementType,
    },
    solver::{mna::first_live_source_name, MNAMatrix},
    Result, SpicError,
};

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
            newton: DCAnalysis::new().newton,
        }
    }

    /// Compute dV(output)/dp for the scalar values of R, C, L and independent
    /// voltage and current sources. Units are V/Ω, V/F, V/H, V/V and V/A,
    /// respectively. Ideal C and L have zero derivatives at DC. Device model
    /// parameters, controlled source gains and behavioral expressions are omitted.
    ///
    /// Normalized sensitivity is (p/Vout) dVout/dp. The reported convention
    /// for a zero output is zero, even when the absolute sensitivity is nonzero.
    pub fn run(&self, circuit: &mut Circuit, output_node: &str) -> Result<SensResult> {
        if circuit.node_count() <= 1 {
            return Err(SpicError::Analysis(
                "Not enough nodes for sensitivity analysis".to_string(),
            ));
        }
        let output = circuit
            .get_node_index(output_node)
            .ok_or_else(|| SpicError::Analysis(format!("Node '{output_node}' not found")))?;

        // Keep the nominal Jacobian for differential solves. In particular, a
        // finite current step can drive an unbiased diode well into conduction.
        let nonlinear = circuit
            .elements()
            .iter()
            .any(|e| uses_nonlinear_bias(e.as_ref()));
        let (bias, mut matrix) = if nonlinear {
            let dc = DCAnalysis {
                newton: self.newton,
            };
            let (bias, state) = dc.operating_point_state(circuit)?;
            (bias, MNAMatrix::stamp_operating_point(circuit, &state))
        } else {
            let mut matrix = MNAMatrix::stamp_dc(circuit);
            (matrix.solve_dc_trial()?, matrix)
        };
        let nodes = matrix.eq.node_unknowns;
        let node_value = |vector: &[f64], node: usize| {
            if node == 0 {
                Ok(0.0)
            } else if node <= nodes {
                Ok(vector[node - 1])
            } else {
                Err(SpicError::Analysis(format!("invalid node index {node}")))
            }
        };
        let output_voltage = node_value(bias.as_slice(), output)?;
        // With J dx = b, the output response is λᵀb for Jᵀλ = e_output.
        // One adjoint solve supplies all source and resistor derivatives.
        let adjoint = solve_adjoint(&mut matrix, output)?;
        let response = |node| node_value(adjoint.as_slice(), node);
        let voltage = |node| node_value(bias.as_slice(), node);
        let live = first_live_source_name(circuit).is_some();
        let mut sensitivities = Vec::new();
        for i in 0..circuit.elements().len() {
            let element = &circuit.elements()[i];
            if !matches!(
                element.element_type(),
                ElementType::Resistor
                    | ElementType::Capacitor
                    | ElementType::Inductor
                    | ElementType::VoltageSource
                    | ElementType::CurrentSource
            ) || !element.capabilities().supports_scalar_value_mutation
            {
                continue;
            }
            let element_name = element.get_name().to_owned();
            let value = validate_dc_trial_value(element.as_ref(), element.get_value())?;
            let device = element.as_any();
            let sensitivity = if device.is::<Capacitor>() || device.is::<Inductor>() {
                0.0
            } else if let Some(r) = device.downcast_ref::<Resistor>() {
                // At fixed temperature R_eff = factor * R_nom. The derivative
                // of branch current with respect to R_nom is -I / R_nom.
                // Keep the two divisions separate to avoid forming R².
                let drop = voltage(r.node_p)? - voltage(r.node_n)?;
                let gain = response(r.node_p)? - response(r.node_n)?;
                (drop / r.effective_resistance()) * (gain / value)
            } else if device.is::<VoltageSource>() || device.is::<CurrentSource>() {
                // Preserve the checked DC trials for live expressions, which
                // may overflow when evaluated at a perturbed operating point.
                if live && value != 0.0 {
                    perturb_dc_voltage(circuit, output, i, value, trials(value))?;
                }
                let device = circuit.elements()[i].as_any();
                if let Some(source) = device.downcast_ref::<CurrentSource>() {
                    // A positive current flows from p to n.
                    response(source.node_n)? - response(source.node_p)?
                } else {
                    let branch =
                        matrix
                            .eq
                            .branch_current_index(&element_name)
                            .ok_or_else(|| {
                                SpicError::Analysis(format!(
                                    "missing voltage source branch '{element_name}'"
                                ))
                            })?;
                    adjoint[branch]
                }
            } else {
                // User-defined scalar elements have no built-in derivative stamp.
                let parameters = trials(value);
                let [upper, lower] = perturb_dc_voltage(circuit, output, i, value, parameters)?;
                (upper - lower) / (parameters[0] - parameters[1])
            };

            let normalized_sensitivity = if output_voltage == 0.0 || sensitivity == 0.0 {
                0.0
            } else {
                let change = sensitivity * value;
                if change.is_normal() {
                    change / output_voltage
                } else {
                    // The product can overflow or underflow before division.
                    sensitivity * (value / output_voltage)
                }
            };
            if !sensitivity.is_finite() || !normalized_sensitivity.is_finite() {
                return Err(SpicError::Analysis(format!(
                    "non-finite sensitivity for element '{element_name}'"
                )));
            }
            sensitivities.push(SensValue {
                element_name,
                parameter: "VALUE".into(),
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

fn trials(value: f64) -> [f64; 2] {
    let delta = if value == 0.0 {
        1e-6
    } else {
        value.abs() * 1e-6
    };
    [value + delta, value - delta]
}

fn solve_adjoint(matrix: &mut MNAMatrix, output: usize) -> Result<nalgebra::DVector<f64>> {
    matrix.eq.rhs.fill(0.0);
    if output == 0 {
        return Ok(matrix.eq.rhs.clone());
    }
    matrix.eq.rhs[output - 1] = 1.0;
    matrix.eq.matrix_entries = std::mem::take(&mut matrix.eq.matrix_entries)
        .into_iter()
        .map(|((row, col), value)| ((col, row), value))
        .collect();
    matrix.invalidate_sparse();
    matrix.solve_dc()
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
