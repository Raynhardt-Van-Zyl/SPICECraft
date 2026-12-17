use crate::circuit::Circuit;
use crate::Result;
use nalgebra::{DMatrix, DVector};

#[derive(Clone, Copy)]
pub struct NewtonRaphson {
    pub max_iterations: usize,
    pub tolerance: f64,
    pub reltol: f64,
    pub vntol: f64,
}

impl Default for NewtonRaphson {
    fn default() -> Self {
        Self {
            max_iterations: 100,
            tolerance: 1e-9,
            reltol: 1e-3,
            vntol: 1e-6,
        }
    }
}

impl NewtonRaphson {
    pub fn new(max_iterations: usize, tolerance: f64) -> Self {
        Self {
            max_iterations,
            tolerance,
            reltol: 1e-3,
            vntol: 1e-6,
        }
    }

    pub fn solve<F>(
        &self,
        circuit: &Circuit,
        initial_guess: &DVector<f64>,
        eval_fn: F,
    ) -> Result<DVector<f64>>
    where
        F: Fn(&DVector<f64>, &mut DMatrix<f64>, &mut DVector<f64>),
    {
        let num_nodes = circuit.node_count();
        let mut x = initial_guess.clone();
        let mut f = DVector::zeros(num_nodes);
        let mut j = DMatrix::zeros(num_nodes, num_nodes);

        for _iteration in 0..self.max_iterations {
            eval_fn(&x, &mut j, &mut f);

            let norm = f.norm();
            if norm < self.tolerance {
                return Ok(x);
            }

            if let Some(delta) = j.clone().lu().solve(&(-&f)) {
                x += &delta;

                let dx_norm = delta.norm();
                if dx_norm < self.tolerance {
                    return Ok(x);
                }
            } else {
                return Err(crate::SpicError::SingularMatrix);
            }
        }

        Err(crate::SpicError::ConvergenceFailed {
            iterations: self.max_iterations,
        })
    }

    pub fn check_convergence(&self, x: &DVector<f64>, x_old: &DVector<f64>) -> bool {
        let dx = x - x_old;
        let dx_norm = dx.norm();
        let x_norm = x.norm();

        dx_norm < self.reltol * x_norm + self.vntol
    }
}

pub struct DampedNewtonRaphson {
    pub newton: NewtonRaphson,
    pub min_damping: f64,
    pub max_damping: f64,
}

impl Default for DampedNewtonRaphson {
    fn default() -> Self {
        Self {
            newton: NewtonRaphson::default(),
            min_damping: 0.01,
            max_damping: 1.0,
        }
    }
}

impl DampedNewtonRaphson {
    pub fn solve_damped<F>(
        &self,
        circuit: &Circuit,
        initial_guess: &DVector<f64>,
        eval_fn: F,
    ) -> Result<DVector<f64>>
    where
        F: Fn(&DVector<f64>, &mut DMatrix<f64>, &mut DVector<f64>),
    {
        let num_nodes = circuit.node_count();
        let mut x = initial_guess.clone();
        let mut f = DVector::zeros(num_nodes);
        let mut j = DMatrix::zeros(num_nodes, num_nodes);
        let mut damping = 1.0;

        for _iteration in 0..self.newton.max_iterations {
            eval_fn(&x, &mut j, &mut f);

            let norm = f.norm();
            if norm < self.newton.tolerance {
                return Ok(x);
            }

            if let Some(delta) = j.clone().lu().solve(&(-&f)) {
                let delta_clone = delta.clone();
                let x_old = x.clone();

                let mut converged = false;
                for _ in 0..10 {
                    let x_trial = &x + &(delta_clone.clone() * damping);
                    eval_fn(&x_trial, &mut j, &mut f);

                    if f.norm() < norm {
                        x = x_trial;
                        damping = (damping * 2.0).min(self.max_damping);
                        converged = true;
                        break;
                    }
                    damping *= 0.5;
                }

                if !converged && damping < self.min_damping {
                    x = x_old + &(delta * self.min_damping);
                    damping = self.min_damping;
                }
            } else {
                return Err(crate::SpicError::SingularMatrix);
            }
        }

        Err(crate::SpicError::ConvergenceFailed {
            iterations: self.newton.max_iterations,
        })
    }
}
