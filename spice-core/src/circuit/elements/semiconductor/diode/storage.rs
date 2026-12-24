//! Dynamic diode current at one trial step. The internal junction is
//! eliminated locally without exposing extra nodes in the time trace.

use super::super::depletion::CONDUCTING;
use super::{CapacitorKey, Diode, ElementState};
use crate::solver::integration::Companion;
use crate::stamping::EquationSystem;
use crate::{Result, SpicError};

struct Trial {
    voltage: f64,
    current: f64,
    slope: f64,
    charge: f64,
}

impl Diode {
    /// Solve Vj + Rs * (Ij + dQ/dt) = Vd. Q is the sum of depletion
    /// charge and diffusion charge TT * Ij. Newton trials share the same
    /// accepted integration history, even if the outer step is retried.
    fn trial(&self, vd: f64, derivative: &Companion) -> Result<Trial> {
        let (is, nvt) = self.junction_parameters();
        let reverse = self.breakdown((is, nvt));
        let depletion = self.depletion();
        let evaluate = |voltage: f64| {
            let (current, g) = Self::intrinsic(voltage, (is, nvt), reverse);
            let (q, c) = depletion.charge_and_slope(voltage);
            let charge = self.tt.mul_add(current, q);
            Trial {
                voltage,
                current: current + derivative.evaluate(charge),
                slope: derivative.slope.mul_add(self.tt.mul_add(g, c), g),
                charge,
            }
        };
        let error = || {
            SpicError::Solver(format!(
                "diode '{}' could not resolve its junction charge at {vd:e} V",
                self.name
            ))
        };
        let mut voltage = vd;
        let mut bracket = None;
        if self.rs > 0.0 {
            // In forward bias the I(V) and Q(V) curves are increasing and convex. Their
            // tangent at zero bounds the root from above. In forward bias
            // the inverse Shockley law gives a second, often tighter bound.
            let zero = evaluate(0.0);
            let drive = (-self.rs).mul_add(zero.current, vd);
            voltage = drive / self.rs.mul_add(zero.slope, 1.0);
            if drive > 0.0 && is > 0.0 {
                let factor = derivative.slope.mul_add(self.tt, 1.0);
                voltage = voltage.min(self.forward_bound(drive, is, nvt, factor));
            } else if let Some(b) = reverse.filter(|_| drive < 0.) {
                // The avalanche current has opposite curvature from the
                // depletion charge. Keep each local Newton trial bracketed.
                let factor = derivative.slope.mul_add(self.tt, 1.0);
                voltage = b.lower_bound(drive, self.rs, is, factor);
                bracket = Some((voltage, 0.));
            }
        }
        for _ in 0..64 {
            let trial = evaluate(voltage);
            if !trial.charge.is_finite() || !trial.current.is_finite() || !trial.slope.is_finite() {
                return Err(error());
            }
            if self.rs == 0.0 {
                return Ok(trial);
            }
            let residual = self.rs.mul_add(trial.current, voltage - vd);
            let step = residual / self.rs.mul_add(trial.slope, 1.0);
            if step.abs() <= 16.0 * f64::EPSILON * (nvt + voltage.abs()) {
                return Ok(trial);
            }
            let candidate = voltage - step;
            voltage = if let Some((lo, hi)) = &mut bracket {
                if residual > 0. {
                    *hi = voltage;
                } else {
                    *lo = voltage;
                }
                if candidate > *lo && candidate < *hi {
                    candidate
                } else {
                    lo.midpoint(*hi)
                }
            } else {
                candidate
            };
        }
        Err(error())
    }

    /// An isolated element stamp has no accepted charge history. Start
    /// backward Euler at the previous bias, with zero displacement current.
    pub(super) fn stamp_euler(&self, eq: &mut EquationSystem, dt: f64, vd: f64) {
        let (vj, current, gj) = self.junction_solution(vd);
        let (_, cj) = self.depletion().charge_and_slope(vj);
        let slope = gj + (cj + self.tt * gj) / dt;
        let denominator = self.rs.mul_add(slope, 1.0);
        eq.stamp_capacitor(
            self.node_p,
            self.node_n,
            slope / denominator,
            slope.mul_add(vj, -current) / denominator,
        );
    }

    pub(super) fn stamp_storage(
        &self,
        eq: &mut EquationSystem,
        dt: f64,
        accepted: &ElementState,
        id: usize,
        vd: f64,
    ) -> Result<()> {
        let derivative = accepted
            .integration
            .capacitor(CapacitorKey::Diode(id), 1.0, dt, 0.0);
        let trial = self.trial(vd, &derivative)?;
        // Differentiate the local junction equation implicitly. Form the
        // source term at Vj before division to avoid subtracting large Rs drops.
        let denominator = self.rs.mul_add(trial.slope, 1.0);
        let g = trial.slope / denominator;
        let history = trial.slope.mul_add(trial.voltage, -trial.current) / denominator;
        eq.stamp_capacitor(self.node_p, self.node_n, g, history);
        Ok(())
    }

    /// Voltage and capacitance of the junction while `current` charges it.
    /// That current passes the series resistor too.
    pub(crate) fn charged_junction(&self, vd: f64, current: f64) -> (f64, f64) {
        let (voltage, _, _) = self.junction_solution((-self.rs).mul_add(current, vd));
        (voltage, self.storage_charge(voltage).1)
    }

    pub(crate) fn accept_storage(
        &self,
        state: &mut ElementState,
        id: usize,
        dt: f64,
        vd: f64,
        junction_ic: Option<f64>,
    ) -> Result<()> {
        let key = CapacitorKey::Diode(id);
        let (charge, voltage) = if state.time == 0.0 {
            // There is no displacement current at equilibrium. A trial step
            // from zero charge would introduce an artificial drop across Rs
            // that depends on the first timestep.
            let (vj, current) = if let Some(vj) = junction_ic {
                // UIC sets the internal junction directly. Rs has already
                // been accounted for in the time-zero terminal solution.
                let params = self.junction_parameters();
                (vj, Self::intrinsic(vj, params, self.breakdown(params)).0)
            } else {
                let (vj, current, _) = self.junction_solution(vd);
                (vj, current)
            };
            let (depletion, _) = self.depletion().charge_and_slope(vj);
            let charge = self.tt.mul_add(current, depletion);
            if !charge.is_finite() {
                return Err(SpicError::Solver(format!(
                    "diode '{}' has non-finite initial charge at {vd:e} V",
                    self.name
                )));
            }
            (charge, vj)
        } else {
            let derivative = state.integration.capacitor(key, 1.0, dt, 0.0);
            let trial = self.trial(vd, &derivative)?;
            (trial.charge, trial.voltage)
        };
        let conducting = self.tt > 0.0 && voltage > CONDUCTING;
        state.integration.accept_charge(key, dt, charge, conducting);
        Ok(())
    }
}
