//! Adaptive UIC for linear networks with multiple storage elements.
use super::{
    Capacitor, Circuit, CurrentSource, DVector, ElementState, Inductor, Resistor, Result,
    SpicError, VoltageSource,
};
use crate::{
    analysis::{TransientAnalysis, TransientStepCounts},
    circuit::elements::MutualInductor,
    solver::{mna::TransientWorkspace, IntegrationMethod, TimestepController},
};
use std::{any::Any, collections::HashMap};

// A K card can precede either winding. Check the live, positive L values
// after the caller has verified the concrete type of every element.
fn validate_pairs(circuit: &Circuit, pairs: &[&MutualInductor]) -> Option<()> {
    let mut windings = HashMap::new();
    for element in circuit.elements() {
        let device = element.as_ref() as &dyn Any;
        if let Some(l) = device.downcast_ref::<Inductor>() {
            if windings
                .insert(l.name.to_ascii_lowercase(), l.value)
                .is_some()
            {
                return None;
            }
        }
    }
    for pair in pairs {
        // Consuming the windings excludes self-coupling and larger groups,
        // where pairwise bounds alone cannot establish passivity.
        let a = windings.remove(&pair.inductor1_name.to_ascii_lowercase())?;
        let b = windings.remove(&pair.inductor2_name.to_ascii_lowercase())?;
        let stored = pair.mutual_inductance?;
        // Edits may leave M stale. Also exclude a perfect pair, including
        // one where rounding erased the leakage inductance.
        if stored != MutualInductor::pair_value(a, b, pair.coupling_factor)?
            || stored.abs() >= MutualInductor::pair_value(a, b, 1.)?
        {
            return None;
        }
    }
    Some(())
}

enum Probe {
    Voltage(usize, usize),
    Current(String),
}

impl Probe {
    fn read(&self, v: &DVector<f64>, state: &ElementState) -> Option<f64> {
        match self {
            Self::Voltage(p, n) => Some(
                TransientAnalysis::node_voltage(v, *p) - TransientAnalysis::node_voltage(v, *n),
            ),
            Self::Current(name) => state.branch_currents.get(name).copied(),
        }
    }
}

struct Storage {
    probe: Probe,
    weight: f64,
    initial: f64,
    last: f64,
    slope: f64,
    slope_noise: f64,
}

impl Storage {
    fn roundoff(&self) -> f64 {
        64. * f64::EPSILON * self.initial.abs()
    }
}

pub(in crate::analysis::transient) struct PassiveSteps {
    storage: Vec<Storage>,
    peak_slope: f64,
    previous_step: Option<f64>,
}

impl PassiveSteps {
    // Additional trial stamps are only safe for known, stateless devices.
    // A custom element can expose a different inner model via as_any().
    pub(in crate::analysis::transient) fn new(
        circuit: &Circuit,
        voltages: &DVector<f64>,
        state: &ElementState,
    ) -> Option<Self> {
        let mut storage = Vec::new();
        let mut pairs = Vec::new();
        let mut active = false;
        for element in circuit.elements() {
            let device = element.as_ref() as &dyn Any;
            let (value, probe) = if let Some(c) = device.downcast_ref::<Capacitor>() {
                (c.value, Probe::Voltage(c.node_p, c.node_n))
            } else if let Some(l) = device.downcast_ref::<Inductor>() {
                (l.value, Probe::Current(l.name.to_ascii_lowercase()))
            } else if let Some(pair) = device.downcast_ref::<MutualInductor>() {
                pairs.push(pair);
                continue;
            } else if let Some(r) = device.downcast_ref::<Resistor>() {
                if !r.valid_temperature_model() {
                    return None;
                }
                active |= r.value < 0.;
                continue;
            } else if device
                .downcast_ref::<VoltageSource>()
                .is_some_and(|v| v.waveform.is_none())
                || device
                    .downcast_ref::<CurrentSource>()
                    .is_some_and(|i| i.waveform.is_none())
            {
                continue;
            } else {
                return None;
            };
            if value <= 0. || !value.is_finite() {
                return None;
            }
            let initial = probe.read(voltages, state)?;
            storage.push(Storage {
                probe,
                weight: value.sqrt(),
                initial,
                last: initial,
                slope: 0.,
                slope_noise: 0.,
            });
        }
        if !pairs.is_empty() {
            validate_pairs(circuit, &pairs)?;
        }
        // One mode without a negative resistor has a closed form, so its
        // caller only gets here when nothing changes.
        (storage.len() >= 2 || active && !storage.is_empty()).then_some(Self {
            storage,
            peak_slope: 0.,
            previous_step: None,
        })
    }

    /// Compare the Euler startup trial to two private half steps, both Euler.
    /// Neither half step contributes to the accepted clock, history or outputs.
    pub(in crate::analysis::transient) fn needs_retry(
        &self,
        circuit: &Circuit,
        initial: &ElementState,
        trial: (&DVector<f64>, &ElementState),
        reltol: f64,
        counts: &mut TransientStepCounts,
        workspace: &mut TransientWorkspace,
    ) -> bool {
        // An optional half-step stamp may overflow even when the actual full
        // step solved and passed the equation checks. Preserve that valid trial.
        self.estimate(circuit, initial, trial, reltol, counts, workspace)
            .unwrap_or_else(|error| {
                counts.unavailable_estimates += 1;
                log::debug!("Skipping unavailable passive startup estimate: {error}");
                false
            })
    }

    fn estimate(
        &self,
        circuit: &Circuit,
        initial: &ElementState,
        trial: (&DVector<f64>, &ElementState),
        reltol: f64,
        counts: &mut TransientStepCounts,
        workspace: &mut TransientWorkspace,
    ) -> Result<bool> {
        let (full_voltages, full) = trial;
        let h = full.time * 0.5;
        let mut fine = initial.clone();
        fine.integration.method = IntegrationMethod::BackwardEuler;
        fine.time = h;
        // Keep the history private but borrow the main solver. An unequal
        // half-step stamp releases the full-step LU before factoring. The
        // second Euler half-step can then use the first half-step's LU.
        counts.estimate_solves += 1;
        let middle = TransientAnalysis::solve_linear_step(circuit, h, &mut fine, workspace)?;
        TransientAnalysis::update_device_state(circuit, &middle, h, &mut fine, false)?;
        fine.time = full.time;
        counts.estimate_solves += 1;
        let refined = TransientAnalysis::solve_linear_step(circuit, h, &mut fine, workspace)?;

        // Compare changes in (sqrt(C) * Vc, sqrt(L) * Il). The components
        // share units and a steady, already charged device cannot mask a
        // large relative error in the changing part of the circuit. Keep
        // each winding current visible even when their fluxes nearly cancel.
        let mut difference = 0_f64;
        let mut scale = 0_f64;
        for s in &self.storage {
            let (Some(a), Some(b)) = (
                s.probe.read(full_voltages, full),
                s.probe.read(&refined, &fine),
            ) else {
                return Err(SpicError::Analysis(
                    "missing passive startup current".into(),
                ));
            };
            let excursion = (a - s.initial).abs().max((b - s.initial).abs());
            if excursion <= s.roundoff() {
                continue;
            }
            difference = difference.hypot(s.weight * (a - b));
            scale = scale.hypot(s.weight * excursion);
        }
        if !difference.is_finite() || !scale.is_finite() {
            return Err(SpicError::Analysis(
                "non-finite passive startup error estimate".into(),
            ));
        }
        // The leading Euler error is proportional to h². Two half steps
        // contribute half that error, leaving half in the observed difference.
        Ok(difference > (0.5 * reltol) * scale)
    }

    /// For a small modal advance z, the leading relative phase errors
    /// of trapezoidal and constant-step BDF2 are z²/12 and z²/3. Use the
    /// larger observed change as a proxy for z and target reltol² with
    /// a two-thirds safety factor. This is a heuristic on variable grids.
    pub(in crate::analysis::transient) fn next_step(
        &mut self,
        v: &DVector<f64>,
        state: &ElementState,
        dt: f64,
        interval: f64,
        voltage_change: f64,
        controller: &TimestepController,
    ) -> f64 {
        let first = self.previous_step.is_none();
        let reltol = controller.reltol;
        let change = voltage_change.max(self.accept(v, state, dt, reltol));
        let scaled = change
            / match state.integration.method {
                IntegrationMethod::Trapezoidal => 12_f64.sqrt(),
                IntegrationMethod::Gear => 3_f64.sqrt(),
                IntegrationMethod::BackwardEuler => 1.,
            };
        if first || state.integration.method == IntegrationMethod::BackwardEuler {
            return controller.suggest_timestep(interval, scaled);
        }
        let factor =
            ((2. / 3.) * reltol / scaled).clamp(controller.shrink_factor, controller.grow_factor);
        interval * factor
    }

    /// The voltage controller can miss small signals beside fixed rails.
    /// Compare changes in slope to the current slope norm with a floor
    /// based on the peak, so a decaying mode can eventually take long steps.
    fn accept(&mut self, v: &DVector<f64>, state: &ElementState, dt: f64, reltol: f64) -> f64 {
        let mut change = 0_f64;
        let mut speed = 0_f64;
        for s in &mut self.storage {
            let Some(value) = s.probe.read(v, state) else {
                continue;
            };
            // Differencing nearly equal samples amplifies rounding by 1/dt.
            // Discount the uncertainty of both secants before measuring
            // curvature. Clipping each slope separately can create false
            // curvature when a nearly constant signal crosses the floor.
            let resolution = 64. * f64::EPSILON * value.abs().max(s.last.abs());
            let slope_noise = s.weight * resolution / dt;
            let slope = s.weight * (value - s.last) / dt;
            let bend = ((slope - s.slope).abs() - slope_noise - s.slope_noise).max(0.);
            change = change.hypot(bend);
            speed = speed.hypot((slope.abs() - slope_noise).max(0.));
            s.last = value;
            s.slope = slope;
            s.slope_noise = slope_noise;
        }
        let previous = self.previous_step.replace(dt);
        self.peak_slope = self.peak_slope.max(speed);
        if self.peak_slope == 0. || !self.peak_slope.is_finite() || !change.is_finite() {
            return 0.;
        }
        // Consecutive secant slopes are centered (dt + previous) / 2
        // apart. Estimate their relative change over the current interval.
        match previous {
            Some(h) => (change / speed.max(self.peak_slope * reltol.sqrt())) * (2. / (1. + h / dt)),
            None => reltol,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disjoint_pairs_with_live_signed_mutual_stamps_enable_trials() {
        let mut circuit = Circuit::new("two transformers");
        let pair = |k, mutual| {
            let mut pair = MutualInductor::new("K1", "lp", "LS", k);
            pair.mutual_inductance = mutual;
            Box::new(pair)
        };
        let first = circuit.add_element(pair(-0.5, Some(-1.)));
        let mut state = ElementState::new();
        for (name, value) in [("LP", 1.), ("Ls", 4.), ("LA", 1.), ("LB", 4.)] {
            let node = circuit.get_or_create_node(name);
            circuit.add_element(Box::new(Inductor::new(name, node, 0, value)));
            state.branch_currents.insert(name.to_ascii_lowercase(), 0.);
        }
        let second = circuit.add_element(Box::new(
            MutualInductor::new("K2", "la", "lb", 0.5).with_mutual_inductance(1.),
        ));
        let enabled =
            |circuit: &Circuit| PassiveSteps::new(circuit, &DVector::zeros(4), &state).is_some();
        assert!(enabled(&circuit));

        // A live winding edit does not change the stored K stamp.
        circuit.elements_mut()[1].set_value(2.);
        assert!(!enabled(&circuit));
        circuit.elements_mut()[1].set_value(1.);
        assert!(enabled(&circuit));
        for (k, mutual) in [
            (-0.5, Some(1.)),
            (0.5, None),
            (0.5, Some(f64::NAN)),
            (f64::NAN, Some(1.)),
            (1., Some(2.)),
            (-1., Some(-2.)),
        ] {
            circuit.elements_mut()[first] = pair(k, mutual);
            assert!(!enabled(&circuit));
        }
        circuit.elements_mut()[first] = pair(0.5, Some(1.));
        // Each individual M is correct, but the two pairs share LP.
        circuit.elements_mut()[second] =
            Box::new(MutualInductor::new("K2", "Lp", "lb", 0.5).with_mutual_inductance(1.));
        assert!(!enabled(&circuit));
    }
}
