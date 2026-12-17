use crate::analysis::{DCAnalysis, TransientResult};
use crate::circuit::elements::{
    uses_nonlinear_bias, Capacitor, CurrentSource, ElementState, ElementStateKey, ElementStateSlot,
    Inductor, MosfetState, SourceWaveform, VoltageSource, BSIM3, VDMOS,
};
use crate::circuit::Circuit;
use crate::solver::integration::BreakpointTable;
use crate::solver::{IntegrationMethod, MNAMatrix, TimestepController};
use crate::{Result, SpicError};
use nalgebra::DVector;

// The initial state at t=0 does not count as an accepted step.
const MAX_STEPS: usize = 100_000;
const MAX_RETRIES: usize = 32;

#[derive(Default)]
struct SourceEvents {
    breakpoints: BreakpointTable,
    // Sorted latest first. Each cap is activated exactly once, at its
    // source delay. A future high-frequency source must not limit earlier steps.
    sine_limits: Vec<(f64, f64)>,
}

impl SourceEvents {
    fn activate(&mut self, time: f64, mut limit: f64) -> f64 {
        while self
            .sine_limits
            .last()
            .is_some_and(|&(delay, _)| delay <= time)
        {
            let (_, step) = self.sine_limits.pop().unwrap();
            limit = limit.min(step);
        }
        limit
    }
}

pub struct TransientAnalysis {
    pub stop_time: f64,
    pub time_step: f64,
    pub method: IntegrationMethod,
    pub timestep_controller: TimestepController,
}

impl Default for TransientAnalysis {
    fn default() -> Self {
        Self::new(1e-3, 1e-6)
    }
}

impl TransientAnalysis {
    pub fn new(stop_time: f64, time_step: f64) -> Self {
        Self {
            stop_time,
            time_step,
            method: IntegrationMethod::Trapezoidal,
            timestep_controller: TimestepController {
                min_timestep: (time_step * 1e-3).max(1e-12).min(time_step),
                max_timestep: (time_step * 100.0).min(f64::MAX),
                ..TimestepController::default()
            },
        }
    }

    pub fn with_method(mut self, method: IntegrationMethod) -> Self {
        self.method = method;
        self
    }

    /// Return a trace through the exact stop time, or an error. A run is
    /// limited to 100,000 accepted steps and 32 retries per integration step.
    pub fn run(&self, circuit: &Circuit) -> Result<TransientResult> {
        self.run_window(circuit, 0.0, None)
    }

    /// Integrate from zero and return adaptive samples from `start_time` through
    /// `stop_time`, inclusive. A maximum step also applies before the first saved
    /// sample. All accepted steps count toward the same work limit.
    pub fn run_window(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
    ) -> Result<TransientResult> {
        if !self.stop_time.is_finite() || self.stop_time <= 0.0 {
            return Err(SpicError::Analysis(
                "transient stop time must be finite and positive".into(),
            ));
        }
        if !self.time_step.is_finite() || self.time_step <= 0.0 {
            return Err(SpicError::Analysis(
                "transient time step must be finite and positive".into(),
            ));
        }
        if !start_time.is_finite() || start_time < 0.0 || start_time >= self.stop_time {
            return Err(SpicError::Analysis(
                "transient start time must be finite, nonnegative and before the stop".into(),
            ));
        }
        if max_step.is_some_and(|limit| !limit.is_finite() || limit <= 0.0) {
            return Err(SpicError::Analysis(
                "transient maximum step must be finite and positive".into(),
            ));
        }
        let controller = &self.timestep_controller;
        controller.validate()?;
        // A per-run cap may be smaller than the controller's usual minimum.
        // Keep the caller's configured bounds intact for subsequent runs.
        let max_step = max_step.unwrap_or(controller.max_timestep);
        let clamp_step = |dt| controller.clamp_timestep(dt).min(max_step);
        let nonlinear = circuit
            .elements()
            .iter()
            .any(|e| uses_nonlinear_bias(e.as_ref()));
        let num_nodes = circuit.node_count();
        let mut time_points = Vec::new();
        let mut voltages = Vec::new();

        let mut t = 0.0;
        let mut roundoff = 0.0;
        let mut dt = clamp_step(self.time_step);
        let mut retries = 0;
        let mut accepted_steps = 0;

        let mut state = ElementState::new();
        state.integration.method = self.method;
        let matrix_size = num_nodes.saturating_sub(1);
        let mut solution_old = DVector::zeros(matrix_size);
        if nonlinear {
            DCAnalysis::update_device_state(circuit, &solution_old, &mut state);
        }
        Self::update_device_state(circuit, &solution_old, dt, &mut state);

        let mut events = self.source_events(circuit)?;
        let mut active_limit = max_step;

        if start_time == 0.0 {
            time_points.push(t);
            voltages.push(solution_old.clone());
        }

        while t < self.stop_time {
            if accepted_steps >= MAX_STEPS {
                return Err(SpicError::Analysis(format!(
                    "transient reached the {MAX_STEPS} step limit at t={t:e} s before stop time {:e} s",
                    self.stop_time
                )));
            }
            // Clip once to the next event. Applying the controller twice here
            // would grow retries and could send them straight back to a failed edge.
            active_limit = events.activate(t, active_limit);
            dt = dt.min(active_limit);
            let event = events.breakpoints.next_breakpoint(t);
            let mut boundary = event.unwrap_or(self.stop_time);
            if t < start_time {
                boundary = boundary.min(start_time);
            }
            // Compensated time summation keeps a run of 0.1 s steps on
            // its grid. Snap only to the *next* scheduled boundary when
            // rounding the step product leaves it one ulp short. Do not
            // coalesce distinct source events, even one ulp apart.
            let increment = dt - roundoff;
            let target = t + increment;
            let reaches_boundary = target >= boundary
                || (target > t
                    && target.next_up() == boundary
                    && boundary - target <= dt * (MAX_STEPS as f64 * f64::EPSILON));
            let t_next = if reaches_boundary { boundary } else { target };
            let step_dt = t_next - t;
            if step_dt <= 0.0 {
                return Err(SpicError::Analysis(format!(
                    "transient step {dt:e} s cannot advance time at t={t:e} s"
                )));
            }

            // Only the source evaluation time changes during a trial.
            // Failed solves leave the accepted device histories untouched.
            state.time = t_next;
            match Self::solve_step(circuit, step_dt, &mut state, nonlinear) {
                Ok(sol) => {
                    let error = controller.compute_error(&sol, &solution_old, step_dt);
                    // Keep the proposed dt for unclipped steps. Deriving it
                    // from t_next - t would feed rounding back into the clock.
                    let interval = if reaches_boundary { step_dt } else { dt };
                    roundoff = if reaches_boundary {
                        0.0
                    } else {
                        step_dt - increment
                    };
                    dt = clamp_step(controller.suggest_timestep(interval, error));
                    // Step growth on a flat plateau says nothing about the
                    // slope on the other side of a source corner. Resume at
                    // most at the initial step without growing a shorter retry.
                    if event == Some(t_next) {
                        dt = dt.min(clamp_step(self.time_step));
                    }
                    retries = 0;
                    t = t_next;
                    Self::update_device_state(circuit, &sol, step_dt, &mut state);
                    solution_old = sol;
                }
                Err(e @ SpicError::Analysis(_)) => return Err(e),
                Err(e) => {
                    state.time = t;
                    // Shrink the actual attempted interval, including steps
                    // clipped to a source breakpoint or the requested stop time.
                    let reduced = clamp_step(step_dt * controller.shrink_factor);
                    if retries >= MAX_RETRIES || t + reduced >= t_next || t + reduced <= t {
                        return Err(SpicError::Solver(format!(
                            "transient solve failed at t={t_next:e} s (step {step_dt:e} s, {retries} retries): {e}"
                        )));
                    }
                    dt = reduced;
                    retries += 1;
                    continue;
                }
            }

            accepted_steps += 1;
            if t >= start_time {
                time_points.push(t);
                voltages.push(solution_old.clone());
            }
        }

        Ok(TransientResult {
            time_points,
            voltages,
        })
    }

    fn solve_step(
        circuit: &Circuit,
        step: f64,
        state: &mut ElementState,
        nonlinear: bool,
    ) -> Result<DVector<f64>> {
        let stamp = |bias: &ElementState| MNAMatrix::stamp_transient(circuit, step, state, bias);
        if nonlinear {
            // Keep the candidate junction voltages and switch controls separate
            // from the accepted capacitor voltages and inductor currents.
            let mut dc = DCAnalysis::new();
            dc.newton.vntol = 1e-9;
            let (solution, bias) = dc.solve_bias(circuit, state.clone(), stamp)?;
            // Commit only a converged bias, including the switch controls.
            *state = bias;
            Ok(solution)
        } else {
            let mut mna = stamp(state)?;
            let solution = mna.solve_dc()?;
            state.branch_currents = mna.branch_current_solution(&solution);
            Ok(mna.node_solution(&solution))
        }
    }

    fn source_events(&self, circuit: &Circuit) -> Result<SourceEvents> {
        let mut events = SourceEvents::default();
        let bp = &mut events.breakpoints;
        for element in circuit.elements() {
            let waveform = element
                .as_any()
                .downcast_ref::<VoltageSource>()
                .and_then(|source| source.waveform.as_ref())
                .or_else(|| {
                    element
                        .as_any()
                        .downcast_ref::<CurrentSource>()
                        .and_then(|source| source.waveform.as_ref())
                });

            if let Some(waveform) = waveform {
                // A voltage-change estimate alone can miss whole cycles
                // when both sample times land on zero crossings. For a sine,
                // linear interpolation error relative to amplitude is bounded
                // by (ωh)²/8. Resolve at least 16 intervals per period, even
                // when users choose a loose controller tolerance.
                if let SourceWaveform::Sin {
                    amplitude,
                    frequency,
                    delay,
                    ..
                } = *waveform
                {
                    if amplitude != 0.0 && frequency != 0.0 && delay < self.stop_time {
                        let fraction =
                            (8.0 * self.timestep_controller.reltol).sqrt() / std::f64::consts::TAU;
                        let step = fraction.min(1.0 / 16.0) / frequency.abs();
                        if !(step > 0.0
                            && (self.stop_time - delay.max(0.0)) / step <= MAX_STEPS as f64)
                        {
                            return Err(SpicError::Analysis(format!(
                                "transient sine {} cannot be resolved within the {MAX_STEPS} step limit",
                                element.get_name()
                            )));
                        }
                        events.sine_limits.push((delay, step));
                    }
                }
                // Each pulse cycle needs at least one step. Refuse excessive
                // requests before expanding the periodic source into a vector.
                if waveform.pulse_cycles_until(self.stop_time) > MAX_STEPS + 1 {
                    return Err(SpicError::Analysis(format!(
                        "transient pulse {} exceeds the {MAX_STEPS} step limit",
                        element.get_name()
                    )));
                }
                bp.add_breakpoints(&waveform.breakpoints_until(self.stop_time));
                if bp.len() > MAX_STEPS {
                    bp.finalize();
                    if bp.len() > MAX_STEPS {
                        return Err(SpicError::Analysis(format!(
                            "transient breakpoints exceed the {MAX_STEPS} step limit"
                        )));
                    }
                }
            }
        }
        bp.finalize();
        events.sine_limits.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(events)
    }

    fn node_voltage(solution: &DVector<f64>, node_idx: usize) -> f64 {
        if node_idx == 0 {
            0.0
        } else {
            solution.get(node_idx - 1).copied().unwrap_or(0.0)
        }
    }

    fn update_device_state(
        circuit: &Circuit,
        solution: &DVector<f64>,
        dt: f64,
        state: &mut ElementState,
    ) {
        state.node_voltages.clear();
        state.clear_reactive_sample();

        for node_idx in 0..circuit.node_count() {
            state
                .node_voltages
                .insert(node_idx, Self::node_voltage(solution, node_idx));
        }

        for (element_id, element) in circuit.elements().iter().enumerate() {
            if let Some(capacitor) = element.as_any().downcast_ref::<Capacitor>() {
                let voltage = Self::node_voltage(solution, capacitor.node_p)
                    - Self::node_voltage(solution, capacitor.node_n);
                state
                    .integration
                    .accept_capacitor(element_id, capacitor.value, dt, voltage);
                state.set_scalar_slot(
                    ElementStateKey::new(element_id, ElementStateSlot::CapacitorVoltage),
                    voltage,
                );
            } else if let Some(inductor) = element.as_any().downcast_ref::<Inductor>() {
                let current = state
                    .branch_currents
                    .get(&inductor.name.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0.0);
                let voltage = Self::node_voltage(solution, inductor.node_p)
                    - Self::node_voltage(solution, inductor.node_n);
                state
                    .integration
                    .accept_inductor(&inductor.name, current, voltage);
                state.set_scalar_slot(
                    ElementStateKey::new(element_id, ElementStateSlot::InductorCurrent),
                    current,
                );
            } else if let Some(vdmos) = element.as_any().downcast_ref::<VDMOS>() {
                let vd = Self::node_voltage(solution, vdmos.node_d);
                let vg = Self::node_voltage(solution, vdmos.node_g);
                let vs = Self::node_voltage(solution, vdmos.node_s);
                let vb = Self::node_voltage(solution, vdmos.node_b);
                let vgs = vg - vs;
                let vds = vd - vs;
                let vbs = vb - vs;
                let (ids, gm, gds) = vdmos.compute_ids(vgs, vds, 27.0);
                let mosfet_state = MosfetState {
                    vgs,
                    vds,
                    vbs,
                    ids,
                    gm,
                    gds,
                };
                state.set_mosfet_state(element_id, mosfet_state);
            } else if let Some(bsim3) = element.as_any().downcast_ref::<BSIM3>() {
                let vd = Self::node_voltage(solution, bsim3.node_d);
                let vg = Self::node_voltage(solution, bsim3.node_g);
                let vs = Self::node_voltage(solution, bsim3.node_s);
                let vb = Self::node_voltage(solution, bsim3.node_b);
                let vgs = vg - vs;
                let vds = vd - vs;
                let vbs = vb - vs;
                let vbd = vb - vd;
                let (ids, gm, gds) = bsim3.ids(vgs, vds, vbs, vbd);
                let mosfet_state = MosfetState {
                    vgs,
                    vds,
                    vbs,
                    ids,
                    gm,
                    gds,
                };
                state.set_mosfet_state(element_id, mosfet_state);
            }
        }
        if state.time > 0.0 {
            state.integration.previous_step = Some(dt);
        }
    }
}

impl TransientResult {
    pub fn node_voltage(&self, node_idx: usize) -> Vec<(f64, f64)> {
        self.time_points
            .iter()
            .zip(self.voltages.iter())
            .map(|(t, v)| (*t, TransientAnalysis::node_voltage(v, node_idx)))
            .collect()
    }

    pub fn num_nodes(&self) -> usize {
        self.voltages.first().map(|v| v.len()).unwrap_or(0)
    }
}
