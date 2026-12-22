//! The same output vector measures a transfer and excites the adjoint.
use super::{
    Circuit, DCAnalysis, DCSweepAnalysis, DVector, MNAMatrix, Result, SpicError, VoltageSource,
};
use crate::solver::mna::FixedDc;

/// A node pair takes a 1 A test current and returns voltage. A voltage
/// branch takes a 1 V test voltage and returns current into its positive pin.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::analysis) enum Port<'a> {
    Nodes(usize, usize),
    Branch(&'a str),
}

impl Port<'_> {
    pub(in crate::analysis) fn voltage(circuit: &Circuit, p: &str, n: &str) -> Result<Self> {
        let terminal = |name: &str| {
            circuit
                .get_node_index(name)
                .ok_or_else(|| SpicError::Analysis(format!("Node '{name}' not found")))
        };
        Ok(Self::Nodes(terminal(p)?, terminal(n)?))
    }

    pub(in crate::analysis) fn sensor_name<'a>(
        circuit: &'a Circuit,
        source: &str,
    ) -> Result<&'a str> {
        let index = DCSweepAnalysis::find_source_index(circuit, source)?;
        circuit.elements()[index]
            .as_any()
            .downcast_ref::<VoltageSource>()
            .map(|v| v.name.as_str())
            .ok_or_else(|| {
                SpicError::Analysis(format!(
                    "I({source}) requires an independent voltage source"
                ))
            })
    }

    fn branch(matrix: &MNAMatrix, name: &str) -> Result<usize> {
        matrix
            .eq
            .branch_current_index(name)
            .ok_or_else(|| SpicError::Analysis(format!("No branch for '{name}'")))
    }

    pub(in crate::analysis) fn drive(self, matrix: &mut MNAMatrix) -> Result<DVector<f64>> {
        self.drive_fixed(&mut matrix.fixed_dc())
    }

    pub(super) fn drive_fixed(self, system: &mut FixedDc<'_>) -> Result<DVector<f64>> {
        system.rhs_mut().fill(0.0);
        match self {
            Self::Nodes(inject, withdraw) => {
                for (node, current) in [(inject, 1.0), (withdraw, -1.0)] {
                    if node > system.matrix().eq.node_unknowns {
                        return Err(SpicError::Analysis(format!("Invalid node index {node}")));
                    }
                    if node != 0 {
                        system.rhs_mut()[node - 1] += current;
                    }
                }
            }
            Self::Branch(name) => {
                let branch = Self::branch(system.matrix(), name)?;
                system.rhs_mut()[branch] = 1.0;
            }
        }
        system.solve()
    }

    pub(in crate::analysis) fn measure(
        self,
        matrix: &MNAMatrix,
        response: &DVector<f64>,
    ) -> Result<f64> {
        Ok(match self {
            Self::Nodes(p, n) => {
                DCAnalysis::node_voltage(response, p) - DCAnalysis::node_voltage(response, n)
            }
            Self::Branch(name) => response[Self::branch(matrix, name)?],
        })
    }

    pub(super) fn impedance(self, matrix: &MNAMatrix, response: &DVector<f64>) -> Result<f64> {
        let measured = self.measure(matrix, response)?;
        Ok(match self {
            Self::Nodes(..) => measured,
            // The external circuit draws the negative of the source current.
            Self::Branch(_) => -1.0 / measured,
        })
    }
}
