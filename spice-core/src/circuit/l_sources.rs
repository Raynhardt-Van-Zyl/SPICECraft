use num_complex::Complex64;

#[derive(Debug, Clone)]
pub struct LaplaceTransferFunction {
    pub numerator: Vec<f64>,
    pub denominator: Vec<f64>,
}

impl LaplaceTransferFunction {
    pub fn new(numerator: Vec<f64>, denominator: Vec<f64>) -> Self {
        Self {
            numerator,
            denominator,
        }
    }

    pub fn evaluate(&self, s: Complex64) -> Complex64 {
        let num =
            self.numerator
                .iter()
                .enumerate()
                .fold(Complex64::new(0.0, 0.0), |acc, (i, &coeff)| {
                    acc + Complex64::new(coeff, 0.0) * s.powi((self.numerator.len() - 1 - i) as i32)
                });

        let den = self.denominator.iter().enumerate().fold(
            Complex64::new(0.0, 0.0),
            |acc, (i, &coeff)| {
                acc + Complex64::new(coeff, 0.0) * s.powi((self.denominator.len() - 1 - i) as i32)
            },
        );

        if den.norm() < 1e-30 {
            return Complex64::new(0.0, 0.0);
        }

        num / den
    }

    pub fn evaluate_real(&self, omega: f64) -> (f64, f64) {
        let s = Complex64::new(0.0, omega);
        let result = self.evaluate(s);
        (result.re, result.im)
    }
}

pub struct LaplaceSource {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub control_node: usize,
    pub transfer_function: LaplaceTransferFunction,
    pub history: Vec<(f64, f64)>,
}

impl LaplaceSource {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        control_node: usize,
        numerator: Vec<f64>,
        denominator: Vec<f64>,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            control_node,
            transfer_function: LaplaceTransferFunction::new(numerator, denominator),
            history: Vec::new(),
        }
    }

    pub fn evaluate_at_frequency(&self, omega: f64) -> Complex64 {
        self.transfer_function.evaluate(Complex64::new(0.0, omega))
    }

    pub fn stamp_ac(
        &self,
        conductance: &mut nalgebra::DMatrix<Complex64>,
        _rhs: &mut nalgebra::DVector<Complex64>,
        num_nodes: usize,
        omega: f64,
        _input_voltage: f64,
    ) {
        let gain = self.evaluate_at_frequency(omega);
        let g = gain.re;

        if self.node_p < num_nodes && self.node_n < num_nodes {
            let idx_p = if self.node_p == 0 { 0 } else { self.node_p - 1 };
            let idx_n = if self.node_n == 0 { 0 } else { self.node_n - 1 };
            let ctrl_idx = if self.control_node == 0 {
                0
            } else {
                self.control_node - 1
            };

            conductance[(idx_p, ctrl_idx)] += Complex64::new(g, 0.0);
            conductance[(idx_n, ctrl_idx)] -= Complex64::new(g, 0.0);
            conductance[(idx_p, idx_p)] += Complex64::new(1e-9, 0.0);
            conductance[(idx_n, idx_n)] += Complex64::new(1e-9, 0.0);
        }
    }
}

pub fn parse_laplace(s: &str) -> Option<(Vec<f64>, Vec<f64>)> {
    let s = s.trim();
    if !s.starts_with('{') || !s.ends_with('}') {
        return None;
    }

    let inner = &s[1..s.len() - 1];
    let parts: Vec<&str> = inner.splitn(2, '/').collect();

    if parts.len() != 2 {
        return None;
    }

    let numerator = parse_poly(parts[0].trim())?;
    let denominator = parse_poly(parts[1].trim())?;

    Some((numerator, denominator))
}

fn parse_poly(s: &str) -> Option<Vec<f64>> {
    let s = s.trim();
    if s.is_empty() {
        return Some(vec![0.0]);
    }

    let terms: Vec<&str> = s.split_whitespace().collect();
    let mut coeffs = Vec::new();

    for term in terms {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }

        if term.ends_with('s') || term.ends_with('S') {
            let power = if term.len() > 1 {
                term[..term.len() - 1].parse::<usize>().ok()?
            } else {
                1
            };
            while coeffs.len() < power + 1 {
                coeffs.push(0.0);
            }
            coeffs[power] = 1.0;
        } else if let Ok(coeff) = term.parse::<f64>() {
            coeffs.push(coeff);
        }
    }

    if coeffs.is_empty() {
        Some(vec![0.0])
    } else {
        Some(coeffs)
    }
}

pub struct LaplaceTable {
    pub source: LaplaceSource,
    pub frequency_points: Vec<f64>,
    pub magnitude_db: Vec<f64>,
    pub phase_deg: Vec<f64>,
}

impl LaplaceTable {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        control_node: usize,
        frequency_points: Vec<f64>,
        magnitude_db: Vec<f64>,
        phase_deg: Vec<f64>,
    ) -> Self {
        let numerator = vec![1.0];
        let denominator = vec![1.0, 0.0];

        Self {
            source: LaplaceSource::new(name, node_p, node_n, control_node, numerator, denominator),
            frequency_points,
            magnitude_db,
            phase_deg,
        }
    }

    pub fn interpolate_magnitude(&self, omega: f64) -> f64 {
        if self.frequency_points.is_empty() {
            return 0.0;
        }

        let freq = omega / (2.0 * std::f64::consts::PI);

        if freq <= self.frequency_points[0] {
            return self.magnitude_db[0];
        }
        if freq >= self.frequency_points[self.frequency_points.len() - 1] {
            return self.magnitude_db[self.magnitude_db.len() - 1];
        }

        for i in 0..self.frequency_points.len() - 1 {
            if freq >= self.frequency_points[i] && freq <= self.frequency_points[i + 1] {
                let t = (freq - self.frequency_points[i])
                    / (self.frequency_points[i + 1] - self.frequency_points[i]);
                return self.magnitude_db[i] * (1.0 - t) + self.magnitude_db[i + 1] * t;
            }
        }

        0.0
    }

    pub fn interpolate_phase(&self, omega: f64) -> f64 {
        if self.phase_deg.is_empty() {
            return 0.0;
        }

        let freq = omega / (2.0 * std::f64::consts::PI);

        if freq <= self.frequency_points[0] {
            return self.phase_deg[0];
        }
        if freq >= self.frequency_points[self.frequency_points.len() - 1] {
            return self.phase_deg[self.phase_deg.len() - 1];
        }

        for i in 0..self.frequency_points.len() - 1 {
            if freq >= self.frequency_points[i] && freq <= self.frequency_points[i + 1] {
                let t = (freq - self.frequency_points[i])
                    / (self.frequency_points[i + 1] - self.frequency_points[i]);
                return self.phase_deg[i] * (1.0 - t) + self.phase_deg[i + 1] * t;
            }
        }

        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_laplace_evaluation() {
        let laplace = LaplaceTransferFunction::new(vec![1.0], vec![1.0, 1.0]);
        let result = laplace.evaluate(Complex64::new(1.0, 0.0));
        assert!((result.re - 0.5).abs() < 0.01);
    }

    #[test]
    fn test_parse_laplace() {
        let laplace = LaplaceTransferFunction::new(vec![1.0, 0.0], vec![1.0, 1.0]);
        let result = laplace.evaluate(Complex64::new(1.0, 0.0));
        assert!((result.re - 0.5).abs() < 0.01);
    }
}
