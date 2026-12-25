mod continuation;
mod fixed_source;
mod port;
mod stepping;
mod transfer;
mod voltage_loop;
pub use continuation::convergence_failure;
pub(super) use port::Port;
pub use transfer::{TFResult, TransferFunctionAnalysis};
pub use voltage_loop::voltage_source_loop;

use crate::circuit::elements::{
    uses_nonlinear_bias, BJTState, Bipolar, Capacitor, CurrentSource, Diode, DiodeState,
    ElementType, Inductor, Mosfet, MosfetState, Resistor, VoltageSource, JFET,
};
use crate::circuit::{
    validate_temperature, Circuit, CurrentControlledSwitch, Element, ElementState,
    HystereticSwitch, Latches, VoltageControlledSwitch,
};
use crate::netlist::{DcSweepRange, ParameterStep};
use crate::solver::mna::first_live_source_name;
use crate::solver::{MNAMatrix, NewtonRaphson};
use crate::{Result, SpicError};
use continuation::Progress;
use nalgebra::DVector;
use std::collections::{HashMap, HashSet};

pub(super) const UNSETTLED: &str =
    "switches with hysteresis do not settle in a consistent state at this bias";

fn dc_sample_matrix(circuit: &Circuit) -> Result<MNAMatrix> {
    let matrix = MNAMatrix::stamp_dc(circuit);
    if matrix.eq.rhs.iter().any(|value| !value.is_finite())
        || matrix
            .eq
            .sparse_entries()
            .any(|(_, _, value)| !value.is_finite())
    {
        return Err(SpicError::Solver(
            "DC sample matrix contains non-finite values".into(),
        ));
    }
    Ok(matrix)
}

pub(super) fn solve_dc_node_voltages(circuit: &Circuit) -> Result<DVector<f64>> {
    let mut matrix = dc_sample_matrix(circuit)?;
    let solution = matrix.solve_dc_trial()?;
    Ok(matrix.node_solution(&solution))
}

pub(super) fn solve_dc_voltage(circuit: &Circuit, node: usize) -> Result<f64> {
    // Perturbations for sensitivity, worst-case and Monte Carlo analyses
    // need a fresh bias for every trial. Linear custom elements still stamp once.
    let nonlinear = circuit
        .elements()
        .iter()
        .any(|e| uses_nonlinear_bias(e.as_ref()));
    let solution = if nonlinear {
        DCAnalysis::new().run(circuit)?
    } else {
        solve_dc_node_voltages(circuit)?
    };
    match node.checked_sub(1) {
        Some(column) => solution.get(column).copied().ok_or_else(|| {
            SpicError::Analysis(format!("node index {node} is outside the DC solution"))
        }),
        None => Ok(0.0),
    }
}

/// Check a value near the nominal one. A spread around the nominal
/// resistance must not pass through zero.
pub(super) fn validate_dc_trial_value(element: &dyn Element, value: f64) -> Result<f64> {
    let reversed = element
        .as_any()
        .downcast_ref::<Resistor>()
        .is_some_and(|r| r.value.signum() == -value.signum() && r.value != 0.0 && value != 0.0);
    if reversed {
        return Err(SpicError::Analysis(format!(
            "trial value reverses the sign of resistor '{}'",
            element.get_name()
        )));
    }
    validate_dc_value(element, value)
}

fn validate_dc_value(element: &dyn Element, value: f64) -> Result<f64> {
    let name = element.get_name();
    if !value.is_finite() {
        return Err(SpicError::Analysis(format!(
            "non-finite trial value for element '{name}'"
        )));
    }
    let device = element.as_any();
    if value < 0.0 && (device.is::<Capacitor>() || device.is::<Inductor>()) {
        return Err(SpicError::Analysis(format!(
            "negative trial value for passive element '{name}'"
        )));
    }
    if value == 0.0 && device.is::<Resistor>() {
        return Err(SpicError::Analysis(format!(
            "zero trial resistance for element '{name}'"
        )));
    }
    if device.is::<Resistor>() && !value.recip().is_finite() {
        return Err(SpicError::Analysis(format!(
            "non-finite trial conductance for element '{name}'"
        )));
    }
    Ok(value)
}

pub(super) fn perturb_dc_voltage(
    circuit: &mut Circuit,
    node: usize,
    element: usize,
    nominal_value: f64,
    trial_values: [f64; 2],
) -> Result<[f64; 2]> {
    perturb_dc_output(circuit, element, nominal_value, trial_values, |circuit| {
        solve_dc_voltage(circuit, node)
    })
}

/// Evaluate the same output at two trial values and restore the element
/// even when a trial bias or output measurement fails.
pub(super) fn perturb_dc_output(
    circuit: &mut Circuit,
    element: usize,
    nominal_value: f64,
    trial_values: [f64; 2],
    measure: impl Fn(&Circuit) -> Result<f64>,
) -> Result<[f64; 2]> {
    for value in trial_values {
        validate_dc_trial_value(circuit.elements()[element].as_ref(), value)?;
    }
    circuit.elements_mut()[element].set_value(trial_values[0]);
    let samples = measure(circuit).and_then(|first| {
        circuit.elements_mut()[element].set_value(trial_values[1]);
        measure(circuit).map(|second| [first, second])
    });
    circuit.elements_mut()[element].set_value(nominal_value);
    samples
}

type Bias = (DVector<f64>, ElementState);

type Watch<'a> = dyn FnMut(&DVector<f64>, Option<&DVector<f64>>) + 'a;

/// Which trial ends a Newton run.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Accept {
    /// One that repeats the trial before it.
    Settled,
    /// Also one that solves the circuit, although rounding still moves a part
    /// that hardly connects to ground. For a transient step, since the accepted
    /// samples before it already show which bias the circuit has.
    Solved,
    /// Like `Solved`, but the whole remaining step is small, with the part that
    /// rounding explains. For a first bias, which no earlier sample supports.
    Exact,
    /// Like `Exact`, but the steps ahead may go as far as [`WIDE_REACH`]. For
    /// a first bias that no other search finds.
    Near,
}

/// The trials from this one are checked, unless [`Accept::Settled`] applies. A
/// transient step can then also settle to the rounding of its coil voltages.
const FIRST_CHECK: usize = 100;
/// The largest remaining Newton step, in volts. It must stay far below the
/// thermal voltage: a trial far from the solution can step by that much too.
const CHECKED_ERROR: f64 = 5e-5;
/// The same with the part that rounding explains, for [`Accept::Exact`] and
/// [`Accept::Near`].
const WHOLE_ERROR: f64 = 1e-3;
/// The steps ahead for [`Accept::Near`] may go this far, in volts. Rounding
/// often moves a node that only leakage holds by 1 to 3 mV around a right bias.
/// This does not limit the error: a few results were 4 to 7 mV wrong. With
/// 10 mV many more were, some by 15 mV.
const WIDE_REACH: f64 = 3e-3;
/// The Newton steps that must stay close to a trial for [`Accept::Exact`] and
/// [`Accept::Near`].
/// So many halvings take any overdrive of a MOSFET below its leakage.
const STEPS_AHEAD: usize = 100;
/// Steps that go this far from a settled trial, in volts, lead to another
/// bias. Rounding alone can move a node that only leakage holds by millivolts.
const LEFT: f64 = 1e-2;

/// How one Newton run treats its trials.
struct Iteration<'a> {
    accept: Accept,
    /// Hysteretic switches that follow every trial instead of being held.
    released: Option<&'a Latches<'a>>,
    /// Average later trials with the previous one.
    averaged: bool,
    /// Sees each unconverged trial and the one before.
    watch: &'a mut Watch<'a>,
}

/// Linearize with every independent source scaled by `drive`.
fn stamp_driven(circuit: &Circuit, bias: &ElementState, drive: f64) -> MNAMatrix {
    if drive == 1.0 {
        return MNAMatrix::stamp_operating_point(circuit, bias);
    }
    MNAMatrix::stamp_real(circuit, None, |id, element, eq| {
        // A custom stamp may expose a built-in device through as_any().
        let device = element as &dyn std::any::Any;
        if let Some(v) = device.downcast_ref::<VoltageSource>() {
            v.stamp_value(eq, drive * v.value);
        } else if let Some(i) = device.downcast_ref::<CurrentSource>() {
            i.stamp_value(eq, drive * i.value);
        } else {
            element.stamp_operating_point(eq, bias, id);
        }
    })
}

pub struct DCAnalysis {
    pub newton: NewtonRaphson,
}

impl Default for DCAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

/// How far rounding can move a coil voltage, in volts. It is a difference of
/// terms such as L*I/h, which reach 1e8 V for 1 A in 1 mH after 10 ps. Never
/// allow more than the tolerance of an operating point.
fn coil_rounding(mna: &MNAMatrix, solution: &DVector<f64>) -> f64 {
    let nodes = mna.eq.node_unknowns;
    let largest = mna
        .eq
        .sparse_entries()
        .filter(|&(row, column, _)| row >= nodes && column >= nodes)
        .map(|(_, column, value)| (value * solution[column]).abs())
        .fold(0.0, f64::max);
    (4.0 * f64::EPSILON * largest).min(1e-6)
}

fn set_node_bias(state: &mut ElementState, voltages: &DVector<f64>) {
    state.node_voltages.clear();
    state.node_voltages.insert(0, 0.0);
    let voltages = voltages.iter().enumerate().map(|(i, &v)| (i + 1, v));
    state.node_voltages.extend(voltages);
}

impl DCAnalysis {
    pub fn new() -> Self {
        Self {
            newton: NewtonRaphson {
                max_iterations: 200,
                ..Default::default()
            },
        }
    }

    pub fn run(&self, circuit: &Circuit) -> Result<DVector<f64>> {
        self.run_from(circuit, &mut HashMap::new())
    }

    // Start from the given switch states and return those of this bias.
    // Every other device starts from scratch.
    fn run_from(
        &self,
        circuit: &Circuit,
        latches: &mut HashMap<usize, bool>,
    ) -> Result<DVector<f64>> {
        if circuit.elements().is_empty() && circuit.node_count() <= 1 {
            return Ok(DVector::zeros(1));
        }

        let (solution, state) = self.operating_point_from(circuit, latches)?;
        *latches = state.switch_latches;
        if solution.is_empty() && first_live_source_name(circuit).is_none() {
            Ok(DVector::zeros(1))
        } else {
            Ok(solution)
        }
    }

    pub fn operating_point(&self, circuit: &Circuit) -> Result<DVector<f64>> {
        self.run(circuit)
    }

    pub fn operating_point_state(&self, circuit: &Circuit) -> Result<(DVector<f64>, ElementState)> {
        self.operating_point_from(circuit, &HashMap::new())
    }

    fn operating_point_from(
        &self,
        circuit: &Circuit,
        latches: &HashMap<usize, bool>,
    ) -> Result<Bias> {
        self.operating_point_traced(circuit, latches, &mut Progress::default())
    }

    fn operating_point_traced(
        &self,
        circuit: &Circuit,
        latches: &HashMap<usize, bool>,
        progress: &mut Progress,
    ) -> Result<Bias> {
        let mut initial = ElementState::new();
        initial.switch_latches.clone_from(latches);
        let mut advanced = false;
        let result = self.solve_bias(circuit, initial.clone(), |bias, previous| {
            advanced = previous.is_some();
            Ok(MNAMatrix::stamp_operating_point(circuit, bias))
        });
        // A full-rank first solve can drive a cutoff channel so far that
        // its next tangent loses smaller conductances to roundoff.
        let result = match result {
            Err(SpicError::SingularMatrix) if advanced => {
                stepping::recover(self, circuit).ok_or(SpicError::SingularMatrix)
            }
            result => result,
        };
        match result {
            Err(e) if continuation::can_recover(&e, circuit, advanced) => {
                continuation::recover(self, circuit, &initial, progress, |bias, _, drive| {
                    Ok(stamp_driven(circuit, bias, drive))
                })
                .ok_or(e)
            }
            result => result,
        }
    }

    /// Solve like [`Self::solve_bias`] from the initial state, then try
    /// continuation if this fails and [`continuation::can_recover`] allows it.
    /// The last argument of `stamp` scales the independent sources. The
    /// original error survives a failed recovery.
    pub(super) fn solve_or_continue(
        &self,
        circuit: &Circuit,
        initial: &ElementState,
        mut stamp: impl FnMut(&ElementState, Option<&DVector<f64>>, f64) -> Result<MNAMatrix>,
    ) -> Result<Bias> {
        let mut advanced = false;
        let result = self.solve_bias(circuit, initial.clone(), |bias, previous| {
            advanced = previous.is_some();
            stamp(bias, previous, 1.0)
        });
        match result {
            Err(e) if continuation::can_recover(&e, circuit, advanced) => {
                continuation::recover(self, circuit, initial, &mut Progress::default(), stamp)
                    .ok_or(e)
            }
            result => result,
        }
    }

    /// Solve a sequence of linearizations. Transient callers supply the
    /// last accepted bias as an initial guess and hold reactive history fixed
    /// in the stamp callback until the step is accepted.
    pub(super) fn solve_bias(
        &self,
        circuit: &Circuit,
        state: ElementState,
        mut stamp: impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Result<Bias> {
        let latches = Latches::of(circuit);
        if latches.is_empty() {
            return self.solve_held(Accept::Settled, circuit, state, stamp);
        }
        let settled = self
            .solve_held(Accept::Settled, circuit, state.clone(), &mut stamp)
            .and_then(|held| self.settle_latches(circuit, held, &mut stamp));
        // A state that the controls rule out can leave the circuit without
        // a solution.
        match settled {
            Err(e @ (SpicError::ConvergenceFailed { .. } | SpicError::SingularMatrix)) => self
                .settle_released(circuit, &latches, state, stamp)
                .ok_or(e),
            settled => settled,
        }
    }

    /// Leave an initial state without a solution. Newton iterates select
    /// states that have one, but may overshoot a band on the way. Undo the
    /// changes that the circuit can do without. First undo all of them
    /// before it settles, since switches can hold each other. Then try the
    /// remaining ones singly, since an undone switch can upset another.
    fn settle_released(
        &self,
        circuit: &Circuit,
        latches: &Latches<'_>,
        initial: ElementState,
        mut stamp: impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Option<Bias> {
        let first = latches.held(&initial);
        let changes = |states: &[bool]| states.iter().zip(&first).filter(|(a, b)| a != b).count();
        let mut settled = self
            .solve_released(
                Accept::Settled,
                circuit,
                initial.clone(),
                Some(latches),
                &mut stamp,
            )
            .ok()?;
        let mut unsolvable = HashSet::from([first.clone()]);
        for together in [true, false] {
            let mut states = latches.held(&settled.1);
            let mut undone = None;
            let mut since_change = 0;
            for i in (0..first.len()).cycle() {
                if since_change == first.len() {
                    break;
                }
                since_change += 1;
                if states[i] == first[i] {
                    continue;
                }
                let mut trial = states.clone();
                trial[i] = first[i];
                if unsolvable.contains(&trial) {
                    continue;
                }
                let mut start = initial.clone();
                latches.set(&mut start, &trial);
                let Ok(bias) = self.solve_held(Accept::Settled, circuit, start, &mut stamp) else {
                    unsolvable.insert(trial);
                    continue;
                };
                if together {
                    states = trial;
                    undone = Some(bias);
                    since_change = 0;
                } else if let Ok(bias) = self.settle_latches(circuit, bias, &mut stamp) {
                    let next = latches.held(&bias.1);
                    if changes(&next) < changes(&states) {
                        states = next;
                        settled = bias;
                        since_change = 0;
                    }
                }
            }
            if let Some(Ok(bias)) =
                undone.map(|bias| self.settle_latches(circuit, bias, &mut stamp))
            {
                if changes(&latches.held(&bias.1)) < changes(&latches.held(&settled.1)) {
                    settled = bias;
                }
            }
        }
        Some(settled)
    }

    /// Move each hysteretic switch to the state its control selects and
    /// solve again, until every state agrees with its own bias. Newton
    /// iterates may overshoot, so only a converged bias can flip a switch.
    pub(super) fn settle_latches(
        &self,
        circuit: &Circuit,
        (mut solution, mut state): Bias,
        mut stamp: impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Result<Bias> {
        let latches = Latches::of(circuit);
        if latches.is_empty() {
            return Ok((solution, state));
        }
        let mut visited = HashSet::new();
        loop {
            let held = latches.held(&state);
            let next = latches.next(&state);
            if next == held {
                latches.set(&mut state, &held);
                return Ok((solution, state));
            }
            visited.insert(held);
            if visited.contains(&next) {
                return Err(SpicError::Solver(UNSETTLED.into()));
            }
            latches.set(&mut state, &next);
            (solution, state) = self.solve_held(Accept::Settled, circuit, state, &mut stamp)?;
        }
    }

    /// Solve with every hysteretic switch held in its state from `state`.
    pub(super) fn solve_held(
        &self,
        accept: Accept,
        circuit: &Circuit,
        state: ElementState,
        stamp: impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Result<Bias> {
        self.solve_released(accept, circuit, state, None, stamp)
    }

    fn solve_released(
        &self,
        accept: Accept,
        circuit: &Circuit,
        state: ElementState,
        released: Option<&Latches<'_>>,
        stamp: impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Result<Bias> {
        let iteration = Iteration {
            accept,
            released,
            averaged: true,
            watch: &mut |_, _| {},
        };
        self.iterate(circuit, state, iteration, stamp)
    }

    // Released latches follow every iterate, and convergence also requires
    // that none of them changed after the last solve.
    fn iterate(
        &self,
        circuit: &Circuit,
        mut state: ElementState,
        Iteration {
            accept,
            released,
            averaged,
            watch,
        }: Iteration<'_>,
        mut stamp: impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Result<Bias> {
        if !self.newton.vntol.is_finite() || self.newton.vntol <= 0.0 {
            return Err(SpicError::Analysis(
                "DC voltage tolerance must be finite and positive".into(),
            ));
        }
        let has_switches = circuit.elements().iter().any(|e| {
            matches!(
                e.element_type(),
                ElementType::VoltageControlledSwitch | ElementType::CurrentControlledSwitch
            )
        });
        // JFETs read their terminal biases directly from node voltages.
        // Keep branch currents out of this map and make ground explicit.
        let has_jfet = circuit
            .elements()
            .iter()
            .any(|e| e.element_type() == ElementType::JFET);
        let mut previous: Option<DVector<f64>> = None;
        let mut reverse_limited = false;
        let mut solved = None;

        for iteration in 0..self.newton.max_iterations {
            let mut mna = stamp(&state, previous.as_ref())?;
            let solved_full = mna.solve_dc()?;
            let mut solution = mna.node_solution(&solved_full);
            let mut max_delta = f64::INFINITY;
            let mut tolerance = self.newton.vntol;
            if accept == Accept::Solved && iteration >= FIRST_CHECK {
                tolerance = tolerance.max(coil_rounding(&mna, &solved_full));
            }
            if let Some(prev) = &previous {
                max_delta = solution
                    .iter()
                    .zip(prev.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                if accept != Accept::Settled && iteration >= FIRST_CHECK && solved.is_none() {
                    let trial =
                        Self::solved(accept, circuit, &mna, &solved_full, &state, &mut stamp);
                    solved = trial.map(|state| (solution.clone(), state));
                }
                // Damp only intermediate trials. The accepted node voltages
                // and branch currents must come from the same linear solve.
                // A current source driving a reverse-blocking junction can
                // put I/gmin on a node before breakdown. Averaging that raw
                // iterate into the next solve defeats the diode's own limit.
                if averaged && iteration >= 4 && !reverse_limited && max_delta >= tolerance {
                    solution = prev.zip_map(&solution, f64::midpoint);
                }
            }

            // A threshold crossing changes the circuit topology even when the
            // control signal changed by less than the voltage tolerance.
            let mut switched = false;
            if has_switches {
                let mut next = ElementState::new();
                set_node_bias(&mut next, &solution);
                next.branch_currents = mna.branch_current_solution(&solved_full);
                for element in circuit.elements() {
                    let device = element.as_any();
                    if let Some(sw) = device.downcast_ref::<VoltageControlledSwitch>() {
                        switched |= sw.resistance_for_control(sw.control_voltage(&state))
                            != sw.resistance_for_control(sw.control_voltage(&next));
                    } else if let Some(sw) = device.downcast_ref::<CurrentControlledSwitch>() {
                        require_sense_branch(&next, &sw.voltage_source_name, &sw.name)?;
                        switched |= sw.resistance_for_state(Some(&state))
                            != sw.resistance_for_state(Some(&next));
                    } else if let Some(sw) = device.downcast_ref::<HystereticSwitch>() {
                        if let Some(source) = sw.sense_source() {
                            require_sense_branch(&next, source, sw.get_name())?;
                        }
                    }
                }
                if let Some(latches) = released {
                    let held = latches.held(&state);
                    let states = latches.select(&next, &held);
                    switched |= states != held;
                    latches.set(&mut state, &states);
                }
                state.node_voltages = next.node_voltages;
                state.branch_currents = next.branch_currents;
            } else if has_jfet {
                set_node_bias(&mut state, &solution);
            }

            let (state_delta, limited) = Self::update_device_state(circuit, &solution, &mut state);
            reverse_limited = limited;

            if !switched && max_delta.max(state_delta) < tolerance {
                if !has_switches {
                    state.branch_currents = mna.branch_current_solution(&solved_full);
                }
                let is_done = accept == Accept::Solved
                    || Self::stays(
                        Accept::Settled,
                        circuit,
                        &mna,
                        &solution,
                        &state,
                        &mut stamp,
                    );
                if is_done {
                    return Ok((solution, state));
                }
            }

            watch(&solution, previous.as_ref());
            previous = Some(solution);
        }

        // Trials that settle come first, so this only replaces a failure.
        solved.ok_or(SpicError::ConvergenceFailed {
            iterations: self.newton.max_iterations,
        })
    }

    /// Return the state at `full`, the nodes and currents that `mna` gave, if
    /// almost no Newton step remains there. The part of the step that rounding
    /// explains may be larger, see [`Accept`].
    fn solved(
        accept: Accept,
        circuit: &Circuit,
        mna: &MNAMatrix,
        full: &DVector<f64>,
        state: &ElementState,
        stamp: &mut impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> Option<ElementState> {
        let nodes = mna.node_solution(full);
        if nodes.amax() > continuation::supply_limit(circuit, &nodes) {
            return None;
        }
        let mut state = state.clone();
        state.branch_currents = mna.branch_current_solution(full);
        set_node_bias(&mut state, &nodes);
        Self::update_device_state(circuit, &nodes, &mut state);
        // No device may still limit its voltage.
        if Self::update_device_state(circuit, &nodes, &mut state) != (0.0, false) {
            return None;
        }
        let mut equations = stamp(&state, Some(&nodes)).ok()?;
        let step = equations.remaining_step(full)?;
        if equations.node_solution(&step).amax() > CHECKED_ERROR {
            return None;
        }
        if accept != Accept::Solved {
            // A high gain can turn a rounding error into a large voltage.
            let step = equations.newton_step(full)?;
            if equations.node_solution(&step).amax() > WHOLE_ERROR {
                return None;
            }
            if !Self::stays(accept, circuit, mna, &nodes, &state, stamp) {
                return None;
            }
        }
        Some(state)
    }

    /// The overdrive at each channel end within [`WHOLE_ERROR`] of its threshold.
    fn threshold_channels(circuit: &Circuit, state: &ElementState) -> Vec<(usize, f64)> {
        let mut channels = Vec::new();
        for (id, element) in circuit.elements().iter().enumerate() {
            let device = element.as_any();
            let ends = if let Some(mosfet) = device.downcast_ref::<Mosfet>() {
                state.mosfet_state(id).map(|at| {
                    let channel = mosfet.channel_bias(at.vgs, at.vds, at.vbs);
                    [channel.overdrive, channel.overdrive - channel.drain]
                })
            } else if let Some(jfet) = device.downcast_ref::<JFET>() {
                let at = state.fet_junction_biases.get(&id);
                at.map(|&at| jfet.overdrives(at))
            } else {
                None
            };
            for (end, overdrive) in ends.into_iter().flatten().enumerate() {
                if overdrive.abs() < WHOLE_ERROR {
                    channels.push((2 * id + end, overdrive));
                }
            }
        }
        channels
    }

    /// A FET that has just turned on halves its overdrive in each step, so a
    /// small step can also begin a way of volts. Follow it from `nodes` and
    /// tell whether all steps have a solution near these.
    fn stays(
        accept: Accept,
        circuit: &Circuit,
        mna: &MNAMatrix,
        nodes: &DVector<f64>,
        state: &ElementState,
        stamp: &mut impl FnMut(&ElementState, Option<&DVector<f64>>) -> Result<MNAMatrix>,
    ) -> bool {
        let has_settled = accept == Accept::Settled;
        let reach = match accept {
            Accept::Exact => WHOLE_ERROR,
            Accept::Near => WIDE_REACH,
            Accept::Settled | Accept::Solved => LEFT,
        };
        let mut ahead = state.clone();
        let mut channels = Self::threshold_channels(circuit, state);
        for _ in 0..STEPS_AHEAD {
            // A trial that settled has only its channels left to follow.
            if has_settled && channels.is_empty() {
                break;
            }
            let next = stamp(&ahead, Some(nodes)).and_then(|mut mna| mna.solve_dc());
            let Ok(next) = next else {
                return false;
            };
            let next = mna.node_solution(&next);
            if (&next - nodes).amax() > reach {
                return false;
            }
            set_node_bias(&mut ahead, &next);
            Self::update_device_state(circuit, &next, &mut ahead);
            let last = std::mem::replace(&mut channels, Self::threshold_channels(circuit, &ahead));
            let rests = |(old, new): (&(usize, f64), &(usize, f64))| {
                old.0 == new.0 && (old.1 - new.1).abs() <= f64::max(0.1 * new.1.abs(), 1e-12)
            };
            if has_settled && last.len() == channels.len() && last.iter().zip(&channels).all(rests)
            {
                break;
            }
        }
        true
    }

    fn node_voltage(solution: &DVector<f64>, node_idx: usize) -> f64 {
        if node_idx == 0 {
            0.0
        } else {
            solution.get(node_idx - 1).copied().unwrap_or(0.0)
        }
    }

    pub(super) fn update_device_state(
        circuit: &Circuit,
        solution: &DVector<f64>,
        state: &mut ElementState,
    ) -> (f64, bool) {
        let mut reverse_limited = false;
        let previous_diode_states = state.diode_state_snapshot();
        let previous_mosfet_states = state.mosfet_state_snapshot();
        let previous_fet = std::mem::take(&mut state.fet_junction_biases);
        let previous_bjt_states = state.bjt_state_snapshot();
        let mut max_state_delta = 0.0_f64;

        state.clear_semiconductor_states();

        for (element_id, element) in circuit.elements().iter().enumerate() {
            match element.element_type() {
                ElementType::Diode => {
                    if let Some(diode) = element.as_any().downcast_ref::<Diode>() {
                        let raw = Self::node_voltage(solution, diode.node_p)
                            - Self::node_voltage(solution, diode.node_n);
                        let previous = previous_diode_states.get(&element_id);
                        let vd = diode.limit_bias(raw, previous);
                        reverse_limited |= diode.bv.is_some() && raw < vd;
                        // A stable limited tangent alone cannot establish convergence.
                        max_state_delta = max_state_delta.max((raw - vd).abs());
                        let (current, conductance) = diode.shockley(vd);
                        if let Some(previous) = previous {
                            max_state_delta = max_state_delta.max((vd - previous.voltage).abs());
                        }
                        state.set_diode_state(
                            element_id,
                            DiodeState {
                                voltage: vd,
                                current,
                                conductance,
                            },
                        );
                    }
                }
                ElementType::JFET => {
                    if let Some(jfet) = element.as_any().downcast_ref::<JFET>() {
                        let gate = Self::node_voltage(solution, jfet.node_g);
                        let raw = [jfet.node_s, jfet.node_d]
                            .map(|pin| gate - Self::node_voltage(solution, pin));
                        let old = previous_fet.get(&element_id).copied().unwrap_or_default();
                        let limited = jfet.limit_gate_bias(raw, old);
                        for i in 0..2 {
                            max_state_delta = max_state_delta
                                .max((raw[i] - limited[i]).abs())
                                .max((limited[i] - old[i]).abs());
                        }
                        state.fet_junction_biases.insert(element_id, limited);
                    }
                }
                ElementType::Mosfet => {
                    if let Some(mosfet) = element.as_any().downcast_ref::<Mosfet>() {
                        let vd = Self::node_voltage(solution, mosfet.node_d);
                        let vg = Self::node_voltage(solution, mosfet.node_g);
                        let vs = Self::node_voltage(solution, mosfet.node_s);
                        let vb = Self::node_voltage(solution, mosfet.node_b);
                        let (mut vgs, mut vds, mut vbs) = (vg - vs, vd - vs, vb - vs);
                        let body = mosfet.body_diodes().map(|diodes| {
                            let old = previous_fet.get(&element_id).copied().unwrap_or_default();
                            let raw = [vbs, vb - vd];
                            let limited = std::array::from_fn(|i| {
                                let value = diodes[i].limit(raw[i], old[i]);
                                max_state_delta = max_state_delta
                                    .max((raw[i] - value).abs())
                                    .max((value - old[i]).abs());
                                value
                            });
                            // A current drive can push a cutoff diffusion many
                            // kilovolts forward on its first linear solve.
                            // Evaluate the channel at the same limited terminal
                            // voltages, holding gate-to-bulk voltage fixed.
                            if raw != limited {
                                vbs = limited[0];
                                vgs = (vg - vb) + vbs;
                                vds = vbs - limited[1];
                            }
                            limited
                        });
                        let (ids, gm, gds) = mosfet.ids(vgs, vds, vbs);
                        if let Some(previous) = previous_mosfet_states.get(&element_id) {
                            max_state_delta = max_state_delta
                                .max((vgs - previous.vgs).abs())
                                .max((vds - previous.vds).abs())
                                .max((vbs - previous.vbs).abs());
                        }
                        state.set_mosfet_state(
                            element_id,
                            MosfetState {
                                vgs,
                                vds,
                                vbs,
                                ids,
                                gm,
                                gds,
                            },
                        );
                        if let Some(voltages) = body {
                            state.fet_junction_biases.insert(element_id, voltages);
                        }
                    }
                }
                ElementType::BJT => {
                    if let Some(q) = Bipolar::of(element.as_ref()) {
                        let bjt = q.device;
                        let vc = Self::node_voltage(solution, bjt.node_c);
                        let vb = Self::node_voltage(solution, bjt.node_b);
                        let ve = Self::node_voltage(solution, bjt.node_e);
                        let raw_vbe = vb - ve;
                        let raw_vbc = vb - vc;
                        let previous = previous_bjt_states.get(&element_id);
                        let (vbe, vbc) = bjt.limit_bias(raw_vbe, raw_vbc, previous);
                        max_state_delta = max_state_delta
                            .max((raw_vbe - vbe).abs())
                            .max((raw_vbc - vbc).abs());
                        if let Some(previous) = previous_bjt_states.get(&element_id) {
                            max_state_delta = max_state_delta
                                .max((vbe - previous.vbe).abs())
                                .max((vbc - previous.vbc).abs());
                        }
                        let [ic, ib, ie] = q.terminal_currents(vbe, vbc);
                        state.set_bjt_state(
                            element_id,
                            BJTState {
                                vbe,
                                vbc,
                                ic,
                                ib,
                                ie,
                            },
                        );
                    }
                }
                _ => {}
            }
        }

        (max_state_delta, reverse_limited)
    }
}

fn require_sense_branch(bias: &ElementState, source: &str, switch: &str) -> Result<()> {
    if bias
        .branch_currents
        .contains_key(&source.to_ascii_lowercase())
    {
        return Ok(());
    }
    Err(SpicError::Analysis(format!(
        "unknown sense branch '{source}' for switch '{switch}'"
    )))
}

#[derive(Debug, Clone)]
pub struct DCSweepResult {
    /// Sweep coordinates in volts, amperes, ohms or degrees Celsius.
    pub source_values: Vec<f64>,
    pub node_voltages: Vec<DVector<f64>>,
    /// Original spelling of the swept element name or TEMP.
    pub source_name: String,
}

/// Two independent grids with the first .DC target varying fastest.
#[derive(Debug, Clone)]
pub struct NestedDCSweepResult {
    pub inner_name: String,
    pub outer_name: String,
    pub inner_values: Vec<f64>,
    pub outer_values: Vec<f64>,
    /// Row `outer_index * inner_values.len() + inner_index`, excluding ground.
    pub node_voltages: Vec<DVector<f64>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DcTarget {
    Source(usize),
    Resistor(usize),
    Temperature,
}

impl DcTarget {
    fn resolve(circuit: &Circuit, name: &str) -> Result<Self> {
        if name.eq_ignore_ascii_case("TEMP") {
            return Ok(Self::Temperature);
        }
        let mut matches = circuit
            .elements()
            .iter()
            .enumerate()
            .filter(|(_, element)| element.get_name().eq_ignore_ascii_case(name));
        let (index, element) = matches
            .next()
            .ok_or_else(|| SpicError::Analysis(format!("DC target '{name}' not found")))?;
        if matches.next().is_some() {
            return Err(SpicError::Analysis(format!("Ambiguous DC target '{name}'")));
        }
        let device = element.as_any();
        if device.is::<VoltageSource>() || device.is::<CurrentSource>() {
            Ok(Self::Source(index))
        } else if device.is::<Resistor>() {
            Ok(Self::Resistor(index))
        } else {
            Err(SpicError::Analysis(format!(
                "'{name}' must be an independent voltage or current source, a resistor or TEMP"
            )))
        }
    }

    // Check both bounds, including a stop that falls between samples.
    fn validate_bounds(self, circuit: &Circuit, start: f64, stop: f64) -> Result<()> {
        for value in [start, stop] {
            match self {
                Self::Temperature => validate_temperature(value)?,
                Self::Resistor(index) | Self::Source(index) => {
                    validate_dc_value(circuit.elements()[index].as_ref(), value)?;
                }
            }
        }
        Ok(())
    }

    // A nested sweep changes only the value of a second, distinct target.
    // Unwind each axis independently, including errors from the inner solve.
    fn for_each(
        self,
        circuit: &mut Circuit,
        values: &[f64],
        mut sample: impl FnMut(&mut Circuit) -> Result<()>,
    ) -> Result<()> {
        match self {
            Self::Temperature => {
                let mut change = circuit.temperature_change()?;
                for &value in values {
                    sample(change.apply(value)?)?;
                }
                Ok(())
            }
            Self::Source(index) | Self::Resistor(index) => {
                let original = circuit.elements()[index].get_value();
                let result = values.iter().try_for_each(|&value| {
                    circuit.elements_mut()[index].set_value(value);
                    sample(circuit)
                });
                circuit.elements_mut()[index].set_value(original);
                result
            }
        }
    }
}

fn dc_grid(name: &str, start: f64, stop: f64, step: f64) -> Result<Vec<f64>> {
    ParameterStep::from_literals(
        name,
        &start.to_string(),
        &stop.to_string(),
        &step.to_string(),
    )
    .and_then(|grid| grid.sample_values())
    .map_err(|error| SpicError::Analysis(format!("invalid .DC grid for '{name}': {error}")))
}

pub struct DCSweepAnalysis {
    pub newton: NewtonRaphson,
}

type StateRecorder<'a> = dyn FnMut(&ElementState) -> Result<()> + 'a;

impl Default for DCSweepAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl DCSweepAnalysis {
    pub fn new() -> Self {
        Self {
            newton: DCAnalysis::new().newton,
        }
    }

    pub(super) fn find_source_index(circuit: &Circuit, source_name: &str) -> Result<usize> {
        match DcTarget::resolve(circuit, source_name)? {
            DcTarget::Source(index) => Ok(index),
            _ => Err(SpicError::Analysis(format!(
                "'{source_name}' must be an independent voltage or current source"
            ))),
        }
    }

    /// Sweep a fixed number of evenly spaced samples, including both endpoints for points > 1.
    pub fn sweep_1d(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<DCSweepResult> {
        if !(1..=1_000_000).contains(&points) {
            return Err(SpicError::Analysis(
                "DC sweep requires 1 to 1000000 samples".into(),
            ));
        }
        let values = super::param_sweep::fixed_sweep_grid(start, end, points)?;
        self.sweep_values(circuit, source_name, end, values, None)
    }

    /// Sweep in signed increments. An off-grid stop is a bound, not an extra sample.
    pub fn sweep_step(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        start: f64,
        end: f64,
        step: f64,
    ) -> Result<DCSweepResult> {
        let values = dc_grid(source_name, start, end, step)?;
        self.sweep_values(circuit, source_name, end, values, None)
    }

    /// Observe the converged state once per output row, before the swept
    /// value is restored. The branch currents and voltages share one solve.
    pub(crate) fn sweep_step_recording(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        start: f64,
        end: f64,
        step: f64,
        mut record: impl FnMut(&ElementState) -> Result<()>,
    ) -> Result<DCSweepResult> {
        let values = dc_grid(source_name, start, end, step)?;
        self.sweep_values(circuit, source_name, end, values, Some(&mut record))
    }

    fn sweep_values(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        stop: f64,
        source_values: Vec<f64>,
        mut record: Option<&mut StateRecorder<'_>>,
    ) -> Result<DCSweepResult> {
        let target = DcTarget::resolve(circuit, source_name)?;
        MNAMatrix::validate_dc_references(circuit)?;
        target.validate_bounds(circuit, source_values[0], stop)?;
        // Voltage-only temperature trials can use a single linear stamp.
        // They are independent, unlike a sweep that carries switch states.
        if target == DcTarget::Temperature && record.is_none() && Latches::of(circuit).is_empty() {
            let result = super::ParamSweepAnalysis { inner: self.newton }
                .solve_temperature_trials(circuit, source_values)?;
            return Ok(DCSweepResult {
                source_name: source_name.to_owned(),
                source_values: result.step_values,
                node_voltages: result.node_voltages,
            });
        }
        let mut node_voltages = super::param_sweep::sweep_buffer(source_values.len())?;
        let analysis = DCAnalysis {
            newton: self.newton,
        };
        let mut prepared = fixed_source::prepare(circuit, target, &self.newton);
        let mut fixed = prepared
            .as_mut()
            .map(|(matrix, drive)| (matrix.fixed_dc(), drive));
        #[cfg(feature = "experimental-dc-batch")]
        if let Some((system, drive)) = &mut fixed {
            let matrix = system.matrix();
            if record.is_none()
                && source_values.len() > 1
                && matrix.config.should_use_sparse(matrix.eq.num_nodes)
            {
                drive.solve_many(system, circuit, target, &source_values, &mut node_voltages)?;
                return Ok(DCSweepResult {
                    source_values,
                    node_voltages,
                    source_name: source_name.to_string(),
                });
            }
        }
        let mut latches = HashMap::new();
        target.for_each(circuit, &source_values, |trial| {
            let voltages = if let Some((system, drive)) = &mut fixed {
                drive.solve(system, trial, record.as_deref_mut())?
            } else if let Some(record) = record.as_mut() {
                let (voltages, state) = analysis.operating_point_from(trial, &latches)?;
                record(&state)?;
                latches = state.switch_latches;
                voltages
            } else {
                analysis.run_from(trial, &mut latches)?
            };
            node_voltages.push(voltages);
            Ok(())
        })?;
        Ok(DCSweepResult {
            source_values,
            node_voltages,
            source_name: source_name.to_string(),
        })
    }

    /// Sweep the first target for each value of the second. Both targets are
    /// restored to their original values even when a trial fails.
    pub fn sweep_2d(
        &self,
        circuit: &mut Circuit,
        inner: &DcSweepRange,
        outer: &DcSweepRange,
    ) -> Result<NestedDCSweepResult> {
        let inner_target = DcTarget::resolve(circuit, &inner.target)?;
        let outer_target = DcTarget::resolve(circuit, &outer.target)?;
        if inner_target == outer_target {
            return Err(SpicError::Analysis(format!(
                "nested .DC requires distinct targets, got '{}' twice",
                inner.target
            )));
        }
        MNAMatrix::validate_dc_references(circuit)?;
        inner_target.validate_bounds(circuit, inner.start, inner.stop)?;
        outer_target.validate_bounds(circuit, outer.start, outer.stop)?;
        let inner_values = dc_grid(&inner.target, inner.start, inner.stop, inner.step)?;
        let outer_values = dc_grid(&outer.target, outer.start, outer.stop, outer.step)?;
        let count = inner_values
            .len()
            .checked_mul(outer_values.len())
            .filter(|&count| count <= 1_000_000)
            .ok_or_else(|| {
                SpicError::Analysis("nested .DC sweep exceeds 1000000 samples".into())
            })?;
        let mut node_voltages = super::param_sweep::sweep_buffer(count)?;
        let analysis = DCAnalysis {
            newton: self.newton,
        };
        outer_target.for_each(circuit, &outer_values, |row| {
            let mut latches = HashMap::new();
            inner_target.for_each(row, &inner_values, |trial| {
                node_voltages.push(analysis.run_from(trial, &mut latches)?);
                Ok(())
            })
        })?;
        Ok(NestedDCSweepResult {
            inner_name: inner.target.clone(),
            outer_name: outer.target.clone(),
            inner_values,
            outer_values,
            node_voltages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{circuit::elements::VT, parser::parse_netlist};

    const THERMAL: &str = "V1 x 0 2\nR1 x 0 1k TC1=.01\n.TEMP 42\n";

    const STAMP: fn(&ElementState, &Circuit) -> Result<MNAMatrix> =
        |state, circuit| Ok(MNAMatrix::stamp_operating_point(circuit, state));

    #[test]
    fn a_solved_trial_leaves_almost_no_newton_step() {
        for (deck, node, error) in [
            (
                "V1 a 0 0.5\nR1 a b 1k\nD1 b 0 D\n.model D D(IS=1f)\n",
                1,
                5e-5,
            ),
            (
                "V1 a 0 1k\nR1 a b 1k\nD1 b 0 D\n.model D D(IS=1f)\n",
                1,
                5e-5,
            ),
            (
                "V1 a 0 5\nR1 a d 1k\nV2 g 0 -1\nJ1 d g 0 J\n.model J NJF(VTO=-2 BETA=1m)\n",
                2,
                5e-5,
            ),
            (
                "V1 a 0 5\nR1 a b 1k\nS1 b 0 a 0 S\n.model S SW(VT=1 RON=1 ROFF=1g)\n",
                1,
                5e-5,
            ),
        ] {
            let circuit = parse_netlist(deck).unwrap();
            let (nodes, bias) = DCAnalysis::new()
                .solve_bias(&circuit, ElementState::default(), |state, _| {
                    STAMP(state, &circuit)
                })
                .unwrap();
            let mut matrix = STAMP(&bias, &circuit).unwrap();
            let full = matrix.solve_dc().unwrap();
            // These two must come from the trial.
            let mut before = bias.clone();
            before.node_voltages.clear();
            before.branch_currents.clear();
            for part in [-2., -0.5, 0., 0.5, 2.] {
                let mut trial = full.clone();
                trial[node] += part * error;
                let mut stamp =
                    |state: &ElementState, _: Option<&DVector<f64>>| STAMP(state, &circuit);
                let state = DCAnalysis::solved(
                    Accept::Solved,
                    &circuit,
                    &matrix,
                    &trial,
                    &before,
                    &mut stamp,
                );
                assert_eq!(state.is_some(), f64::abs(part) < 1., "{deck}{part}");
                if let Some(state) = state {
                    assert_eq!(state.node_voltages[&0], 0., "{deck}");
                    for (i, voltage) in nodes.iter().enumerate() {
                        assert!((state.node_voltages[&(i + 1)] - voltage).abs() < error);
                    }
                    let current = state.branch_currents["v1"];
                    let expected = -(nodes[0] - nodes[node]) / 1e3;
                    assert!((current / expected - 1.).abs() < 1e-4, "{deck}{current}");
                }
            }
        }
    }

    #[test]
    fn a_first_bias_counts_the_rounding_that_a_high_gain_amplifies() {
        let circuit =
            parse_netlist("V1 r 0 3.42\nE1 g 0 r fb 100k\nR1 g o 1g\nR2 o fb 1m\nR3 fb 0 1t\n")
                .unwrap();
        // In the order of the deck.
        let (g, fb, o) = (1, 2, 3);
        let state = ElementState::default();
        let mut matrix = STAMP(&state, &circuit).unwrap();
        let full = matrix.solve_dc().unwrap();
        // Only 6 pA at `o` shows the first error, less than R2 loses to rounding.
        for (error, exact) in [(2f64.powi(-24), false), (2f64.powi(-30), true)] {
            let mut trial = full.clone();
            trial[o] -= error;
            trial[fb] -= error;
            trial[g] += 1e5 * error;
            for (accept, accepted) in [(Accept::Solved, true), (Accept::Exact, exact)] {
                let mut stamp =
                    |state: &ElementState, _: Option<&DVector<f64>>| STAMP(state, &circuit);
                let state =
                    DCAnalysis::solved(accept, &circuit, &matrix, &trial, &state, &mut stamp);
                assert_eq!(state.is_some(), accepted, "{error}");
            }
        }
    }

    #[test]
    fn a_solved_trial_only_replaces_a_run_that_does_not_settle() {
        let source = |volts: f64| parse_netlist(&format!("V1 a 0 {volts}\nR1 a 0 1\n")).unwrap();
        // Move the source by `noise(trial)` volts, up and down in turn.
        let run = |accept: Accept, noise: fn(usize) -> f64| {
            let (exact, start) = (source(1.0), ElementState::default());
            let mut trial = 0;
            DCAnalysis::new().solve_held(accept, &exact, start, |state, _| {
                // Only the check sets the node voltages. It sees the exact source.
                if !state.node_voltages.is_empty() {
                    return STAMP(state, &exact);
                }
                trial += 1;
                let sign = if trial % 2 == 0 { 1.0 } else { -1.0 };
                STAMP(state, &source(1.0 + sign * noise(trial)))
            })
        };
        // Every trial from 100 on would pass the check, but 150 settles.
        let late = |trial| if trial < 150 { 1e-5 } else { 0.0 };
        assert_eq!(run(Accept::Solved, late).unwrap().0[0], 1.0);
        // Only trials 120 to 129 pass the check.
        let once = |trial| if trial / 10 == 12 { 1e-5 } else { 1e-3 };
        assert!((run(Accept::Solved, once).unwrap().0[0] - 1.0).abs() < 2e-5);
        assert!(run(Accept::Settled, once).is_err());
        assert!(run(Accept::Solved, |_| 1e-3).is_err());
    }

    #[test]
    fn a_step_settles_to_the_rounding_of_a_coil_from_trial_101_on() {
        // The node moves by 0.2 uV in every trial. The branch adds terms of
        // `term` volts at 1 A, and four roundings of 1e9 V are 0.9 uV.
        let run = |accept: Accept, term: f64| {
            let circuit = parse_netlist("V1 a 0 1\nR1 a 0 1\n").unwrap();
            let mut dc = DCAnalysis::new();
            dc.newton.vntol = 1e-9;
            let mut trials = 0;
            let result = dc.solve_held(accept, &circuit, ElementState::default(), |state, _| {
                trials += 1;
                let mut mna = STAMP(state, &circuit)?;
                let v1 = mna.eq.register_branch_current("v1");
                mna.eq.add_rhs(v1, [1e-7, -1e-7][trials % 2]);
                let coil = mna.eq.register_branch_current("l1");
                mna.eq.add_matrix(coil, coil, term);
                mna.eq.add_rhs(coil, term);
                Ok(mna)
            });
            (result.map(|(nodes, _)| nodes[0]), trials)
        };
        // The voltage comes from the last solve, and is no average of two. The
        // check of trial 101 stamps the circuit once more.
        let (voltage, trials) = run(Accept::Solved, 1e9);
        assert_eq!((voltage.unwrap(), trials), (1.0 - 1e-7, 102));
        assert!(run(Accept::Settled, 1e9).0.is_err());
        // Without such terms, only the check of a solved trial can help.
        assert!(run(Accept::Solved, 1.0).1 >= 200);
    }

    #[test]
    fn coil_rounding_follows_the_branch_terms_up_to_a_microvolt() {
        // Row 0 is a node and rows 1 and 2 are the branches of two coils.
        let mut mna = MNAMatrix::new(1);
        for name in ["l1", "l2"] {
            mna.eq.register_branch_current(name);
        }
        mna.eq.add_matrix(0, 0, 1e9);
        mna.eq.add_matrix(1, 0, 1.0);
        mna.eq.add_matrix(1, 1, -1e6);
        mna.eq.add_matrix(1, 2, 2e6);
        let rounding = |currents: [f64; 2]| {
            coil_rounding(
                &mna,
                &DVector::from_vec(vec![1e9, currents[0], currents[1]]),
            )
        };
        assert_eq!(rounding([0.0, 0.0]), 0.0);
        assert_eq!(rounding([3.0, 1.0]), 4.0 * f64::EPSILON * 3e6);
        assert_eq!(rounding([1.0, -4.0]), 4.0 * f64::EPSILON * 8e6);
        assert_eq!(rounding([1e6, 0.0]), 1e-6);
    }

    #[test]
    fn a_trial_that_moves_by_3_mv_is_only_taken_if_no_other_search_helps() {
        let source = |volts: f64| parse_netlist(&format!("V1 a 0 {volts}\nR1 a 0 1\n")).unwrap();
        let noise = |trial: usize| {
            let size = 1e-5 + 1e-7 * trial as f64;
            [size, -size][trial % 2]
        };
        // The first checked trial has number 101. The steps ahead go `way(trial)`
        // volts from it. `rest` tells whether the start with all nodes at zero works.
        type Case = (fn(usize) -> f64, bool, Option<f64>);
        let cases: [Case; 6] = [
            (|_| 5e-4, false, Some(1. + noise(101))),
            (|_| 2e-3, false, Some(1. + noise(101))),
            (|_| 4e-3, false, None),
            // A trial that moves by less than 1 mV wins, although it comes later.
            (
                |trial| if trial < 110 { 2e-3 } else { 5e-4 },
                false,
                Some(1. + noise(110)),
            ),
            // The start at rest comes between the two limits.
            (|_| 5e-4, true, Some(1. + noise(101))),
            (|_| 2e-3, true, Some(1.)),
        ];
        for (i, (way, rest, expected)) in cases.into_iter().enumerate() {
            let (mut trial, mut ahead, mut at_rest) = (0, 0, false);
            let bias = continuation::recover(
                &DCAnalysis::new(),
                &source(1.),
                &ElementState::default(),
                &mut Progress::default(),
                |state, previous, drive| {
                    let has_nodes = !state.node_voltages.is_empty();
                    if previous.is_none() {
                        (trial, at_rest) = (0, has_nodes);
                    }
                    let volts = if at_rest && rest {
                        drive
                    } else if at_rest || !has_nodes {
                        (trial, ahead) = (trial + 1, 0);
                        1. + noise(trial)
                    } else {
                        // Only the check of a trial sets the node voltages.
                        ahead += 1;
                        1. + if ahead > 1 { way(trial) } else { 0. }
                    };
                    STAMP(state, &source(volts))
                },
            );
            let found = bias.map(|(nodes, _)| nodes[0]);
            assert_eq!(found.is_some(), expected.is_some(), "{i}");
            if let (Some(found), Some(expected)) = (found, expected) {
                assert!((found - expected).abs() < 1e-9, "{i}: {found}");
            }
        }
    }

    #[test]
    fn a_trial_with_a_limited_junction_is_not_solved() {
        // The source sets every node, so only the current is wrong.
        let circuit = parse_netlist("V1 a 0 5\nD1 a 0 D\n.model D D(IS=1f)\n").unwrap();
        let state = ElementState::default();
        let mut matrix = STAMP(&state, &circuit).unwrap();
        let trial = matrix.solve_dc().unwrap();
        let mut stamp = |state: &ElementState, _: Option<&DVector<f64>>| STAMP(state, &circuit);
        assert!(DCAnalysis::solved(
            Accept::Solved,
            &circuit,
            &matrix,
            &trial,
            &state,
            &mut stamp
        )
        .is_none());
    }

    #[test]
    fn descending_sweep_records_one_converged_current_per_retained_voltage() {
        let mut circuit = parse_netlist("Vdrive d 0 0.1\nD1 d 0 DM\n.model DM D(IS=1p)").unwrap();
        let mut currents = Vec::new();
        let result = DCSweepAnalysis::new()
            .sweep_step_recording(&mut circuit, "VDrive", 0.6, -0.3, -0.2, |state| {
                currents.push(state.branch_currents["vdrive"]);
                Ok(())
            })
            .unwrap();
        assert_eq!(result.source_values, [0.6, 0.4, 0.2, 0., -0.2]);
        assert_eq!(currents.len(), result.source_values.len());
        for ((&drive, row), current) in result
            .source_values
            .iter()
            .zip(&result.node_voltages)
            .zip(currents)
        {
            assert!((row[0] - drive).abs() < 1e-12);
            // The supply carries the opposite of the junction and shunt currents.
            let expected = -1e-12 * ((drive / VT).exp_m1() + drive);
            assert!((current - expected).abs() < 1e-10 * expected.abs() + 1e-17);
        }
        assert_eq!(circuit.elements()[0].get_value(), 0.1);
    }

    #[test]
    fn temperature_recording_uses_each_trial_and_restores_the_ambient() {
        let mut circuit = parse_netlist(THERMAL).unwrap();
        let mut currents = Vec::new();
        let result = DCSweepAnalysis::new()
            .sweep_step_recording(&mut circuit, "temp", 27., 77., 25., |state| {
                currents.push(state.branch_currents["v1"]);
                Ok(())
            })
            .unwrap();
        assert_eq!(result.source_values, [27., 52., 77.]);
        assert_eq!(currents.len(), 3);
        for (current, resistance) in currents.into_iter().zip([1000., 1250., 1500.]) {
            assert!((current + 2. / resistance + 2e-12).abs() < 1e-15);
        }
        assert_eq!(circuit.ambient_temperature_c(), Some(42.));
        assert_eq!(circuit.elements()[1].get_temperature(), 42.);
    }

    #[test]
    fn recording_error_stops_and_restores_every_kind_of_dc_target() {
        for target in ["V1", "R1", "TEMP"] {
            let mut circuit = parse_netlist(THERMAL).unwrap();
            let mut count = 0;
            let error = DCSweepAnalysis::new()
                .sweep_step_recording(&mut circuit, target, 3., 5., 1., |_| {
                    count += 1;
                    if count == 2 {
                        return Err(SpicError::Analysis("recording failed".into()));
                    }
                    Ok(())
                })
                .unwrap_err();
            assert!(matches!(error, SpicError::Analysis(reason) if reason == "recording failed"));
            assert_eq!(count, 2);
            assert_eq!(circuit.elements()[0].get_value(), 2.);
            assert_eq!(circuit.elements()[1].get_value(), 1000.);
            assert_eq!(circuit.ambient_temperature_c(), Some(42.));
            assert_eq!(circuit.elements()[1].get_temperature(), 42.);
        }
    }
}
