use nalgebra::DVector;

#[derive(Debug, Clone, Copy)]
pub enum IntegrationMethod {
    Trapezoidal,
    Gear,
}

#[derive(Debug, Clone, Default)]
pub struct BreakpointTable {
    times: Vec<f64>,
}

impl BreakpointTable {
    pub fn new() -> Self {
        Self { times: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            times: Vec::with_capacity(capacity),
        }
    }

    pub fn add_breakpoint(&mut self, t: f64) {
        if t > 0.0 {
            self.times.push(t);
        }
    }

    pub fn add_breakpoints(&mut self, times: &[f64]) {
        for &t in times {
            self.add_breakpoint(t);
        }
    }

    pub fn finalize(&mut self) {
        self.times
            .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        self.times.dedup();
    }

    /// Call `finalize` after adding breakpoints, before querying them.
    pub fn next_breakpoint(&self, current_time: f64) -> Option<f64> {
        let next = self.times.partition_point(|&t| t <= current_time);
        self.times.get(next).copied()
    }

    pub fn is_breakpoint_time(&self, t: f64, tolerance: f64) -> bool {
        self.times.iter().any(|&bt| (bt - t).abs() < tolerance)
    }

    pub fn clear(&mut self) {
        self.times.clear();
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }
}

pub struct Trapezoidal {
    pub order: usize,
}

impl Default for Trapezoidal {
    fn default() -> Self {
        Self { order: 2 }
    }
}

impl Trapezoidal {
    pub fn new(order: usize) -> Self {
        Self { order }
    }

    pub fn integrate(&self, y_n: f64, y_n1: f64, dt: f64) -> f64 {
        (y_n + y_n1) * dt / 2.0
    }

    pub fn derivative(&self, y_n1: f64, y_n: f64, dt: f64) -> f64 {
        (y_n1 - y_n) / dt
    }

    pub fn coefficients(&self, dt: f64) -> (f64, f64) {
        match self.order {
            1 => (1.0 / dt, -1.0 / dt),
            _ => (2.0 / dt, -2.0 / dt),
        }
    }
}

pub struct Gear {
    pub order: usize,
}

impl Default for Gear {
    fn default() -> Self {
        Self { order: 2 }
    }
}

impl Gear {
    pub fn new(order: usize) -> Self {
        Self {
            order: order.clamp(1, 6),
        }
    }

    pub fn coefficients(&self, dt: f64) -> Vec<f64> {
        match self.order {
            1 => vec![1.0 / dt, -1.0 / dt],
            2 => vec![1.5 / dt, -2.0 / dt, 0.5 / dt],
            3 => vec![
                11.0 / (6.0 * dt),
                -18.0 / (6.0 * dt),
                9.0 / (6.0 * dt),
                -1.5 / (6.0 * dt),
            ],
            _ => vec![1.0 / dt, -1.0 / dt],
        }
    }

    pub fn integrate(&self, y: &[f64], dt: f64) -> f64
    where
        Self: Sized,
    {
        let coeffs = self.coefficients(dt);
        let n = y.len().min(coeffs.len());
        y.iter()
            .take(n)
            .zip(coeffs.iter())
            .map(|(yi, c)| yi * c)
            .sum()
    }
}

pub struct TimestepController {
    pub min_timestep: f64,
    pub max_timestep: f64,
    pub reltol: f64,
    pub abstol: f64,
    pub shrink_factor: f64,
    pub grow_factor: f64,
}

impl Default for TimestepController {
    fn default() -> Self {
        Self {
            min_timestep: 1e-12,
            max_timestep: 1e-1,
            reltol: 1e-3,
            abstol: 1e-6,
            shrink_factor: 0.5,
            grow_factor: 1.5,
        }
    }
}

impl TimestepController {
    pub fn new(min: f64, max: f64) -> Self {
        Self {
            min_timestep: min,
            max_timestep: max,
            ..Default::default()
        }
    }

    pub(crate) fn validate(&self) -> crate::Result<()> {
        if !(self.min_timestep > 0.0
            && self.max_timestep >= self.min_timestep
            && self.max_timestep.is_finite())
        {
            return Err(crate::SpicError::Analysis(
                "transient timestep bounds must be finite, positive and ordered".into(),
            ));
        }
        if !(self.shrink_factor > 0.0
            && self.shrink_factor < 1.0
            && self.grow_factor >= 1.0
            && self.grow_factor.is_finite())
        {
            return Err(crate::SpicError::Analysis(
                "transient shrink factor must be in (0, 1) and growth factor finite and at least 1"
                    .into(),
            ));
        }
        if !(self.reltol > 0.0
            && self.reltol.is_finite()
            && self.abstol >= 0.0
            && self.abstol.is_finite())
        {
            return Err(crate::SpicError::Analysis(
                "transient tolerances must be finite with reltol > 0 and abstol >= 0".into(),
            ));
        }
        Ok(())
    }

    pub fn compute_error(&self, y_new: &DVector<f64>, y_old: &DVector<f64>, _dt: f64) -> f64 {
        let diff = y_new - y_old;
        let scale = y_new.norm().max(y_old.norm()).max(1.0);
        diff.norm() / (scale + self.abstol)
    }

    pub fn suggest_timestep(&self, current_dt: f64, error: f64) -> f64 {
        if error > self.reltol {
            current_dt * self.shrink_factor
        } else if error < self.reltol * 0.1 {
            (current_dt * self.grow_factor).min(self.max_timestep)
        } else {
            current_dt
        }
    }

    pub fn clamp_timestep(&self, dt: f64) -> f64 {
        dt.max(self.min_timestep).min(self.max_timestep)
    }

    pub fn suggest_timestep_with_breakpoint(
        &self,
        current_dt: f64,
        error: f64,
        next_breakpoint: Option<f64>,
        current_time: f64,
    ) -> f64 {
        let dt_no_breakpoint = self.suggest_timestep(current_dt, error);
        if let Some(tbp) = next_breakpoint {
            let time_to_breakpoint = tbp - current_time;
            if time_to_breakpoint < dt_no_breakpoint {
                let dt_break = (time_to_breakpoint * 0.9).max(self.min_timestep);
                return dt_break;
            }
        }
        dt_no_breakpoint
    }
}
