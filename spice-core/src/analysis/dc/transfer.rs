//! DC small-signal transfer and driving-point resistances at one bias.
use super::{
    Circuit, CurrentSource, DCAnalysis, DCSweepAnalysis, DVector, MNAMatrix, NewtonRaphson, Result,
    SpicError, VoltageSource,
};

#[derive(Debug, Clone)]
pub struct TFResult {
    pub gain: f64,
    pub input_impedance: f64,
    pub output_impedance: f64,
    pub input_source: String,
    /// Node name, differential voltage `V(a,b)`, or branch current `I(Vsense)`.
    pub output_node: String,
}

pub struct TransferFunctionAnalysis {
    pub newton: NewtonRaphson,
}

impl Default for TransferFunctionAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFunctionAnalysis {
    pub fn new() -> Self {
        Self {
            newton: DCAnalysis::new().newton,
        }
    }

    pub fn run(
        &self,
        circuit: &mut Circuit,
        input_source: &str,
        output_node: &str,
    ) -> Result<TFResult> {
        self.run_output(circuit, input_source, output_node, None)
    }

    /// Compute the small-signal DC transfer to V(positive) − V(negative).
    /// The gain is in V/V for voltage drive and V/A for current drive.
    /// Output resistance is measured between the same two terminals in ohms.
    pub fn run_differential(
        &self,
        circuit: &mut Circuit,
        input_source: &str,
        output_positive: &str,
        output_negative: &str,
    ) -> Result<TFResult> {
        self.run_output(
            circuit,
            input_source,
            output_positive,
            Some(output_negative),
        )
    }

    fn run_output(
        &self,
        circuit: &Circuit,
        input_source: &str,
        output_positive: &str,
        output_negative: Option<&str>,
    ) -> Result<TFResult> {
        let terminal = |name: &str| {
            circuit
                .get_node_index(name)
                .ok_or_else(|| SpicError::Analysis(format!("Node '{name}' not found")))
        };
        let positive = terminal(output_positive)?;
        let negative = terminal(output_negative.unwrap_or("0"))?;
        let label = match output_negative {
            Some(reference) => format!("V({output_positive},{reference})"),
            None => output_positive.to_string(),
        };
        self.transfer(
            circuit,
            input_source,
            Port::Nodes(positive, negative),
            label,
        )
    }

    /// Compute the small-signal DC current entering the positive terminal
    /// of an independent voltage source. Gain is A/V or A/A according to the
    /// input. Output impedance is the resistance seen by the sensing source.
    pub fn run_current(
        &self,
        circuit: &Circuit,
        input_source: &str,
        output_source: &str,
    ) -> Result<TFResult> {
        let index = DCSweepAnalysis::find_source_index(circuit, output_source)?;
        let sense = circuit.elements()[index]
            .as_any()
            .downcast_ref::<VoltageSource>()
            .ok_or_else(|| {
                SpicError::Analysis(format!(
                    ".TF I({output_source}) requires an independent voltage source"
                ))
            })?;
        self.transfer(
            circuit,
            input_source,
            Port::Branch(&sense.name),
            format!("I({})", sense.name),
        )
    }

    fn transfer(
        &self,
        circuit: &Circuit,
        input_source: &str,
        output: Port<'_>,
        output_node: String,
    ) -> Result<TFResult> {
        let index = DCSweepAnalysis::find_source_index(circuit, input_source)?;
        let source = circuit.elements()[index].as_any();
        let input = if let Some(v) = source.downcast_ref::<VoltageSource>() {
            Port::Branch(&v.name)
        } else if let Some(i) = source.downcast_ref::<CurrentSource>() {
            // Positive source current enters the circuit at the negative pin.
            Port::Nodes(i.node_n, i.node_p)
        } else {
            return Err(SpicError::Analysis(format!(
                "Unsupported source '{input_source}'"
            )));
        };

        // Retain the nominal Jacobian, including all dependent sources.
        // The incremental drives replace independent sources and DC offsets.
        let dc = DCAnalysis {
            newton: self.newton,
        };
        let (_, state) = dc.operating_point_state(circuit)?;
        let mut matrix = MNAMatrix::stamp_operating_point(circuit, &state);
        let response = input.drive(&mut matrix)?;
        let input_impedance = input.impedance(&matrix, &response)?;
        if !input_impedance.is_finite() {
            return Err(SpicError::Analysis(format!(
                "Non-finite input impedance at '{input_source}'"
            )));
        }
        let gain = output.measure(&matrix, &response)?;
        let output_impedance = if input == output {
            input_impedance
        } else if matches!(output, Port::Nodes(p, n) if p == n) {
            0.0
        } else {
            let test = output.drive(&mut matrix)?;
            output.impedance(&matrix, &test)?
        };
        if !gain.is_finite() || !output_impedance.is_finite() {
            return Err(SpicError::Analysis(format!(
                "Non-finite transfer result at '{output_node}'"
            )));
        }
        Ok(TFResult {
            gain,
            input_impedance,
            output_impedance,
            input_source: input_source.to_string(),
            output_node,
        })
    }
}

/// A node pair takes a 1 A test current and returns voltage. A voltage
/// branch takes a 1 V test voltage and returns current into its positive pin.
#[derive(Clone, Copy, PartialEq)]
enum Port<'a> {
    Nodes(usize, usize),
    Branch(&'a str),
}

impl Port<'_> {
    fn branch(matrix: &MNAMatrix, name: &str) -> Result<usize> {
        matrix
            .eq
            .branch_current_index(name)
            .ok_or_else(|| SpicError::Analysis(format!("No branch for '{name}'")))
    }

    fn drive(self, matrix: &mut MNAMatrix) -> Result<DVector<f64>> {
        matrix.eq.rhs.fill(0.0);
        match self {
            Self::Nodes(inject, withdraw) => {
                for (node, current) in [(inject, 1.0), (withdraw, -1.0)] {
                    if node > matrix.eq.node_unknowns {
                        return Err(SpicError::Analysis(format!("Invalid node index {node}")));
                    }
                    if node != 0 {
                        matrix.eq.add_rhs(node - 1, current);
                    }
                }
            }
            Self::Branch(name) => {
                let branch = Self::branch(matrix, name)?;
                matrix.eq.rhs[branch] = 1.0;
            }
        }
        matrix.solve_dc()
    }

    fn measure(self, matrix: &MNAMatrix, response: &DVector<f64>) -> Result<f64> {
        Ok(match self {
            Self::Nodes(p, n) => {
                DCAnalysis::node_voltage(response, p) - DCAnalysis::node_voltage(response, n)
            }
            Self::Branch(name) => response[Self::branch(matrix, name)?],
        })
    }

    fn impedance(self, matrix: &MNAMatrix, response: &DVector<f64>) -> Result<f64> {
        let measured = self.measure(matrix, response)?;
        Ok(match self {
            Self::Nodes(..) => measured,
            // The external circuit draws the negative of the source current.
            Self::Branch(_) => -1.0 / measured,
        })
    }
}
