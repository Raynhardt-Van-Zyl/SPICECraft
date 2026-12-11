use crate::circuit::Circuit;
use crate::Result;
use nalgebra::{DMatrix, DVector};

pub const GMIN_START: f64 = 1.0;
pub const GMIN_END: f64 = 1e-12;
pub const GMIN_STEP_COUNT: usize = 10;
pub const SOURCE_STEP_COUNT: usize = 10;

pub struct GMinStepping {
    pub gmin: f64,
    pub start_gmin: f64,
    pub end_gmin: f64,
    pub step_count: usize,
}

impl Default for GMinStepping {
    fn default() -> Self {
        Self::new()
    }
}

impl GMinStepping {
    pub fn new() -> Self {
        Self {
            gmin: GMIN_START,
            start_gmin: GMIN_START,
            end_gmin: GMIN_END,
            step_count: GMIN_STEP_COUNT,
        }
    }

    pub fn with_params(start: f64, end: f64, steps: usize) -> Self {
        Self {
            gmin: start,
            start_gmin: start,
            end_gmin: end,
            step_count: steps,
        }
    }

    pub fn step_ratio() -> f64 {
        (GMIN_END / GMIN_START).powf(1.0 / GMIN_STEP_COUNT as f64)
    }

    pub fn next_step(&mut self) -> bool {
        let ratio = Self::step_ratio();
        self.gmin *= ratio;
        self.gmin >= self.end_gmin
    }

    pub fn reset(&mut self) {
        self.gmin = self.start_gmin;
    }

    pub fn apply_gmin_to_diode(&self, vd: f64, is: f64, vt: f64, n: f64) -> (f64, f64, f64) {
        let vdt = vd / (n * vt);
        let exp_vdt = vdt.exp();
        let id = is * (exp_vdt - 1.0);
        let gd = is * exp_vdt / (n * vt);
        let i_eq = id - gd * vd;
        (gd + self.gmin, i_eq, id)
    }
}

pub struct SourceStepping {
    pub source_factor: f64,
    pub step_count: usize,
}

impl Default for SourceStepping {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceStepping {
    pub fn new() -> Self {
        Self {
            source_factor: 0.0,
            step_count: SOURCE_STEP_COUNT,
        }
    }

    pub fn with_steps(steps: usize) -> Self {
        Self {
            source_factor: 0.0,
            step_count: steps,
        }
    }

    pub fn step(&mut self) -> bool {
        self.source_factor += 1.0 / self.step_count as f64;
        self.source_factor >= 1.0
    }

    pub fn reset(&mut self) {
        self.source_factor = 0.0;
    }
}

pub struct PseudoTransient {
    pub c_init: f64,
    pub time_constant: f64,
    pub max_time: f64,
}

impl Default for PseudoTransient {
    fn default() -> Self {
        Self::new()
    }
}

impl PseudoTransient {
    pub fn new() -> Self {
        Self {
            c_init: 1e3,
            time_constant: 1e-3,
            max_time: 10.0,
        }
    }

    pub fn with_params(c_init: f64, time_constant: f64, max_time: f64) -> Self {
        Self {
            c_init,
            time_constant,
            max_time,
        }
    }
}

pub struct ConvergenceAssist {
    pub gmin_stepping: GMinStepping,
    pub source_stepping: SourceStepping,
    pub pseudo_transient: PseudoTransient,
    pub use_gmin: bool,
    pub use_source: bool,
    pub use_pseudo_transient: bool,
    pub reltol: f64,
    pub abstol: f64,
}

impl Default for ConvergenceAssist {
    fn default() -> Self {
        Self::new()
    }
}

impl ConvergenceAssist {
    pub fn new() -> Self {
        Self {
            gmin_stepping: GMinStepping::new(),
            source_stepping: SourceStepping::new(),
            pseudo_transient: PseudoTransient::new(),
            use_gmin: true,
            use_source: true,
            use_pseudo_transient: true,
            reltol: 1e-6,
            abstol: 1e-9,
        }
    }

    pub fn with_tolerances(mut self, reltol: f64, abstol: f64) -> Self {
        self.reltol = reltol;
        self.abstol = abstol;
        self
    }

    pub fn with_gmin_disabled(mut self) -> Self {
        self.use_gmin = false;
        self
    }

    pub fn with_source_disabled(mut self) -> Self {
        self.use_source = false;
        self
    }

    pub fn with_pseudo_transient_disabled(mut self) -> Self {
        self.use_pseudo_transient = false;
        self
    }

    pub fn solve_with_gmin_stepping<F>(
        &mut self,
        circuit: &Circuit,
        eval_fn: F,
    ) -> Result<DVector<f64>>
    where
        F: Fn(&DVector<f64>, &mut DMatrix<f64>, &mut DVector<f64>, f64, f64),
    {
        let num_nodes = circuit.node_count().saturating_sub(1);
        if num_nodes == 0 {
            return Ok(DVector::zeros(1));
        }

        let mut x = DVector::zeros(num_nodes);
        let mut f = DVector::zeros(num_nodes);
        let mut j = DMatrix::zeros(num_nodes, num_nodes);

        self.gmin_stepping.reset();

        loop {
            for iteration in 0..100 {
                eval_fn(&x, &mut j, &mut f, self.gmin_stepping.gmin, 1.0);

                let norm = f.norm();
                if norm < 1e-9 {
                    return Ok(x);
                }

                if let Some(delta) = j.clone().lu().solve(&(-&f)) {
                    x += &delta;

                    let dx_norm = delta.norm();
                    if dx_norm < 1e-9 {
                        return Ok(x);
                    }
                } else {
                    break;
                }

                if iteration == 99 {
                    break;
                }
            }

            if !self.gmin_stepping.next_step() {
                break;
            }
        }

        Err(crate::SpicError::ConvergenceFailed {
            iterations: 100 * GMIN_STEP_COUNT,
        })
    }

    pub fn solve_with_source_stepping<F>(
        &mut self,
        circuit: &Circuit,
        eval_fn: F,
    ) -> Result<DVector<f64>>
    where
        F: Fn(&DVector<f64>, &mut DMatrix<f64>, &mut DVector<f64>, f64, f64),
    {
        let num_nodes = circuit.node_count().saturating_sub(1);
        if num_nodes == 0 {
            return Ok(DVector::zeros(1));
        }

        let mut x = DVector::zeros(num_nodes);
        let mut f = DVector::zeros(num_nodes);
        let mut j = DMatrix::zeros(num_nodes, num_nodes);

        self.source_stepping.reset();

        loop {
            let factor = self.source_stepping.source_factor;

            for iteration in 0..100 {
                eval_fn(&x, &mut j, &mut f, 0.0, factor);

                let norm = f.norm();
                if norm < 1e-9 {
                    if self.source_stepping.step() {
                        return Ok(x);
                    }
                    break;
                }

                if let Some(delta) = j.clone().lu().solve(&(-&f)) {
                    x += &delta;

                    let dx_norm = delta.norm();
                    if dx_norm < 1e-9 {
                        break;
                    }
                } else {
                    break;
                }

                if iteration == 99 {
                    break;
                }
            }

            if factor >= 1.0 {
                break;
            }
        }

        Err(crate::SpicError::ConvergenceFailed {
            iterations: 100 * SOURCE_STEP_COUNT,
        })
    }

    pub fn solve_combined<F>(&mut self, circuit: &Circuit, eval_fn: F) -> Result<DVector<f64>>
    where
        F: Fn(&DVector<f64>, &mut DMatrix<f64>, &mut DVector<f64>, f64, f64),
    {
        let mut total_iterations = 0usize;

        if self.use_gmin {
            let result = self.solve_with_gmin_stepping(circuit, &eval_fn);
            if result.is_ok() {
                return result;
            }
            total_iterations += 100 * GMIN_STEP_COUNT;
        }

        if self.use_source {
            self.source_stepping.reset();
            let result = self.solve_with_source_stepping(circuit, &eval_fn);
            if result.is_ok() {
                return result;
            }
            total_iterations += 100 * SOURCE_STEP_COUNT;
        }

        if self.use_pseudo_transient {
            let result = self.solve_pseudo_transient(circuit, &eval_fn);
            if result.is_ok() {
                return result;
            }
            total_iterations += 10000;
        }

        Err(crate::SpicError::ConvergenceFailed {
            iterations: total_iterations,
        })
    }

    pub fn solve_pseudo_transient<F>(
        &mut self,
        circuit: &Circuit,
        eval_fn: F,
    ) -> Result<DVector<f64>>
    where
        F: Fn(&DVector<f64>, &mut DMatrix<f64>, &mut DVector<f64>, f64, f64),
    {
        let num_nodes = circuit.node_count().saturating_sub(1);
        if num_nodes == 0 {
            return Ok(DVector::zeros(1));
        }

        let mut x = DVector::zeros(num_nodes);
        let mut f = DVector::zeros(num_nodes);
        let mut j = DMatrix::zeros(num_nodes, num_nodes);
        let mut time = 0.0;
        let dt = self.pseudo_transient.time_constant;

        loop {
            time += dt;

            if time > self.pseudo_transient.max_time {
                break;
            }

            eval_fn(&x, &mut j, &mut f, 0.0, 1.0);

            let c_eq =
                self.pseudo_transient.c_init * (-time / self.pseudo_transient.time_constant).exp();
            for i in 0..num_nodes {
                j[(i, i)] += c_eq;
                f[i] -= c_eq * x[i];
            }

            let norm = f.norm();
            if norm < 1e-9 {
                return Ok(x);
            }

            if let Some(delta) = j.clone().lu().solve(&(-&f)) {
                x += &delta;
            } else {
                break;
            }
        }

        Err(crate::SpicError::ConvergenceFailed { iterations: 10000 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gmin_stepping() {
        let mut gmin = GMinStepping::new();
        assert!(gmin.gmin > 1e-10);

        for _ in 0..9 {
            gmin.next_step();
        }

        assert!(gmin.gmin < 1e-6);
        assert!(gmin.gmin >= GMIN_END);
    }

    #[test]
    fn test_source_stepping() {
        let mut source = SourceStepping::new();
        assert_eq!(source.source_factor, 0.0);

        source.step();
        assert!(source.source_factor > 0.0);
    }
}
