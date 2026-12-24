use super::dc::{perturb_dc_output, validate_dc_trial_value, DCAnalysis, Port};
use crate::{
    circuit::{
        elements::{
            uses_nonlinear_bias, Capacitor, CurrentSource, Inductor, Resistor, VoltageSource,
        },
        Circuit, ElementType,
    },
    solver::{
        mna::{first_live_source_name, require_slopes},
        MNAMatrix,
    },
    Result, SpicError,
};
use nalgebra::DVector;

#[derive(Debug, Clone)]
pub struct SensResult {
    pub output_node: String,
    pub output_voltage: f64,
    pub sensitivities: Vec<SensValue>,
}

/// DC sensitivity of current into the positive pin of a voltage source.
#[derive(Debug, Clone)]
pub struct CurrentSensResult {
    pub output_source: String,
    /// Signed current in amperes at the nominal bias.
    pub output_current: f64,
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
        self.voltage(circuit, output_node, "0", output_node.to_owned())
    }

    /// Differentiate V(positive) − V(negative) with one adjoint solve.
    pub fn run_differential(
        &self,
        circuit: &mut Circuit,
        positive: &str,
        negative: &str,
    ) -> Result<SensResult> {
        self.voltage(
            circuit,
            positive,
            negative,
            format!("V({positive},{negative})"),
        )
    }

    fn voltage(
        &self,
        circuit: &mut Circuit,
        positive: &str,
        negative: &str,
        output_node: String,
    ) -> Result<SensResult> {
        if circuit.node_count() <= 1 {
            return Err(SpicError::Analysis(
                "Not enough nodes for sensitivity analysis".into(),
            ));
        }
        let output = Port::voltage(circuit, positive, negative)?;
        let (output_voltage, sensitivities) = self.evaluate(circuit, output)?;
        Ok(SensResult {
            output_node,
            output_voltage,
            sensitivities,
        })
    }

    /// Differentiate the signed current into the positive terminal of an
    /// independent voltage source, retaining its nominal voltage in the bias.
    pub fn run_current(&self, circuit: &mut Circuit, source: &str) -> Result<CurrentSensResult> {
        let output_source = Port::sensor_name(circuit, source)?.to_owned();
        let (output_current, sensitivities) =
            self.evaluate(circuit, Port::Branch(&output_source))?;
        Ok(CurrentSensResult {
            output_source,
            output_current,
            sensitivities,
        })
    }

    fn bias(&self, circuit: &Circuit, output: Port<'_>) -> Result<(DVector<f64>, MNAMatrix, f64)> {
        let nonlinear = circuit
            .elements()
            .iter()
            .any(|e| uses_nonlinear_bias(e.as_ref()));
        if nonlinear {
            let dc = DCAnalysis {
                newton: self.newton,
            };
            let (bias, state) = dc.operating_point_state(circuit)?;
            require_slopes(circuit, &state)?;
            let matrix = MNAMatrix::stamp_operating_point(circuit, &state);
            // The nonlinear solution separates branch currents from the
            // node vector. Read both from the same accepted Newton step.
            let measured = match output {
                Port::Nodes(..) => output.measure(&matrix, &bias)?,
                Port::Branch(name) => *state
                    .branch_currents
                    .get(&name.to_ascii_lowercase())
                    .ok_or_else(|| SpicError::Analysis(format!("No bias for source '{name}'")))?,
            };
            Ok((bias, matrix, measured))
        } else {
            let mut matrix = MNAMatrix::stamp_dc(circuit);
            let bias = matrix.solve_dc_trial()?;
            let measured = output.measure(&matrix, &bias)?;
            Ok((bias, matrix, measured))
        }
    }

    fn evaluate(&self, circuit: &mut Circuit, output: Port<'_>) -> Result<(f64, Vec<SensValue>)> {
        let (bias, mut matrix, measured) = self.bias(circuit, output)?;
        if !measured.is_finite() {
            return Err(SpicError::Analysis("non-finite sensitivity output".into()));
        }
        let trial = |circuit: &Circuit| self.bias(circuit, output).map(|(_, _, value)| value);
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
                    perturb_dc_output(circuit, i, value, trials(value), trial)?;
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
                let [upper, lower] = perturb_dc_output(circuit, i, value, parameters, trial)?;
                (upper - lower) / (parameters[0] - parameters[1])
            };

            let normalized_sensitivity = if measured == 0.0 || sensitivity == 0.0 {
                0.0
            } else {
                let change = sensitivity * value;
                if change.is_normal() {
                    change / measured
                } else {
                    // The product can overflow or underflow before division.
                    sensitivity * (value / measured)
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

        Ok((measured, sensitivities))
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

fn solve_adjoint(matrix: &mut MNAMatrix, output: Port<'_>) -> Result<DVector<f64>> {
    if matches!(output, Port::Nodes(p, n) if p == n) {
        return Ok(DVector::zeros(matrix.eq.num_nodes));
    }
    matrix.eq.matrix_entries = std::mem::take(&mut matrix.eq.matrix_entries)
        .into_iter()
        .map(|((row, col), value)| ((col, row), value))
        .collect();
    matrix.invalidate_sparse();
    output.drive(matrix)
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
