mod startup;
pub use startup::TransientStartup;

use crate::analysis::{
    dc::{Accept, UNSETTLED},
    DCAnalysis, TransientResult,
};
use crate::circuit::elements::{
    junction_capacitors, uses_nonlinear_bias, Capacitor, CapacitorKey, CurrentSource, Diode,
    ElementState, ElementStateKey, ElementStateSlot, Inductor, MosfetState, SourceWaveform,
    VoltageSource, BSIM3, VDMOS,
};
use crate::circuit::{Circuit, CurrentControlledSwitch, Latches, VoltageControlledSwitch};
use crate::solver::integration::{BreakpointTable, IntegrationHistory};
use crate::solver::{mna::TransientWorkspace, IntegrationMethod, MNAMatrix, TimestepController};
use crate::{Result, SpicError};
use nalgebra::DVector;
use std::{collections::HashMap, f64::consts::TAU, ops::ControlFlow};

/// Accepted steps after which a run stops with an error, unless a session
/// sets another limit. The initial state at t=0 does not count as a step.
pub(crate) const DEFAULT_MAX_STEPS: usize = 100_000;

/// What a user can do about a run that needs too many steps.
const LIMIT_ADVICE: &str = "Shorten the run, or raise the limit with --tran-max-steps \
    (in Rust with SimulationSession::set_transient_max_steps)";
const MAX_RETRIES: usize = 32;
// Limit of the longer steps that follow a failed very short one, in seconds.
// They pass source edges, and a pulse must not disappear in them.
const LONGEST_DELAY: f64 = 1e-12;
/// How far the last two trials of a step may differ, in volts.
const STEP_TOLERANCE: f64 = 1e-9;
/// The same for a step that fails otherwise, as for an operating point.
const LAST_TOLERANCE: f64 = 1e-6;

/// The step up to an ideal edge without the sample just before the edge.
struct WholeStep {
    time: f64,
    state: ElementState,
    solution: DVector<f64>,
    length: f64,
    /// The length that the controller continues with.
    interval: f64,
}

#[derive(Default)]
struct SourceEvents<'a> {
    // Only switches in circuits with storage need a step on each side
    // of a conductance change. Keep the ordinary resistive grid intact.
    switches: Vec<Switch<'a>>,
    // A switch with hysteresis remembers a missed crossing, even in a
    // resistive circuit. Locate its transitions with or without storage.
    latching: bool,
    reactive: bool,
    switch_bracket: Option<SwitchBracket>,
    breakpoints: BreakpointTable,
    // Breakpoints at which the slope of a source changes.
    corners: BreakpointTable,
    // Right-continuous source jumps need a sample on each side, or a line
    // between the samples would be a ramp. Repeated PWL knots already sample
    // the left limit.
    jumps: BreakpointTable,
    // Sines may need a shorter step than the controller floor. Ramps
    // and passive UIC decay retain the ordinary minimum step.
    sines: StepLimits,
    sine_extrema: Vec<SineExtrema>,
    bounded: StepLimits,
    // One-shot step bounds after a PWL startup or a discontinuity.
    pwl_restarts: Vec<(f64, f64)>,
}

// Once the first trial changes a switch's conductance, retain its
// local time scale through retries and accepted steps on the old side.
struct SwitchBracket {
    end: f64,
    first_step: f64,
    resolution: f64,
}

// A single Euler restart can leave a fast pole almost at its old voltage.
// Jumping straight to the normal minimum then makes trapezoidal integration
// alternate across the new equilibrium. Resolve the first part of the decay
// without requiring device-specific time constants or private error estimates.
struct SwitchRestart {
    start: f64,
    first_step: f64,
    fraction: f64,
    remaining: usize,
}

impl SwitchRestart {
    const MAX_STEPS: usize = 512;

    fn new(start: f64, first_step: f64, controller: &TimestepController) -> Self {
        // At one time constant after the edge, aim for a step of order
        // sqrt(reltol) times that constant. For exceptionally small steps
        // or tolerances, allow enough geometric growth to get back to the
        // normal minimum within the budget. Avoid overflowing min / first.
        let recovery =
            ((controller.min_timestep.ln() - first_step.ln()) / Self::MAX_STEPS as f64).exp_m1();
        Self {
            start,
            first_step,
            fraction: controller.reltol.sqrt().max(recovery),
            remaining: Self::MAX_STEPS,
        }
    }

    fn next_step(&mut self, time: f64, suggested: f64, minimum: f64) -> f64 {
        // Count accepted intervals, including clips to other boundaries.
        self.remaining -= 1;
        if self.remaining == 0 {
            return minimum;
        }
        // Advance the temporary minimum with elapsed time. Bound growth
        // above it too: a large unrelated voltage can hide this transient
        // from the controller's whole-solution norm.
        let floor =
            (self.first_step + (time - self.start) * self.fraction).max(time.next_up() - time);
        suggested.clamp(floor, 2. * floor).min(minimum)
    }
}

enum Switch<'a> {
    Voltage(&'a VoltageControlledSwitch),
    Current(&'a CurrentControlledSwitch),
}

impl Switch<'_> {
    fn resistance(&self, state: &ElementState) -> f64 {
        match self {
            Self::Voltage(s) => s.resistance_for_control(s.control_voltage(state)),
            Self::Current(s) => s.resistance_for_state(Some(state)),
        }
    }
}

// Smooth turning points need no Euler restart. Keep one clock per drive,
// independent of the number of cycles and how soon a visitor may stop.
struct SineExtrema {
    start: f64,
    // A decayed burst must not clip steps for the rest of the run.
    end: f64,
    frequency: f64,
    first_turn: f64,
}

impl SineExtrema {
    fn new([start, end]: [f64; 2], frequency: f64, phase_deg: f64, damping: f64) -> Self {
        let phase = (phase_deg % 180.0) * frequency.signum() / 360.0;
        // exp(−αt) sin(ωt) turns where tan(ωt) = ω/α, not at the crest of
        // the carrier. The spacing of half a cycle stays the same.
        let crest = if damping == 0.0 {
            0.25
        } else {
            (TAU * frequency.abs()).atan2(damping) / TAU
        };
        Self {
            start,
            end,
            frequency: frequency.abs(),
            first_turn: (crest - phase).rem_euclid(0.5),
        }
    }

    fn next(&self, time: f64) -> f64 {
        // Extrema repeat every half cycle. Compute each one from the origin
        // to avoid accumulating roundoff over many cycles.
        let cycles = (time - self.start).max(0.0) * self.frequency;
        let index = (2.0 * (cycles - self.first_turn)).floor() + 1.0;
        self.start + (self.first_turn + 0.5 * index) / self.frequency
    }
}

/// Keep only the currently visible limits in the inner loop. Delays and
/// ramp starts are already breakpoints. Neither a future burst nor a
/// completed decay should restrict the whole transient.
#[derive(Default)]
struct StepLimits {
    future: Vec<(f64, f64, f64)>,
    active: Vec<(f64, f64)>,
}

impl StepLimits {
    fn add(&mut self, start: f64, end: f64, step: f64) {
        self.future.push((start, end, step));
    }

    fn finalize(&mut self) {
        self.future.sort_by(|a, b| b.0.total_cmp(&a.0));
    }

    fn at(&mut self, time: f64) -> f64 {
        self.active.retain(|&(end, _)| time < end);
        while self
            .future
            .last()
            .is_some_and(|&(start, _, _)| start <= time)
        {
            let (_, end, limit) = self.future.pop().unwrap();
            self.active.push((end, limit));
        }
        self.active
            .iter()
            .map(|&(_, h)| h)
            .fold(f64::INFINITY, f64::min)
    }
}

impl SourceEvents<'_> {
    // Like an ideal pulse jump, a switch edge can be narrower than
    // the controller minimum. An existing pulse jump already has a
    // clipped left limit, so don't scale that interval down twice.
    fn refine_switch(&mut self, end: f64, step: f64, initial: f64, pulse_jump: bool) -> bool {
        let edge = self.switch_bracket.get_or_insert_with(|| {
            let scale = if pulse_jump {
                initial
            } else {
                initial.min(step)
            };
            SwitchBracket {
                end,
                first_step: scale,
                resolution: 1e-6 * scale,
            }
        });
        edge.end = end;
        let spacing = end - end.next_down();
        step > edge.resolution.max(16. * spacing)
    }

    // A clipped interval may span only one representable time. Shrinking
    // it again can stall immediately or on the next compensated addition.
    // No later boundary lies before next_up. Ramp limits already allow
    // this spacing, but TMAX and active sine bounds must still permit it.
    fn step_after_boundary(
        &mut self,
        time: f64,
        elapsed: f64,
        suggested: f64,
        ceiling: f64,
    ) -> Result<f64> {
        let spacing = time.next_up() - time;
        if elapsed > spacing {
            return Ok(suggested);
        }
        let limit = ceiling.min(self.sines.at(time));
        if limit < spacing {
            return Err(SpicError::Analysis(format!(
                "transient step limit {limit:e} s cannot advance time at t={time:e} s"
            )));
        }
        Ok(suggested.max(spacing))
    }

    fn sine_extremum(&self, time: f64, end: f64, controller: &TimestepController) -> Option<f64> {
        // At a peak, a small net voltage change can hide curvature. Sample
        // the turning point without creating a short interval next to an
        // existing sample, a hard event, the output start or the stop time.
        // A reactive run starts with a tiny Euler step before any peak.
        if time == 0.0 && !self.latching {
            return None;
        }
        self.sine_extrema
            .iter()
            .filter(|drive| time < drive.end)
            .filter_map(|drive| {
                // The sine bound can undercut the controller minimum. For
                // a latch, a gap of 1e-4 cycles loses 2e-7 of the peak.
                let min_step = if self.latching {
                    controller.min_timestep.min(1e-4 / drive.frequency)
                } else {
                    controller.min_timestep
                };
                let peak = drive.next(time);
                let left = peak - time;
                let right = end - peak;
                if left < min_step || right < min_step {
                    return None;
                }
                // Linear interpolation loses at most ω²·left·right/2 of
                // the amplitude here. Keep peaks already resolved to the
                // same order as the initial Euler bound on the drive area.
                let bound =
                    (left * drive.frequency) * (right * drive.frequency) * (TAU * TAU / 2.0);
                (bound > controller.reltol.powi(2)).then_some(peak)
            })
            .min_by(f64::total_cmp)
    }

    fn schedule_jumps(&mut self, waveform: &SourceWaveform, times: &[f64]) {
        let SourceWaveform::Pulse { rise, fall, .. } = waveform else {
            return;
        };
        if *rise != 0.0 && *fall != 0.0 {
            return;
        }
        // Before deduplication a zero-duration edge contributes two
        // identical times. Reuse the pulse clock's exact rounded times
        // on every cycle. Ignore e.g. a zero-width pulse with no jump.
        for pair in times.windows(2) {
            let time = pair[0];
            if time == pair[1] && waveform.value_at(time.next_down()) != waveform.value_at(time) {
                self.jumps.add_breakpoint(time);
            }
        }
    }

    fn before_jump(&self, edge: f64, time: f64, previous: f64, initial_step: f64) -> f64 {
        // A right-endpoint stamp at the edge would integrate the new drive
        // over a possibly long preceding plateau, and a measurement between
        // the samples would see a ramp. Confine it to a millionth
        // of the requested step or either neighboring interval, whichever
        // is shortest. For a current step that limits extra charge to 1 ppm
        // of one such interval. When time resolution is limiting, allow
        // 16 ulps where possible to avoid an unnecessarily large C/dt.
        let next = self
            .breakpoints
            .next_breakpoint(edge)
            .unwrap_or(f64::INFINITY);
        let scale = initial_step.min(edge - previous).min(next - edge);
        let spacing = edge - edge.next_down();
        let span = (1e-6 * scale).max(16.0 * spacing).min(scale);
        let before = edge - span;
        if time < before {
            before
        } else {
            edge
        }
    }

    fn schedule_pwl(&mut self, points: &[(f64, f64)], initial: f64, stop: f64, reltol: f64) {
        let mut knots = points
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|group| group[0].0 >= 0.0)
            .peekable();
        // With repeated knots at zero, the source driving
        // the first interval is the *right* limit if zero is repeated.
        let initial = knots
            .next_if(|group| group[0].0 == 0.0)
            .map_or(initial, |group| group[group.len() - 1].1);
        if initial != 0.0 {
            let duration = knots.peek().map_or(stop, |next| next[0].0.min(stop));
            // An offset introduces an O(h) area error in the linear
            // reconstruction from a legacy zero-start sample.
            self.pwl_restarts.push((0.0, duration * reltol));
        }

        while let Some(group) = knots.next() {
            let (time, left) = group[0];
            if time >= stop {
                break;
            }
            if left != group[group.len() - 1].1 {
                let end = knots.peek().map_or(stop, |next| next[0].0.min(stop));
                self.pwl_restarts.push((time, (end - time) * reltol));
            }
        }
    }

    /// Points on a straight line through their neighbours are no corners.
    fn schedule_pwl_corners(&mut self, points: &[(f64, f64)], stop: f64) {
        let slope = |i: usize| (points[i + 1].1 - points[i].1) / (points[i + 1].0 - points[i].0);
        for (i, &(time, _)) in points.iter().enumerate() {
            let left = if i > 0 { slope(i - 1) } else { 0.0 };
            let right = if i + 1 < points.len() { slope(i) } else { 0.0 };
            // A jump has an infinite slope or none, and counts as a corner.
            let change = (right - left).abs();
            let is_straight = change.is_finite() && change <= 1e-9 * (right.abs() + left.abs());
            if !is_straight && time <= stop {
                self.corners.add_breakpoint(time);
            }
        }
    }

    fn schedule_pwl_ramps(
        &mut self,
        points: &[(f64, f64)],
        initial: f64,
        final_value: f64,
        stop: f64,
        reltol: f64,
    ) {
        // A small input can remain below the voltage error floor throughout
        // an entire ramp. For reactive loads, limit its change per step to
        // sqrt(reltol) of the source excursion. For i = a*t driving a
        // capacitor, the startup Euler step adds a*h²/2 excess charge, a
        // fraction (h/duration)² of a single ramp's total. Dense smooth
        // traces already resolve this at their actual knots.
        let mut low = initial.min(final_value);
        let mut high = initial.max(final_value);
        for &(time, value) in points {
            if time >= 0.0 && time < stop {
                low = low.min(value);
                high = high.max(value);
            }
        }
        if low == high {
            return;
        }
        let scale = if (high - low).is_finite() { 1.0 } else { 0.5 };
        let change = (high * scale - low * scale) * reltol.sqrt();
        for pair in points.windows(2) {
            let (t0, v0) = pair[0];
            let (t1, v1) = pair[1];
            if t0 >= stop || t1 <= 0.0 || t0 == t1 {
                continue;
            }
            let a = if t0 < 0.0 { initial } else { v0 };
            let b = if t1 > stop { final_value } else { v1 };
            let delta = (a * scale - b * scale).abs();
            if delta > change {
                let start = t0.max(0.0);
                let end = t1.min(stop);
                let limit = (end - start) * (change / delta);
                self.bounded.add(start, end, limit);
            }
        }
    }

    fn take_restart(&mut self, time: f64) -> Option<f64> {
        let mut limit = None;
        while self
            .pwl_restarts
            .last()
            .is_some_and(|&(start, _)| start <= time)
        {
            let (_, step) = self.pwl_restarts.pop().unwrap();
            limit = Some(step.min(limit.unwrap_or(f64::INFINITY)));
        }
        limit
    }
}

/// One retained transient sample borrowed for the duration of a callback.
///
/// Voltages are in volts at non-ground nodes in circuit order. Ground is
/// zero and omitted. A node with index `n > 0` is at `voltages[n - 1]`.
/// Named branch currents use lowercase ASCII keys and amperes flowing into
/// the first terminal. A synthetic zero start has no solved currents at t=0.
#[derive(Debug, Clone, Copy)]
pub struct TransientSample<'a> {
    pub time: f64,
    pub voltages: &'a [f64],
    pub branch_currents: &'a HashMap<String, f64>,
}

/// Work performed during one transient integration, including the part
/// before the saved window. The initial bias and time-zero sample do not
/// count as steps. Counts remain available after an error or cancellation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransientStepCounts {
    /// Full time intervals submitted to the solver, including retries.
    pub attempted: usize,
    /// Successfully committed intervals, including the one that stopped a visitor.
    pub accepted: usize,
    /// Full intervals rejected specifically by the passive startup estimate.
    pub startup_rejections: usize,
    /// Private half-step solves attempted during startup, separate from full intervals.
    pub estimate_solves: usize,
    /// Private solves that estimate the rates just after a source corner or a
    /// switching instant.
    pub corner_solves: usize,
    /// Optional estimates that could not be evaluated for an otherwise valid step.
    pub unavailable_estimates: usize,
    /// Adaptive UIC for a passive network with multiple storage elements
    /// accepted its first interval at or below the configured minimum step.
    /// The controller skipped the private error estimate for that interval.
    /// This flag describes the step selection and makes no accuracy claim.
    pub startup_at_minimum: bool,
}

impl TransientStepCounts {
    /// Uncommitted full intervals, including a terminal solve or history error.
    pub fn rejected(&self) -> usize {
        self.attempted.saturating_sub(self.accepted)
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
    /// limited to 100,000 accepted steps and 32 retries per integration step. A
    /// [session](crate::engine::SimulationSession::set_transient_max_steps) can
    /// set another limit.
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
        self.run_window_with_startup(circuit, start_time, max_step, TransientStartup::Zero)
    }

    /// Integrate from the requested initial state. The saved interval and
    /// step limit are independent of the choice of time-zero conditions.
    pub fn run_window_with_startup(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
        startup: TransientStartup,
    ) -> Result<TransientResult> {
        let max_steps = DEFAULT_MAX_STEPS;
        self.run_window_recording(
            circuit,
            start_time,
            max_step,
            startup,
            max_steps,
            |_| Ok(()),
        )
    }

    /// Visit the accepted state once per retained sample, in trace order.
    /// At t = 0 the operating point and UIC solves include named branch
    /// currents. UIC fixes inductor currents to IC (default zero). The
    /// synthetic zero-start sample has no solved branch currents.
    pub(crate) fn run_window_recording(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
        startup: TransientStartup,
        max_steps: usize,
        mut record: impl FnMut(&ElementState) -> Result<()>,
    ) -> Result<TransientResult> {
        let mut time_points = Vec::new();
        let mut voltages = Vec::new();
        let _ = self.integrate(
            circuit,
            start_time,
            max_step,
            startup,
            max_steps,
            &mut TransientStepCounts::default(),
            |solution, state| {
                record(state)?;
                time_points.push(state.time);
                voltages.push(solution.clone());
                Ok(ControlFlow::Continue(()))
            },
        )?;
        Ok(TransientResult {
            time_points,
            voltages,
        })
    }

    /// Visit accepted samples from the saved window in increasing time order.
    ///
    /// Startup and integration prior to `start_time` still run. No callback
    /// sees a rejected trial. Return `Ok(ControlFlow::Break(()))` or an error
    /// to stop immediately. The caller retains any previously copied values.
    pub fn visit_window(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
        startup: TransientStartup,
        visit: impl FnMut(TransientSample<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        self.visit_window_with_counts(
            circuit,
            start_time,
            max_step,
            startup,
            &mut TransientStepCounts::default(),
            visit,
        )
    }

    /// Like [`Self::visit_window`], recording the work done on this call.
    /// Resets `counts` before validation. The last committed interval counts
    /// even if the callback for that sample returns an error.
    pub fn visit_window_with_counts(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
        startup: TransientStartup,
        counts: &mut TransientStepCounts,
        visit: impl FnMut(TransientSample<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        let max_steps = DEFAULT_MAX_STEPS;
        self.visit_window_limited(
            circuit, start_time, max_step, startup, max_steps, counts, visit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn visit_window_limited(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
        startup: TransientStartup,
        max_steps: usize,
        counts: &mut TransientStepCounts,
        mut visit: impl FnMut(TransientSample<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        self.integrate(
            circuit,
            start_time,
            max_step,
            startup,
            max_steps,
            counts,
            |solution, state| {
                visit(TransientSample {
                    time: state.time,
                    voltages: solution.as_slice(),
                    branch_currents: &state.branch_currents,
                })
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn integrate(
        &self,
        circuit: &Circuit,
        start_time: f64,
        max_step: Option<f64>,
        startup: TransientStartup,
        max_steps: usize,
        counts: &mut TransientStepCounts,
        mut visit: impl FnMut(&DVector<f64>, &ElementState) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        *counts = TransientStepCounts::default();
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
        let step_ceiling = max_step
            .unwrap_or(controller.max_timestep)
            .min(controller.max_timestep);
        let clamp_step = |dt| controller.clamp_timestep(dt).min(step_ceiling);
        let nonlinear = circuit
            .elements()
            .iter()
            .any(|e| uses_nonlinear_bias(e.as_ref()));
        let mut t = 0.0;
        let mut roundoff = 0.0;
        let mut dt = clamp_step(self.time_step);
        let mut retries = 0;

        let (mut solution_old, mut state) = startup.initialize(circuit, nonlinear)?;
        state.integration.method = self.method;
        Self::update_device_state(
            circuit,
            &solution_old,
            dt,
            &mut state,
            startup == TransientStartup::UseInitialConditions,
        )?;

        if startup != TransientStartup::UseInitialConditions {
            state.integration.forget_initial_charge();
        }

        let reltol = controller.reltol;
        let mut passive = None;
        // Preserve explicit TMAX startup intervals and fixed-grid runs.
        let adaptive_start = max_step.is_none()
            && step_ceiling > controller.min_timestep
            && controller.grow_factor > 1.0
            && reltol < 1.0;
        let mut events = self.source_events(circuit, adaptive_start, max_steps)?;
        if startup == TransientStartup::UseInitialConditions && adaptive_start {
            if let Some(tau) = startup::passive_decay(circuit, &state, reltol) {
                // For exp(−t/τ), global error scales like (h/τ)^order.
                // Always begin with Euler, then use the selected order
                // until the remaining excursion is below reltol².
                dt = dt.min(clamp_step(reltol * tau));
                let fraction = if self.method == IntegrationMethod::BackwardEuler {
                    reltol
                } else {
                    reltol.sqrt()
                };
                events
                    .bounded
                    .add(0.0, -2.0 * reltol.ln() * tau, fraction * tau);
            } else {
                passive = startup::coupled::PassiveSteps::new(circuit, &solution_old, &state);
            }
        }
        events.bounded.finalize();
        let mut previous_event = 0.0;
        let mut restart: Option<SwitchRestart> = None;
        let mut unsplit: Option<WholeStep> = None;
        // An edge that failed after its sample, and the time of that sample.
        let mut whole: Option<(f64, f64)> = None;
        // A switch with a hold band restarts after each event instead.
        let keeps_grid = !events.reactive && !events.latching;

        if start_time == 0.0 && visit(&solution_old, &state)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }

        // A single sparse workspace serves full steps, retries and private
        // startup estimates. Each solve stamps and verifies its own system.
        // A numeric LU survives only for bit-identical coefficient tables.
        let mut workspace = TransientWorkspace::default();
        let latches = Latches::of(circuit);
        // Estimate the rates again on this many steps after a source corner.
        // A very fast mode settles during the first one, which leaves its
        // impulse in the rates of that step. Each one more divides the rest
        // by the ratio of the step to the time constant.
        const CORNER_STEPS: usize = 3;
        const CORNER_FRACTION: f64 = 0.1;
        const EDGE_FRACTION: f64 = 0.01;
        // The steps grow by this factor and need no estimate after the third. The
        // trapezoidal formula keeps the charge. One step is close to every time
        // constant between the first step and the usual one, so that no mode is
        // left to alternate.
        const CORNER_GROWTH: f64 = 2.0;
        // Runs without the short steps of `restart` estimate the rates of this many
        // steps after a switching instant too.
        const SETTLING_STEPS: usize = 3;
        // Steps on the way back to the usual length do not count while each is this
        // much longer than the last. They can meet a mode that has not decayed yet.
        const SETTLING_GROWTH: f64 = 1.5;
        // Runs with many corners take only one short step after each, and those
        // with very many none. They could exceed the default step limit
        // otherwise. Another limit must not change the results.
        let corners = events.corners.len();
        let (corner_steps, corner_growth) = if corners <= DEFAULT_MAX_STEPS / 100 {
            (CORNER_STEPS, CORNER_GROWTH)
        } else if corners <= DEFAULT_MAX_STEPS / 4 {
            (1, f64::INFINITY)
        } else {
            (0, f64::INFINITY)
        };
        let mut corner = 0;
        // Steps that are left to estimate after a switching instant, and the last.
        let (mut settling, mut settled_step) = (0, 0.0);
        let usual_step = controller.min_timestep.min(step_ceiling);
        let mut newton_tolerance = STEP_TOLERANCE;
        // Length of the segment before a corner that the next step leaves.
        let mut left_segment = None;
        // Length to which the steps after a corner grow back.
        let mut regrowth = None;
        // The same length from there on, or a shorter one that the controller
        // asks for. A clip at a source event must not reduce it.
        let mut resumed = None;
        // The run needs a sample at the start and the end of the saved window.
        // A step too short to solve delays it, but not its reported time.
        let mut window = [start_time, self.stop_time];
        // The failed steps that a longer one replaced, and the time of the first.
        // Count again from zero after a source event, or after the shortest normal
        // step. A run has a limited number of both, so the limit of the count ends it.
        let mut delays = 0;
        let mut first_delay = 0.0;
        while t < self.stop_time {
            let is_saving = t >= start_time;
            if counts.accepted >= max_steps {
                return Err(SpicError::Analysis(format!(
                    "transient reached the {max_steps} step limit at t={t:e} s before stop time {:e} s. {LIMIT_ADVICE}",
                    self.stop_time
                )));
            }
            // Clip once to the next event. Applying the controller twice here
            // would grow retries and could send them straight back to a failed edge.
            dt = dt.min(events.sines.at(t));
            let mut step_limit = events.bounded.at(t);
            if let Some(limit) = events.take_restart(t) {
                // The accepted derivative at a jump belongs to its left
                // limit. Restart with Euler on the right without resetting
                // capacitor voltages or inductor currents.
                state.integration.previous_step = None;
                step_limit = step_limit.min(limit);
            }
            step_limit = step_limit.min(state.integration.initial_discharge_step());
            dt = dt.min(clamp_step(step_limit.max(t.next_up() - t)));
            let event = events.breakpoints.next_breakpoint(t);
            // The sample at a corner has the currents of its left side. Follow
            // it closely, so that an integral over the samples loses little of
            // the step. Keep fixed grids. No step resolves the impulse of an
            // ideal jump, and the steps after it are short already.
            if let Some(segment) = left_segment.take() {
                let edge = event.map_or(segment, |event| (event - t).min(segment));
                let end = event.map_or(t + dt, |event| event.min(t + dt));
                let short = ((end - t) * CORNER_FRACTION)
                    .min(edge * EDGE_FRACTION)
                    .max(t.next_up() - t);
                if controller.grow_factor > 1.0
                    && step_ceiling > controller.min_timestep
                    && state.integration.previous_step.is_some()
                    && 2.0 * short < end - t
                {
                    // The steps can grow past a cap on the ramp that ended here,
                    // but not past the short steps after a switch.
                    regrowth = Some(if restart.is_some() {
                        dt
                    } else {
                        clamp_step(dt)
                    });
                    dt = short;
                }
            }
            let jump = events.jumps.next_breakpoint(t);
            let mut boundary = event.unwrap_or(window[1]);
            let mut before_edge = None;
            // A sample before an edge that was delayed again would leave the same
            // short step to the edge, and that step failed.
            let may_split = delays < 2 && whole.is_none_or(|(edge, _)| edge != boundary);
            if jump == Some(boundary) && may_split {
                boundary =
                    events.before_jump(boundary, t, previous_event, clamp_step(self.time_step));
                before_edge = Some(boundary);
            }
            if let Some(edge) = &events.switch_bracket {
                boundary = boundary.min(edge.end);
            }
            if t < window[0] {
                boundary = boundary.min(window[0]);
            }
            // Compensated addition cannot recover the precision lost when
            // a clipped interval (boundary - t) becomes the next dt. Its
            // rounding error may recur once per step. Limit alignment to
            // that accumulated error and at most sqrt(epsilon) of one dt.
            // Only the next boundary is eligible, so even adjacent source
            // events retain independent samples. Never lengthen a retry.
            let increment = dt - roundoff;
            let target = t + increment;
            if let Some(peak) = events.sine_extremum(t, target.min(boundary), controller) {
                boundary = peak;
            }
            let precision = boundary * f64::EPSILON;
            let tolerance =
                (precision * (counts.accepted + 1) as f64).min(dt * f64::EPSILON.sqrt());
            let aligned = retries == 0
                && target > t
                && (target - boundary).abs() <= tolerance
                && boundary - t <= step_ceiling + precision;
            let reaches_boundary = target >= boundary || aligned;
            let t_next = if reaches_boundary { boundary } else { target };
            let step_dt = t_next - t;
            // The sample before an edge must not shorten the steps after it,
            // because nothing decays there without storage.
            if let Some(edge) = jump.filter(|&edge| edge != t_next) {
                unsplit = (keeps_grid && before_edge == Some(t_next)).then(|| {
                    let on_grid = (target - edge).abs() <= tolerance;
                    WholeStep {
                        time: t,
                        state: state.clone(),
                        solution: solution_old.clone(),
                        length: edge - t,
                        interval: if on_grid { dt } else { edge - t },
                    }
                });
            }
            if step_dt <= 0.0 {
                return Err(SpicError::Analysis(format!(
                    "transient step {dt:e} s cannot advance time at t={t:e} s"
                )));
            }

            state.integration.damp_initial_discharge(step_dt);
            if corner.max(settling) > 0
                && state.integration.previous_step.is_some()
                && self.method != IntegrationMethod::BackwardEuler
            {
                let probe = |start: &ElementState, fraction: f64, rates: Option<&_>| {
                    counts.corner_solves += 1;
                    let step = step_dt * fraction;
                    Self::private_step(circuit, step, start, rates, nonlinear, &mut workspace)
                };
                match Self::estimated_rates(&state, settling > 0, probe) {
                    Ok((near, far)) => state.integration.take_rates(&near, &far),
                    Err(error) => {
                        log::debug!("Leaving a corner or a switch with an Euler step: {error}");
                        state.integration.previous_step = None;
                    }
                }
            }

            // Only the source evaluation time changes during a trial.
            // Failed solves leave the accepted device histories untouched.
            let initial = passive
                .as_ref()
                .filter(|_| t == 0.0 && step_dt > controller.min_timestep)
                .map(|steps| (steps, state.clone()));
            state.time = t_next;
            counts.attempted += 1;
            let mut switched = false;
            let trial = if nonlinear {
                match Self::solve_nonlinear_step(circuit, step_dt, &state, newton_tolerance) {
                    Ok((solution, bias)) => {
                        let latched = latches.crossed(&bias);
                        switched = latched
                            || events
                                .switches
                                .iter()
                                .any(|s| s.resistance(&state) != s.resistance(&bias));
                        // A converged right endpoint does not locate the
                        // topology change. Bisect before accepting any of
                        // its voltages, branch currents or device history.
                        if switched
                            && events.refine_switch(
                                t_next,
                                step_dt,
                                clamp_step(self.time_step),
                                jump == Some(t_next),
                            )
                        {
                            if retries >= MAX_RETRIES {
                                return Err(SpicError::Analysis(format!(
                                    "transient switch transition at t={t_next:e} s not resolved after {retries} retries"
                                )));
                            }
                            state.time = t;
                            roundoff = 0.;
                            dt = step_dt * 0.5;
                            retries += 1;
                            continue;
                        }
                        let settled = if latched {
                            Self::settle_step(
                                circuit,
                                step_dt,
                                &state,
                                (solution, bias),
                                newton_tolerance,
                            )
                        } else {
                            Ok((solution, bias))
                        };
                        settled.map(|(solution, bias)| {
                            state = bias;
                            solution
                        })
                    }
                    Err(error) => Err(error),
                }
            } else {
                Self::solve_linear_step(circuit, step_dt, &mut state, &mut workspace)
            };
            match trial {
                Ok(sol) => {
                    if let Some((steps, initial)) = initial {
                        if steps.needs_retry(
                            circuit,
                            &initial,
                            (&sol, &state),
                            reltol,
                            counts,
                            &mut workspace,
                        ) {
                            counts.startup_rejections += 1;
                            let reduced = clamp_step(step_dt * controller.shrink_factor);
                            if retries >= MAX_RETRIES || reduced >= step_dt {
                                return Err(SpicError::Analysis(format!(
                                    "passive startup error exceeds tolerance at step {step_dt:e} s after {retries} retries"
                                )));
                            }
                            state = initial;
                            dt = reduced;
                            retries += 1;
                            continue;
                        }
                    }
                    // Only a genuine clip should change the controller's dt.
                    let (error, interval) =
                        if let Some(step) = unsplit.take_if(|_| jump == Some(t_next)) {
                            let error = controller.compute_error(&sol, &step.solution, step.length);
                            (error, step.interval)
                        } else {
                            let is_clipped = reaches_boundary && !aligned;
                            let interval = if is_clipped { step_dt } else { dt };
                            (
                                controller.compute_error(&sol, &solution_old, step_dt),
                                interval,
                            )
                        };
                    roundoff = if reaches_boundary {
                        0.0
                    } else {
                        step_dt - increment
                    };
                    let suggested = match &mut passive {
                        Some(steps) => {
                            steps.next_step(&sol, &state, step_dt, interval, error, controller)
                        }
                        None => controller.suggest_timestep(interval, error),
                    };
                    Self::update_device_state(circuit, &sol, step_dt, &mut state, false)?;
                    // Check the first Euler interval, when the accepted
                    // derivatives belong entirely to the new topology.
                    // An idle, unrelated LC network needs no further clips.
                    if restart.as_ref().is_some_and(|r| r.start == t)
                        && state.integration.passive_storage_unchanged()
                    {
                        restart = None;
                    }
                    dt = if let Some(ramp) = &mut restart {
                        let step = ramp.next_step(t_next, suggested, controller.min_timestep);
                        if step == controller.min_timestep {
                            restart = None;
                        }
                        step
                    } else {
                        clamp_step(suggested)
                    };
                    // Grow back to the step before the corner. From the smallest
                    // step on, a request for shorter steps comes first.
                    let may_grow = step_dt < controller.min_timestep
                        || suggested >= step_dt * (1.0 - f64::EPSILON.sqrt());
                    if !may_grow {
                        resumed = resumed.map(|whole: f64| whole.min(suggested));
                    }
                    if event == Some(t_next) {
                        dt = dt.max(resumed.unwrap_or(0.0));
                    }
                    if let Some(whole) = regrowth.take().filter(|_| may_grow) {
                        dt = whole.min(corner_growth * step_dt);
                        if dt < whole {
                            regrowth = Some(whole);
                        } else {
                            resumed = Some(whole);
                        }
                    }
                    // Step growth on a flat plateau says nothing about the
                    // slope on the other side of a source corner. Resume at
                    // most at the initial step without growing a shorter retry.
                    corner =
                        if corner_steps > 0 && events.corners.next_breakpoint(t) == Some(t_next) {
                            left_segment = Some(t_next - previous_event);
                            regrowth = None;
                            corner_steps
                        } else {
                            corner.saturating_sub(1)
                        };
                    if event == Some(t_next) {
                        previous_event = t_next;
                        dt = dt.min(clamp_step(self.time_step));
                    }
                    if settling > 0 {
                        let grows = step_dt < usual_step * (1.0 - f64::EPSILON.sqrt())
                            && step_dt >= SETTLING_GROWTH * settled_step;
                        settling -= usize::from(!grows);
                        settled_step = step_dt;
                        if state.integration.passive_storage_unchanged() {
                            settling = 0;
                        }
                    }
                    newton_tolerance = STEP_TOLERANCE;
                    if event == Some(t_next) || t_next - first_delay >= clamp_step(0.0) {
                        delays = 0;
                    }
                    retries = 0;
                    t = t_next;
                    let edge = events.switch_bracket.take_if(|edge| edge.end == t);
                    if switched {
                        regrowth = None;
                        resumed = None;
                    }
                    if switched && !events.reactive {
                        // Nothing decays after the edge without storage.
                        // Resume at the step that first crossed it.
                        dt = dt.max(edge.map_or(0., |edge| edge.first_step));
                    } else if switched {
                        // Keep the first Euler interval after the edge
                        // short too, even on an otherwise fixed grid.
                        roundoff = 0.;
                        dt = dt.min(step_dt).max(t.next_up() - t).min(step_ceiling);
                        // Preserve fixed grids and explicit TMAX. Only an
                        // adaptive run may extend this sub-minimum restart.
                        restart = (adaptive_start && dt < controller.min_timestep)
                            .then(|| SwitchRestart::new(t, dt, controller));
                        // Gear damps the fast modes on its own.
                        if !adaptive_start && self.method == IntegrationMethod::Trapezoidal {
                            (settling, settled_step) = (SETTLING_STEPS, 0.0);
                        }
                    }
                    if jump == Some(t) || switched {
                        // Do not reuse an impulse as a trapezoidal derivative
                        // or a Gear history sample on the new plateau.
                        state.integration.previous_step = None;
                    }
                    solution_old = sol;
                }
                Err(e @ SpicError::Analysis(_)) => return Err(e),
                Err(e) => {
                    if let Some(step) = unsplit.take_if(|_| jump == Some(t_next)) {
                        // The short step after the sample leaves no room for
                        // a retry, so try the whole step and its parts.
                        whole = Some((t_next, t));
                        (t, state, solution_old) = (step.time, step.state, step.solution);
                        dt = step.length;
                        roundoff = 0.;
                        continue;
                    }
                    state.time = t;
                    // Shrink the actual attempted interval, including steps
                    // clipped to a source breakpoint or the requested stop time.
                    let mut reduced = clamp_step(step_dt * controller.shrink_factor);
                    let mut stuck = t + reduced >= t_next;
                    // A rounded minimum step can be some ulps too long.
                    let minimal = stuck || reduced >= step_dt * (1.0 - f64::EPSILON.sqrt());
                    if minimal && state.integration.restart_initial_discharge() {
                        // The step cannot shrink, so change the method.
                        reduced = step_dt;
                        stuck = false;
                    }
                    let later = t + (8.0 * step_dt).min(clamp_step(0.0)).min(LONGEST_DELAY);
                    let unsettled = matches!(&e, SpicError::Solver(text) if text == UNSETTLED);
                    if stuck && !unsettled && later > t_next && delays < MAX_RETRIES {
                        // In a very short step, the charges give currents whose
                        // rounding can keep the voltages from settling. A longer
                        // step has smaller ones. Before a switch changes, that
                        // locates the change less exactly.
                        reduced = later - t;
                        if let Some(edge) = &mut events.switch_bracket {
                            edge.end = edge.end.max(later);
                            edge.resolution = edge.resolution.max(reduced);
                        }
                        // Edges of two sources that meet can differ by the
                        // rounding of their times. Take them together.
                        for table in [
                            &mut events.breakpoints,
                            &mut events.corners,
                            &mut events.jumps,
                        ] {
                            table.delay(t, later);
                        }
                        // The same holds for the ends of the saved window.
                        window = window.map(|end| if end > t { end.max(later) } else { end });
                        roundoff = 0.0;
                        stuck = false;
                        if delays == 0 {
                            first_delay = t;
                        } else if let Some(ramp) = &mut restart {
                            // Steps as short as the failed ones would fail again.
                            ramp.first_step = ramp.first_step.max(reduced);
                        }
                        delays += 1;
                    }
                    let fails = retries >= MAX_RETRIES || stuck || t + reduced <= t;
                    if fails && newton_tolerance == STEP_TOLERANCE {
                        // The voltage of a coil is a difference of terms such as
                        // L*I/h, and their rounding can move it by some nanovolts.
                        newton_tolerance = LAST_TOLERANCE;
                        dt = if stuck { step_dt } else { reduced };
                        continue;
                    }
                    if fails {
                        return Err(SpicError::Solver(format!(
                            "transient solve failed at t={t_next:e} s (step {step_dt:e} s, {retries} retries): {e}"
                        )));
                    }
                    dt = reduced;
                    retries += 1;
                    continue;
                }
            }

            if counts.accepted == 0 {
                counts.startup_at_minimum = passive.is_some() && step_dt <= controller.min_timestep;
            }
            counts.accepted += 1;
            let is_new = whole.is_none_or(|(_, visited)| t > visited);
            if t >= start_time && is_new {
                state.time = if is_saving {
                    t.min(self.stop_time)
                } else {
                    start_time
                };
                if visit(&solution_old, &state)?.is_break() {
                    return Ok(ControlFlow::Break(()));
                }
                state.time = t;
            }
            // A resolved switch can keep the controller at the clock
            // spacing for several intervals after the Euler restart.
            // Guard accepted proposals only, never failed trials or retries.
            let guarded = !events.switches.is_empty() || !latches.is_empty();
            let adjacent = guarded && step_dt <= t.next_up() - t;
            if (reaches_boundary || adjacent) && t < self.stop_time {
                roundoff = 0.;
                dt = events.step_after_boundary(t, step_dt, dt, step_ceiling)?;
            }
        }

        Ok(ControlFlow::Continue(()))
    }

    fn solve_nonlinear_step(
        circuit: &Circuit,
        step: f64,
        state: &ElementState,
        tolerance: f64,
    ) -> Result<(DVector<f64>, ElementState)> {
        // Keep the candidate junction voltages and switch controls separate
        // from the accepted capacitor voltages and inductor currents.
        // Hysteretic switches hold their accepted state so that a crossing
        // can be located even if its far side has no consistent state.
        #[cfg(test)]
        if refusals::is_refused(state.time - step, step) {
            return Err(SpicError::ConvergenceFailed { iterations: 0 });
        }
        let solver = Self::step_solver(tolerance);
        solver.solve_held(Accept::Solved, circuit, state.clone(), |bias, _| {
            MNAMatrix::stamp_transient(circuit, step, state, bias)
        })
    }

    fn settle_step(
        circuit: &Circuit,
        step: f64,
        state: &ElementState,
        held: (DVector<f64>, ElementState),
        tolerance: f64,
    ) -> Result<(DVector<f64>, ElementState)> {
        Self::step_solver(tolerance).settle_latches(circuit, held, |bias, _| {
            MNAMatrix::stamp_transient(circuit, step, state, bias)
        })
    }

    fn step_solver(tolerance: f64) -> DCAnalysis {
        let mut dc = DCAnalysis::new();
        dc.newton.vntol = tolerance;
        dc
    }

    /// Capacitor currents and inductor voltages jump where a source changes
    /// its slope, and the accepted sample holds those of the left side. Find
    /// them on the right side with private steps, in the middle and at the end
    /// of the next step. A mode that is fast compared with it has to decay in
    /// them already, so they must not be much shorter.
    ///
    /// `settle` is for a switch that opened a coil or closed on a capacitor. All
    /// the energy can be in a fast mode there, and a voltage of the wrong sign
    /// can turn on a diode. With x = 1 / (1 + h / 2T), the next step h multiplies
    /// a mode of time constant T by 2x^3 - x^4. This is never negative and falls
    /// with the third power of h. Without `settle`, the factor goes down to -0.036.
    fn estimated_rates(
        accepted: &ElementState,
        settle: bool,
        mut step: impl FnMut(&ElementState, f64, Option<&IntegrationHistory>) -> Result<ElementState>,
    ) -> Result<(IntegrationHistory, IntegrationHistory)> {
        let near = step(accepted, 0.5, None)?;
        let far = if settle {
            let second = step(&near, 0.5, None)?;
            step(accepted, 1.0, Some(&second.integration))?
        } else {
            step(accepted, 1.0, None)?
        };
        Ok((near.integration, far.integration))
    }

    /// An Euler step, or a trapezoidal step with the given rates at its start.
    fn private_step(
        circuit: &Circuit,
        step: f64,
        start: &ElementState,
        rates: Option<&IntegrationHistory>,
        nonlinear: bool,
        workspace: &mut TransientWorkspace,
    ) -> Result<ElementState> {
        let mut probe = start.clone();
        probe.time = start.time + step;
        let step = probe.time - start.time;
        match rates {
            Some(rates) => probe.integration.take_rates(rates, rates),
            None => probe.integration.previous_step = None,
        }
        let solution = if nonlinear {
            let (solution, bias) =
                Self::solve_nonlinear_step(circuit, step, &probe, STEP_TOLERANCE)?;
            probe = bias;
            solution
        } else {
            Self::solve_linear_step(circuit, step, &mut probe, workspace)?
        };
        Self::update_device_state(circuit, &solution, step, &mut probe, false)?;
        Ok(probe)
    }

    fn solve_linear_step(
        circuit: &Circuit,
        step: f64,
        state: &mut ElementState,
        workspace: &mut TransientWorkspace,
    ) -> Result<DVector<f64>> {
        let matrix = MNAMatrix::stamp_transient(circuit, step, state, state)?;
        let (nodes, currents) = workspace.solve(matrix)?;
        state.branch_currents = currents;
        Ok(nodes)
    }

    #[allow(clippy::too_many_arguments)]
    fn schedule_sine(
        &self,
        events: &mut SourceEvents<'_>,
        waveform: &SourceWaveform,
        name: &str,
        reactive: bool,
        adaptive_start: bool,
        latching: bool,
        max_steps: usize,
    ) -> Result<()> {
        let SourceWaveform::Sin {
            offset,
            amplitude,
            frequency,
            delay,
            damping,
            phase_deg,
        } = *waveform
        else {
            return Ok(());
        };
        let start = delay.max(0.0);
        if amplitude == 0.0
            || start >= self.stop_time
            || (frequency == 0.0 && (damping == 0.0 || phase_deg % 180.0 == 0.0))
        {
            return Ok(());
        }
        if damping > 0.0 {
            // A burst that began before zero can already have decayed
            // below the resolution of its DC offset.
            let peak = amplitude * (damping * delay.min(0.0)).exp();
            if offset + peak == offset && offset - peak == offset {
                return Ok(());
            }
        }

        // Bound linear interpolation error by h²(ω² + α²)/8 relative
        // to the local envelope. Retain at least 16 steps per cycle.
        let reltol = self.timestep_controller.reltol;
        let rate = frequency.hypot(damping / TAU);
        let mut step = ((8.0 * reltol).sqrt() / TAU / rate).min((1.0 / 16.0) / frequency.abs());
        let mut end = self.stop_time;
        // A crest missed by a fraction of a millivolt can leave a switch
        // with hysteresis in the wrong state for the rest of the run.
        let mut extrema = latching && frequency != 0.0;
        // The initial Euler step integrates the drive at its right endpoint.
        // For an undamped sine of amplitude A the area error is at most
        // |A·ω|·h²/2.
        // Limit ωh to reltol, and resolve a rising lobe cut short by STOP.
        // Damped sources retain their existing envelope bound on all grids.
        if reactive && start == 0.0 && (damping != 0.0 || adaptive_start) {
            let first = (reltol / TAU / rate).min(reltol * self.stop_time);
            let first = first.max(0.0_f64.next_up());
            // On very short runs, avoid making ΔV/h or ΔI/h inaccurate
            // through cancellation against a bias, or underflowing the
            // incremental drive area. Keep the ordinary cycle bound.
            let initial = waveform.value_at(0.0);
            let change = (waveform.value_at(first) - initial).abs();
            let resolved = change * reltol > f64::EPSILON * initial.abs()
                && change * first >= f64::MIN_POSITIVE;
            if damping != 0.0 || resolved {
                events.sines.add(0.0, first, first);
                extrema |= damping == 0.0 && delay == 0.0;
            }
        }
        if damping != 0.0 {
            // Resolve the decay itself even if a trial spans its entire duration.
            step = step.min(reltol.sqrt() / damping.abs());
            if reactive {
                // A run ending partway through the first decay can see only
                // a small rising lobe. Resolve the visible part of that
                // ramp even if it lies below the voltage tolerance.
                let visible_step = reltol.sqrt() * (self.stop_time - start);
                step = step.min(visible_step.max(start.next_up() - start));
            }
            if damping > 0.0 {
                // Even if the next step spans the rest of the run, the
                // residual envelope times that interval is at most ε times
                // one time constant of drive. exp(-746) rounds to zero.
                let span = ((self.stop_time - start) * damping).max(1.0);
                let visible = (span.ln() - f64::EPSILON.ln()).min(746.0);
                end = end.min(start + visible / damping);
            }
        }
        if !(step > 0.0 && end > start && (end - start) / step <= max_steps as f64) {
            return Err(SpicError::Analysis(format!(
                "transient sine {name} cannot be resolved within the {max_steps} step limit. {LIMIT_ADVICE}"
            )));
        }
        events.sines.add(start, end, step);
        if extrema {
            // A drive with a negative delay is already under way at zero.
            let turns = SineExtrema::new([delay, end], frequency, phase_deg, damping);
            events.sine_extrema.push(turns);
        }
        Ok(())
    }

    fn source_events<'a>(
        &self,
        circuit: &'a Circuit,
        adaptive_start: bool,
        max_steps: usize,
    ) -> Result<SourceEvents<'a>> {
        let latching = !Latches::of(circuit).is_empty();
        let mut events = SourceEvents {
            latching,
            ..SourceEvents::default()
        };
        let reactive = circuit.elements().iter().enumerate().any(|(id, element)| {
            let device = element.as_any();
            device.is::<Capacitor>()
                || device.is::<Inductor>()
                || device
                    .downcast_ref::<Diode>()
                    .is_some_and(Diode::has_storage)
                || junction_capacitors(element.as_ref(), id).next().is_some()
        });
        events.reactive = reactive;
        for element in circuit.elements() {
            if reactive {
                let device = element.as_ref() as &dyn std::any::Any;
                if let Some(s) = device.downcast_ref::<VoltageControlledSwitch>() {
                    events.switches.push(Switch::Voltage(s));
                } else if let Some(s) = device.downcast_ref::<CurrentControlledSwitch>() {
                    events.switches.push(Switch::Current(s));
                }
            }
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
                self.schedule_sine(
                    &mut events,
                    waveform,
                    element.get_name(),
                    reactive,
                    adaptive_start,
                    latching,
                    max_steps,
                )?;
                // Each pulse cycle needs at least one step. Refuse excessive
                // requests before expanding the periodic source into a vector.
                if waveform.pulse_cycles_until(self.stop_time) > max_steps.saturating_add(1) {
                    return Err(SpicError::Analysis(format!(
                        "transient pulse {} exceeds the {max_steps} step limit. {LIMIT_ADVICE}",
                        element.get_name()
                    )));
                }
                if let SourceWaveform::Pwl { points } = waveform {
                    if points.is_empty()
                        || points.iter().any(|(t, v)| !t.is_finite() || !v.is_finite())
                        || points.windows(2).any(|w| w[0].0 > w[1].0)
                    {
                        return Err(SpicError::Analysis(format!(
                            "PWL source {} requires finite points in nondecreasing time order",
                            element.get_name()
                        )));
                    }
                    let initial = waveform.value_at(0.0);
                    let reltol = self.timestep_controller.reltol;
                    events.schedule_pwl(points, initial, self.stop_time, reltol);
                    if reactive {
                        events.schedule_pwl_ramps(
                            points,
                            initial,
                            waveform.value_at(self.stop_time),
                            self.stop_time,
                            reltol,
                        );
                    }
                }
                // The first trial can cross an entire finite ramp before
                // feedback from the step controller becomes available.
                // Apply the PWL charge-error bound to each visible edge.
                let times = if reactive {
                    let fraction = self.timestep_controller.reltol.sqrt();
                    waveform.breakpoints_with_pulse_ramps(self.stop_time, |start, end| {
                        events.bounded.add(start, end, (end - start) * fraction);
                    })
                } else {
                    waveform.breakpoints_until(self.stop_time)
                };
                events.schedule_jumps(waveform, &times);
                if reactive {
                    match waveform {
                        SourceWaveform::Pwl { points } => {
                            events.schedule_pwl_corners(points, self.stop_time)
                        }
                        _ => events.corners.add_breakpoints(&times),
                    }
                }
                let bp = &mut events.breakpoints;
                bp.add_breakpoints(&times);
                if bp.len() > max_steps {
                    bp.finalize();
                    events.jumps.finalize();
                    if bp.len() > max_steps {
                        return Err(SpicError::Analysis(format!(
                            "transient breakpoints exceed the {max_steps} step limit. {LIMIT_ADVICE}"
                        )));
                    }
                }
            }
        }
        events.breakpoints.finalize();
        events.corners.finalize();
        events.jumps.finalize();
        events.pwl_restarts.sort_by(|a, b| b.0.total_cmp(&a.0));
        events.sines.finalize();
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
        uic: bool,
    ) -> Result<()> {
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
                state.integration.accept_capacitor(
                    CapacitorKey::Discrete(element_id),
                    capacitor.value,
                    dt,
                    voltage,
                );
                state.set_scalar_slot(
                    ElementStateKey::new(element_id, ElementStateSlot::CapacitorVoltage),
                    voltage,
                );
            } else if let Some(diode) = element.as_any().downcast_ref::<Diode>() {
                if diode.has_storage() {
                    let vd = Self::node_voltage(solution, diode.node_p)
                        - Self::node_voltage(solution, diode.node_n);
                    let junction_ic = (uic && diode.rs > 0.0)
                        .then(|| circuit.initial_difference(diode.node_p, diode.node_n));
                    diode.accept_storage(state, element_id, dt, vd, junction_ic)?;
                }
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
            } else {
                for branch in junction_capacitors(element.as_ref(), element_id) {
                    branch.accept(state, dt);
                }
            }
        }
        if state.time > 0.0 {
            state.integration.accept_step(dt);
        }
        Ok(())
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

#[cfg(test)]
mod refusals;
#[cfg(test)]
mod sparse;
#[cfg(test)]
mod switches;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_netlist;

    #[test]
    fn boundary_step_respects_the_exact_step_ceiling() {
        let mut events = SourceEvents::default();
        let time = 1.0_f64;
        let spacing = time.next_up() - time;
        let suggested = spacing / 4.;
        assert!(events
            .step_after_boundary(time, spacing, suggested, spacing.next_down())
            .is_err());
        assert_eq!(
            events
                .step_after_boundary(time, spacing, suggested, spacing)
                .unwrap(),
            spacing
        );
        // An ordinary long step is unaffected, including a custom
        // shrink factor that would otherwise fail to advance time.
        assert_eq!(
            events.step_after_boundary(time, 1., suggested, 1.).unwrap(),
            suggested
        );
    }

    #[test]
    fn recorded_inductor_currents_include_the_initial_operating_point_or_ic() {
        let analysis = TransientAnalysis::new(1e-4, 2e-5);
        let load = 0.1 + 1e-12; // 10 Ω in parallel with the node shunt
        for (startup, ic, initial) in [
            (TransientStartup::OperatingPoint, "IC=-30m", load),
            (TransientStartup::UseInitialConditions, "IC=-30m", -0.03),
            (TransientStartup::UseInitialConditions, "", 0.),
        ] {
            let circuit = parse_netlist(&format!(
                "Vdrive in 0 1\nLstore in out 1m {ic}\nRload out 0 10\n"
            ))
            .unwrap();
            let out = circuit.get_node_index("out").unwrap();
            let mut currents = Vec::new();
            let trace = analysis
                .run_window_recording(&circuit, 0., None, startup, DEFAULT_MAX_STEPS, |state| {
                    let current = state.branch_currents["lstore"];
                    assert!((current + state.branch_currents["vdrive"] + 1e-12).abs() < 1e-12);
                    currents.push((state.time, current));
                    Ok(())
                })
                .unwrap();
            assert_eq!(currents[0].0, 0.);
            assert!((currents[0].1 - initial).abs() < 1e-12);
            assert_eq!(currents.len(), trace.time_points.len());
            for ((time, current), (t, voltage)) in currents.into_iter().zip(trace.node_voltage(out))
            {
                assert_eq!(time, t);
                assert!((current - load * voltage).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn recording_starts_at_the_exact_saved_boundary_and_does_not_change_the_trace() {
        let circuit = parse_netlist("V1 in 0 PWL(0 0 1 1)\nR1 in 0 10\n").unwrap();
        let analysis = TransientAnalysis::new(1., 0.25);
        let startup = TransientStartup::OperatingPoint;
        let start = 0.375;
        let baseline = analysis
            .run_window_with_startup(&circuit, start, Some(0.25), startup)
            .unwrap();
        let mut times = Vec::new();
        let recorded = analysis
            .run_window_recording(
                &circuit,
                start,
                Some(0.25),
                startup,
                DEFAULT_MAX_STEPS,
                |state| {
                    times.push(state.time);
                    let expected = -state.time * (0.1 + 1e-12);
                    assert!((state.branch_currents["v1"] - expected).abs() < 1e-12);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(times.first(), Some(&start));
        assert_eq!(times.last(), Some(&1.));
        assert_eq!(times, recorded.time_points);
        assert_eq!(recorded.time_points, baseline.time_points);
        assert_eq!(recorded.voltages, baseline.voltages);
    }

    #[test]
    fn a_rejected_switch_step_and_newton_trials_are_never_recorded() {
        // At h=1 the switch alternates between 0.5 V and 0.01 V.
        // Allow the full ramp initially so only a failed solve halves h.
        let circuit = parse_netlist(
            "V1 in 0 PWL(0 0 1 1)\nR1 in out 1\nC1 out 0 1\nS1 out 0 out 0 SM\n\
             .model SM SW RON=.01 ROFF=1e12 VT=.47\n",
        )
        .unwrap();
        let mut analysis =
            TransientAnalysis::new(1., 1.).with_method(IntegrationMethod::BackwardEuler);
        analysis.timestep_controller.reltol = 1.;
        analysis.timestep_controller.min_timestep = 0.5;
        let mut samples = Vec::new();
        let trace = analysis
            .run_window_recording(
                &circuit,
                0.,
                None,
                TransientStartup::OperatingPoint,
                DEFAULT_MAX_STEPS,
                |state| {
                    samples.push((state.time, state.branch_currents["v1"]));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(trace.time_points, [0., 0.5, 1.]);
        assert_eq!(samples.len(), 3);
        // The two accepted steps give V(out) = 1/6 V and 4/9 V.
        for ((time, current), (t, expected)) in
            samples
                .into_iter()
                .zip([(0., 0.), (0.5, -1. / 3.), (1., -5. / 9.)])
        {
            assert_eq!(time, t);
            assert!((current - expected).abs() < 1e-10);
        }
    }

    #[test]
    fn recording_errors_propagate_immediately_without_step_retries() {
        let circuit = parse_netlist("V1 in 0 1\nR1 in 0 10\n").unwrap();
        let analysis = TransientAnalysis::new(1., 0.25);
        for fail_at in [0., 0.25] {
            let mut times = Vec::new();
            let result = analysis.run_window_recording(
                &circuit,
                0.,
                None,
                TransientStartup::OperatingPoint,
                DEFAULT_MAX_STEPS,
                |state| {
                    times.push(state.time);
                    if state.time == fail_at {
                        return Err(SpicError::Solver("recording failed".into()));
                    }
                    Ok(())
                },
            );
            assert!(matches!(result, Err(SpicError::Solver(s)) if s == "recording failed"));
            assert_eq!(times.last(), Some(&fail_at));
            assert_eq!(times.len(), if fail_at == 0. { 1 } else { 2 });
        }
    }
}
