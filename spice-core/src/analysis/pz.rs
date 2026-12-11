use crate::circuit::Circuit;
use crate::stamping::ComplexEquationSystem;
use crate::Result;
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64 as C;

pub struct PoleZeroAnalysis {
    pub input_node: String,
    pub output_node: String,
    pub input_source: String,
}

#[derive(Debug, Clone)]
pub struct PZResult {
    pub pole_real: Vec<f64>,
    pub pole_imag: Vec<f64>,
    pub zero_real: Vec<f64>,
    pub zero_imag: Vec<f64>,
}

impl PoleZeroAnalysis {
    pub fn new() -> Self {
        Self {
            input_node: String::from("in"),
            output_node: String::from("out"),
            input_source: String::from("V1"),
        }
    }

    pub fn input_node(mut self, node: &str) -> Self {
        self.input_node = node.to_string();
        self
    }

    pub fn output_node(mut self, node: &str) -> Self {
        self.output_node = node.to_string();
        self
    }

    pub fn input_source(mut self, source: &str) -> Self {
        self.input_source = source.to_string();
        self
    }

    pub fn run(&self, circuit: &Circuit) -> Result<PZResult> {
        crate::solver::mna::require_no_live_references(circuit, "pole-zero")?;
        let num_nodes = circuit.node_count().saturating_sub(1);

        if num_nodes == 0 {
            return Err(crate::SpicError::Analysis("Circuit has no nodes".into()));
        }

        let mut eq = ComplexEquationSystem::new(num_nodes);

        for elem in circuit.elements() {
            elem.stamp_ac(&mut eq, 1.0);
        }

        let dense_matrix = eq.dense_matrix();

        if let Some(voltages) = dense_matrix.clone().lu().solve(&eq.rhs) {
            let output_idx = circuit
                .get_node_index(&self.output_node)
                .unwrap_or(1)
                .saturating_sub(1);
            let input_idx = circuit
                .get_node_index(&self.input_node)
                .unwrap_or(2)
                .saturating_sub(1);

            if output_idx >= num_nodes || input_idx >= num_nodes {
                return Err(crate::SpicError::NodeNotFound(self.output_node.clone()));
            }

            let _transfer = voltages[output_idx] / voltages[input_idx];

            let poles = self.find_poles(&dense_matrix)?;
            let zeros = self.find_zeros(&dense_matrix, &voltages)?;

            Ok(PZResult {
                pole_real: poles.iter().map(|p| p.re).collect(),
                pole_imag: poles.iter().map(|p| p.im).collect(),
                zero_real: zeros.iter().map(|p| p.re).collect(),
                zero_imag: zeros.iter().map(|p| p.im).collect(),
            })
        } else {
            Err(crate::SpicError::SingularMatrix)
        }
    }

    fn find_poles(&self, matrix: &DMatrix<C>) -> Result<Vec<C>> {
        let n = matrix.nrows();
        if n == 0 {
            return Ok(Vec::new());
        }

        let eigenvalues = matrix.clone().eigenvalues();

        let mut poles = Vec::new();
        if let Some(eigenvalues) = eigenvalues {
            for i in 0..eigenvalues.len() {
                let eval = eigenvalues[i];
                poles.push(eval);
            }
        }

        if poles.is_empty() {
            poles = self.fallback_poles(matrix)?;
        }

        Ok(poles)
    }

    fn fallback_poles(&self, matrix: &DMatrix<C>) -> Result<Vec<C>> {
        let n = matrix.nrows();
        let mut poles = Vec::new();

        for i in 0..n.min(10) {
            let mut test_matrix = matrix.clone();
            for j in 0..n {
                test_matrix[(i, j)] = test_matrix[(i, j)] + C::new(1e-6, 0.0);
            }

            if let Some(evals) = test_matrix.eigenvalues() {
                for k in 0..evals.len() {
                    poles.push(evals[k]);
                }
            }
        }

        Ok(poles)
    }

    fn find_zeros(&self, _matrix: &DMatrix<C>, _voltages: &DVector<C>) -> Result<Vec<C>> {
        Ok(Vec::new())
    }
}

impl Default for PoleZeroAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

pub fn classify_poles(poles: &[C]) -> (Vec<C>, Vec<C>) {
    let mut stable = Vec::new();
    let mut unstable = Vec::new();

    for pole in poles {
        if pole.re < 0.0 {
            stable.push(*pole);
        } else {
            unstable.push(*pole);
        }
    }

    (stable, unstable)
}

pub fn dc_gain(poles: &[C], zeros: &[C]) -> f64 {
    if zeros.is_empty() {
        return 1.0;
    }

    let mut gain = 1.0;
    for zero in zeros {
        gain *= zero.norm();
    }
    for pole in poles {
        if pole.norm() > 1e-10 {
            gain /= pole.norm();
        }
    }

    gain
}
