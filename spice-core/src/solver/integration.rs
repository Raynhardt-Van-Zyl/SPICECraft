use crate::circuit::elements::CapacitorKey;
use nalgebra::DVector;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IntegrationMethod {
    /// First-order, strongly damped implicit integration.
    BackwardEuler,
    /// Second-order trapezoidal integration after a backward Euler startup.
    #[default]
    Trapezoidal,
    /// Variable-step second-order backward differentiation (BDF2).
    Gear,
}

/// Memory used only by transient elements. Update it once after a successful
/// solve. Newton iterations and rejected steps must see the same history.
#[derive(Clone, Default)]
pub(crate) struct IntegrationHistory {
    pub method: IntegrationMethod,
    pub previous_step: Option<f64>,
    capacitors: std::collections::HashMap<CapacitorKey, Sample>,
    // Junctions that conducted at time zero and have not turned off or
    // gained charge since.
    flooded: std::collections::HashSet<CapacitorKey>,
    /// Replaces the method for one step while such a junction discharges.
    damped: Option<IntegrationMethod>,
    inductors: std::collections::HashMap<String, Sample>,
}

#[derive(Clone, Copy, Default)]
struct Sample {
    previous: f64,
    older: f64,
    // Capacitor current or total voltage across an inductor.
    conjugate: f64,
}

/// Linear companion relation y = slope * (x - previous) - offset.
/// For a capacitor x is voltage and y current. For an inductor they swap.
pub(crate) struct Companion {
    pub slope: f64,
    previous: f64,
    offset: f64,
}

impl Companion {
    pub fn history(&self) -> f64 {
        self.slope.mul_add(self.previous, self.offset)
    }

    pub(crate) fn evaluate(&self, value: f64) -> f64 {
        self.slope.mul_add(value - self.previous, -self.offset)
    }
}

impl IntegrationHistory {
    // An unchanged voltage or current alone may hide a nonzero derivative.
    // Never apply this passive shortcut to semiconductor charge histories.
    pub(crate) fn passive_storage_unchanged(&self) -> bool {
        let idle = |s: &Sample| s.previous == s.older && s.conjugate == 0.;
        self.capacitors
            .iter()
            .all(|(key, s)| matches!(key, CapacitorKey::Discrete(_)) && idle(s))
            && self.inductors.values().all(idle)
    }

    /// A bias found by an operating-point solve is in equilibrium.
    pub fn forget_initial_charge(&mut self) {
        self.flooded.clear();
    }

    /// Choose the method of the next step. Initial conditions can force a
    /// junction to any voltage, and one step then removes most of its charge.
    /// A second-order method would extrapolate that rate and reverse the
    /// charge, so begin with backward Euler. Then use BDF2, which damps the
    /// error of the first rates. The trapezoidal rule would keep it as a
    /// ringing current that the fading junction cannot carry.
    pub fn follow_initial_discharge(&mut self, dt: f64) {
        const RESOLVED: f64 = 0.1;
        const SETTLED: f64 = 0.05;
        self.damped = None;
        let Some(h) = self.previous_step else { return };
        // Relative change of the charge if the last mean rate persists.
        let change = self
            .flooded
            .iter()
            .filter_map(|key| self.capacitors.get(key))
            .map(|s| ((s.previous - s.older) * (dt / h) / s.previous).abs())
            .fold(0.0, f64::max);
        if change > RESOLVED {
            self.damped = Some(IntegrationMethod::BackwardEuler);
        } else if change > SETTLED {
            self.damped = Some(IntegrationMethod::Gear);
        }
    }

    fn step_method(&self) -> IntegrationMethod {
        match self.method {
            IntegrationMethod::BackwardEuler => self.method,
            _ => self.damped.unwrap_or(self.method),
        }
    }

    fn companion(&self, value: f64, dt: f64, old: Sample) -> Companion {
        let base = value / dt;
        // Begin with backward Euler because neither a derivative nor a second
        // sample exists at t = 0. Restart Gear on excessive step growth to
        // keep its parasitic root r²/(1+2r) strictly inside the unit circle.
        let (slope, offset) = match (self.step_method(), self.previous_step) {
            (IntegrationMethod::Trapezoidal, Some(_)) => (2.0 * base, old.conjugate),
            (IntegrationMethod::Gear, Some(h)) if dt / h <= 2.0 => {
                let ratio = dt / h;
                let weight = ratio / (1.0 + ratio);
                (
                    base * (1.0 + weight),
                    base * ratio * weight * (old.previous - old.older),
                )
            }
            _ => (base, 0.0),
        };
        Companion {
            slope,
            previous: old.previous,
            offset,
        }
    }

    pub fn capacitor(&self, id: CapacitorKey, c: f64, dt: f64, voltage: f64) -> Companion {
        let old = self.capacitors.get(&id).copied().unwrap_or(Sample {
            previous: voltage,
            ..Sample::default()
        });
        self.companion(c, dt, old)
    }

    /// Integrate charge itself so a voltage-dependent capacitance uses
    /// I = dQ/dt. Linearize the companion at this Newton trial's voltage.
    pub fn charge_stamp(
        &self,
        id: CapacitorKey,
        dt: f64,
        voltage: f64,
        control: f64,
        (charge, capacitance, cross): (f64, f64, f64),
    ) -> (f64, f64, f64) {
        let derivative = self.capacitor(id, 1.0, dt, 0.0);
        let conductance = derivative.slope * capacitance;
        let transconductance = derivative.slope * cross;
        let history = conductance.mul_add(voltage, -derivative.evaluate(charge));
        (
            conductance,
            transconductance,
            transconductance.mul_add(control, history),
        )
    }

    /// `conducting` marks a junction with a diffusion charge in forward bias.
    /// Its initial discharge ends when it turns off or gains charge.
    pub fn accept_charge(&mut self, id: CapacitorKey, dt: f64, charge: f64, conducting: bool) {
        let grows = |old: &Sample| charge.abs() >= old.previous.abs();
        if !conducting || self.capacitors.get(&id).is_some_and(grows) {
            self.flooded.remove(&id);
        } else if !self.capacitors.contains_key(&id) {
            self.flooded.insert(id);
        }
        self.accept_capacitor(id, 1.0, dt, charge);
    }

    pub fn inductor(&self, name: &str, l: f64, dt: f64, current: f64, mutual: bool) -> Companion {
        let mut old = self
            .inductors
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or(Sample {
                previous: current,
                ..Sample::default()
            });
        // The self-inductance stamp includes the entire previous winding
        // voltage. Counting it again in the mutual stamp would duplicate it.
        if mutual {
            old.conjugate = 0.0;
        }
        self.companion(l, dt, old)
    }

    pub fn accept_capacitor(&mut self, id: CapacitorKey, c: f64, dt: f64, voltage: f64) {
        let model = self.capacitor(id, c, dt, voltage);
        self.capacitors.insert(
            id,
            Sample {
                previous: voltage,
                older: model.previous,
                conjugate: model.evaluate(voltage),
            },
        );
    }

    pub fn accept_inductor(&mut self, name: &str, current: f64, voltage: f64) {
        let old = self.inductors.entry(name.to_ascii_lowercase()).or_default();
        *old = Sample {
            previous: current,
            older: old.previous,
            conjugate: voltage,
        };
    }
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

    /// Uniform-step backward differentiation weights, newest sample first.
    /// The transient solver uses a separate variable-step formula for Gear.
    pub fn coefficients(&self, dt: f64) -> Vec<f64> {
        let (weights, denominator): (&[f64], f64) = match self.order.clamp(1, 6) {
            1 => (&[1.0, -1.0], 1.0),
            2 => (&[3.0, -4.0, 1.0], 2.0),
            3 => (&[11.0, -18.0, 9.0, -2.0], 6.0),
            4 => (&[25.0, -48.0, 36.0, -16.0, 3.0], 12.0),
            5 => (&[137.0, -300.0, 300.0, -200.0, 75.0, -12.0], 60.0),
            _ => (&[147.0, -360.0, 450.0, -400.0, 225.0, -72.0, 10.0], 60.0),
        };
        weights.iter().map(|w| (w / denominator) / dt).collect()
    }

    /// Estimate the derivative from equally spaced samples, newest first.
    /// Use the highest available order up to the requested order. A single
    /// sample (or none) supplies no change and returns zero.
    pub fn integrate(&self, y: &[f64], dt: f64) -> f64 {
        if y.len() < 2 {
            return 0.0;
        }
        let order = self.order.min(y.len() - 1);
        let coeffs = Self::new(order).coefficients(dt);
        // Subtract the current value first to reject a constant offset exactly.
        y.iter()
            .skip(1)
            .zip(&coeffs[1..])
            .map(|(yi, c)| (yi - y[0]) * c)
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

#[cfg(test)]
mod tests {
    use super::*;

    const JUNCTION: CapacitorKey = CapacitorKey::Diode(0);

    /// A trapezoidal history after unit steps with these charges.
    fn history(samples: &[(f64, bool)]) -> IntegrationHistory {
        let mut history = IntegrationHistory::default();
        for &(charge, conducting) in samples {
            history.accept_charge(JUNCTION, 1., charge, conducting);
            history.previous_step = Some(1.);
        }
        history
    }

    #[test]
    fn only_the_initial_discharge_of_a_conducting_junction_is_damped() {
        use IntegrationMethod::{BackwardEuler, Gear, Trapezoidal};
        let method = |samples: &[(f64, bool)], dt| {
            let mut history = history(samples);
            history.follow_initial_discharge(dt);
            history.step_method()
        };
        let restarts = |samples: &[(f64, bool)]| method(samples, 1.) != Trapezoidal;
        for sign in [1., -1.] {
            let falling = |charge: f64| [(sign * 100., true), (sign * charge, true)];
            for (charge, dt, expected) in [
                (3., 1., BackwardEuler),
                (90., 1., BackwardEuler),
                (92., 1., Gear),
                (96., 1., Trapezoidal),
                // The next step can be longer or shorter than the last one.
                (96., 2., Gear),
                (90., 0.1, Trapezoidal),
            ] {
                assert_eq!(method(&falling(charge), dt), expected, "{charge} {dt}");
            }
        }
        // It started in reverse bias, or turned off or gained charge since.
        assert!(!restarts(&[(-1., false), (100., true), (3., true)]));
        assert!(!restarts(&[(100., true), (3., false), (1., true)]));
        assert!(!restarts(&[(3., true), (100., true), (3., true)]));

        let mut equilibrium = history(&[(100., true)]);
        equilibrium.forget_initial_charge();
        equilibrium.accept_charge(JUNCTION, 1., 3., true);
        equilibrium.follow_initial_discharge(1.);
        assert_eq!(equilibrium.step_method(), Trapezoidal);

        // The caller's choice of backward Euler always holds.
        let mut euler = history(&[(100., true), (92., true)]);
        euler.method = BackwardEuler;
        euler.follow_initial_discharge(1.);
        assert_eq!(euler.step_method(), BackwardEuler);
    }
}
