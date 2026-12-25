//! Bounded continuation to a bias that the ordinary Newton iteration
//! misses. Every stage solves a modified circuit from the device biases of
//! the last one. Only a solution of the original equations is returned, at
//! worst a trial that rounding keeps moving and that Newton steps stay near.
use super::{
    set_node_bias, Accept, Bias, Circuit, DCAnalysis, DVector, ElementState, HashMap, Iteration,
    MNAMatrix, VoltageSource, UNSETTLED,
};
use crate::circuit::{elements::uses_nonlinear_bias, Latches};
use crate::solver::mna::silence;
use crate::stamping::EquationSystem;
use crate::{Result, SpicError};
use std::fmt::Write;

const FIRST_SHUNT: f64 = 1e-2;
const LAST_SHUNT: f64 = 1e-12;
// Limits per method. A stage starts close to its solution, so a run that
// needs more iterations is better split.
const MAX_STAGES: usize = 60;
const STAGE_ITERATIONS: usize = 100;
// A node this far beyond all supplies must not depend on the node shunts.
const HEADROOM: f64 = 1e3;

/// The circuit of one stage: a conductance from every node to ground and
/// the fraction of the independent sources.
#[derive(Clone, Copy)]
struct Stage {
    shunt: f64,
    drive: f64,
}

const ORIGINAL: Stage = Stage {
    shunt: 0.0,
    drive: 1.0,
};

/// Closest solved stage of each method, for a failure report.
#[derive(Clone, Copy, Default)]
pub(super) struct Progress {
    shunt: Option<f64>,
    drive: Option<f64>,
    refused: Option<(usize, f64)>,
    /// The search was repeated for the switch states of a solved bias.
    switched: bool,
    /// What the switches did after a solved bias of the last search.
    unsettled: Option<&'static str>,
}

/// Tell whether a search can help. In a chain of amplifiers that all start in
/// their active region, the gains multiply until not even the first matrix can
/// be solved. Without a device that depends on its bias, no other start helps.
pub(super) fn can_recover(error: &SpicError, circuit: &Circuit, advanced: bool) -> bool {
    let mut elements = circuit.elements().iter();
    matches!(
        error,
        SpicError::ConvergenceFailed { .. } | SpicError::SingularMatrix | SpicError::Solver(_)
    ) && (advanced || elements.any(|e| uses_nonlinear_bias(e.as_ref())))
}

/// `stamp` linearizes the circuit with its independent sources scaled by
/// the last argument. Hysteretic switches keep their states in `initial`
/// during a search. They settle before a bias is returned. If the circuit
/// has no ordinary solution in the states they move to, search once more there.
pub(super) fn recover(
    analysis: &DCAnalysis,
    circuit: &Circuit,
    initial: &ElementState,
    progress: &mut Progress,
    stamp: impl FnMut(&ElementState, Option<&DVector<f64>>, f64) -> Result<MNAMatrix>,
) -> Option<Bias> {
    // Never bypass a deliberately reduced iteration budget.
    let limit = DCAnalysis::new().newton.max_iterations;
    if analysis.newton.max_iterations < limit {
        return None;
    }
    let mut search = Search {
        analysis,
        circuit,
        initial: initial.clone(),
        progress,
        limit,
        unsettled: None,
        stamp,
    };
    search.run().or_else(|| {
        let mut switched = initial.clone();
        switched.switch_latches = search.unsettled.take()?;
        *search.progress = Progress {
            switched: true,
            refused: search.progress.refused,
            ..Progress::default()
        };
        search.initial = switched;
        search.run()
    })
}

struct Search<'a, F> {
    analysis: &'a DCAnalysis,
    circuit: &'a Circuit,
    initial: ElementState,
    progress: &'a mut Progress,
    limit: usize,
    /// Switch states in which a solved bias did not settle.
    unsettled: Option<HashMap<usize, bool>>,
    stamp: F,
}

impl<F> Search<'_, F>
where
    F: FnMut(&ElementState, Option<&DVector<f64>>, f64) -> Result<MNAMatrix>,
{
    fn run(&mut self) -> Option<Bias> {
        self.remove_shunts()
            .and_then(|seed| self.solve(&seed, ORIGINAL))
            .and_then(|bias| self.accept(bias))
            .or_else(|| {
                let bias = self.raise_sources(self.initial.clone())?;
                self.accept(bias)
            })
            .or_else(|| {
                let bias = self.solve_despite_rounding()?;
                self.accept(bias)
            })
            .or_else(|| {
                let bias = self.raise_sources(self.at_rest())?;
                self.accept(bias)
            })
            .or_else(|| {
                let seed = self.without_behavioral_sources()?;
                let bias = self.solve(&seed, ORIGINAL)?;
                self.accept(bias)
            })
    }

    /// Rounding can move a node that only leakage holds in every trial, so
    /// that no stage settles. Repeat the ordinary solve and take a trial close
    /// to the solution.
    fn solve_despite_rounding(&mut self) -> Option<Bias> {
        let (initial, stamp) = (self.initial.clone(), &mut self.stamp);
        self.analysis
            .solve_held(Accept::Exact, self.circuit, initial, |bias, previous| {
                stamp(bias, previous, 1.0)
            })
            .ok()
    }

    fn solve(&mut self, seed: &ElementState, stage: Stage) -> Option<Bias> {
        let original = stage.shunt == 0.0 && stage.drive == 1.0;
        let mut newton = DCAnalysis {
            newton: self.analysis.newton,
        };
        newton.newton.max_iterations = if original {
            self.limit
        } else {
            STAGE_ITERATIONS
        };
        log::debug!(
            "DC continuation with {:e} S shunts and drive {}",
            stage.shunt,
            stage.drive
        );
        // Plain Newton steps approach a nearby solution fastest and suit loops
        // with very high gain. Averaged ones can break a cycle of trials.
        [false, true].into_iter().find_map(|averaged| {
            let iteration = Iteration {
                accept: Accept::Settled,
                released: None,
                averaged,
                watch: &mut |_, _| {},
            };
            newton
                .iterate(self.circuit, seed.clone(), iteration, |bias, previous| {
                    let mut matrix = (self.stamp)(bias, previous, stage.drive)?;
                    if stage.shunt != 0.0 {
                        add_shunts(&mut matrix, self.circuit, stage.shunt);
                    }
                    Ok(matrix)
                })
                .ok()
        })
    }

    fn accept(&mut self, bias: Bias) -> Option<Bias> {
        let stamp = &mut self.stamp;
        let mut latches = HashMap::new();
        // A switch that opens here can leave a node without a current path.
        let settled = self
            .analysis
            .settle_latches(self.circuit, bias, |bias, previous| {
                latches.clone_from(&bias.switch_latches);
                stamp(bias, previous, 1.0)
            });
        let bias = match settled {
            Ok(bias) => bias,
            Err(error) => {
                self.unsettled = Some(latches);
                let cycle = matches!(&error, SpicError::Solver(text) if text == UNSETTLED);
                self.progress.unsettled = Some(if cycle {
                    "do not settle at a solved bias"
                } else {
                    "moved from a solved bias to states in which the ordinary solve failed"
                });
                return None;
            }
        };
        let refused = self.shunt_dependence(&bias);
        self.progress.refused = refused.or(self.progress.refused);
        refused.is_none().then_some(bias)
    }

    /// Without a current path, the node shunts of 1 pS alone balance a
    /// current source, at a voltage near I/GMIN. That bias depends on a
    /// conductance outside the netlist: doubling it halves the voltage.
    /// Return the farthest node that would move by more than 1%.
    fn shunt_dependence(&mut self, (nodes, state): &Bias) -> Option<(usize, f64)> {
        let limit = supply_limit(self.circuit, nodes);
        if nodes.amax() <= limit {
            return None;
        }
        let moved = (self.stamp)(state, Some(nodes), 1.0)
            .and_then(|mut matrix| {
                add_shunts(&mut matrix, self.circuit, EquationSystem::GMIN);
                let solution = matrix.solve_dc()?;
                Ok(matrix.node_solution(&solution))
            })
            .ok();
        let steady = |i: usize, v: f64| {
            moved
                .as_ref()
                .is_some_and(|m| (m[i] - v).abs() <= 0.01 * v.abs())
        };
        nodes
            .iter()
            .copied()
            .enumerate()
            .filter(|&(i, v)| v.abs() > limit && !steady(i, v))
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(i, v)| (i + 1, v))
    }

    fn remove_shunts(&mut self) -> Option<ElementState> {
        let mut seed = self.initial.clone();
        let mut shunt = FIRST_SHUNT;
        let mut ratio: f64 = 0.1;
        for _ in 0..MAX_STAGES {
            let solved = self.solve(&seed, Stage { shunt, drive: 1.0 });
            match (solved, self.progress.shunt) {
                (Some((_, state)), _) => {
                    seed = state;
                    self.progress.shunt = Some(shunt);
                    if shunt <= LAST_SHUNT {
                        return Some(seed);
                    }
                    ratio = ratio.powf(1.5).max(0.1);
                    shunt = (shunt * ratio).max(LAST_SHUNT);
                }
                // The first shunt may still be too small.
                (None, None) if shunt < 1.0 => shunt *= 10.0,
                (None, None) => return None,
                (None, Some(solved)) => {
                    // The last stage may be closer than the ratio asks for.
                    ratio = (shunt / solved).sqrt();
                    if ratio > 0.95 {
                        return None;
                    }
                    shunt = solved * ratio;
                }
            }
        }
        None
    }

    /// The initial state with all nodes at zero, which solves most circuits
    /// without drive. No transistor amplifies there, unlike at the usual start.
    fn at_rest(&self) -> ElementState {
        let nodes = DVector::zeros(self.circuit.node_count().saturating_sub(1));
        let mut state = self.initial.clone();
        set_node_bias(&mut state, &nodes);
        DCAnalysis::update_device_state(self.circuit, &nodes, &mut state);
        state
    }

    /// The nodes that the other elements give while the nonlinear behavioral
    /// sources contribute nothing. All searches above meet an amplifier with
    /// feedback between its limits first, where no solution may be left.
    fn without_behavioral_sources(&mut self) -> Option<ElementState> {
        let mut state = self.initial.clone();
        if !silence(self.circuit, &mut state) {
            return None;
        }
        let mut matrix = (self.stamp)(&state, None, 1.0).ok()?;
        let full = matrix.solve_dc().ok()?;
        let nodes = matrix.node_solution(&full);
        state.behavioral_points.clear();
        state.branch_currents = matrix.branch_current_solution(&full);
        set_node_bias(&mut state, &nodes);
        DCAnalysis::update_device_state(self.circuit, &nodes, &mut state);
        Some(state)
    }

    fn raise_sources(&mut self, mut seed: ElementState) -> Option<Bias> {
        let mut reached = None;
        let mut drive = 0.0;
        let mut step: f64 = 0.1;
        for _ in 0..MAX_STAGES {
            let solved = self.solve(&seed, Stage { shunt: 0.0, drive });
            match (solved, reached) {
                (Some((nodes, state)), previous) => {
                    reached = Some(drive);
                    if self.progress.drive.is_none_or(|best| drive > best) {
                        self.progress.drive = reached;
                    }
                    if drive == 1.0 {
                        return Some((nodes, state));
                    }
                    seed = state;
                    if previous.is_some() {
                        step = (step * 1.5).min(0.25);
                    }
                    drive = (drive + step).min(1.0);
                }
                (None, None) => return None,
                (None, Some(solved)) => {
                    // Full drive may be closer than the step asks for.
                    step = 0.25 * (drive - solved);
                    if step < 1e-4 {
                        return None;
                    }
                    drive = solved + step;
                }
            }
        }
        None
    }
}

/// A node beyond this voltage may depend on the node shunts.
pub(super) fn supply_limit(circuit: &Circuit, nodes: &DVector<f64>) -> f64 {
    let voltage = |node: usize| if node == 0 { 0.0 } else { nodes[node - 1] };
    let supplied: f64 = circuit
        .elements()
        .iter()
        .filter_map(|e| (e.as_ref() as &dyn std::any::Any).downcast_ref::<VoltageSource>())
        .map(|v| (voltage(v.node_p) - voltage(v.node_n)).abs())
        .sum();
    HEADROOM + supplied
}

fn add_shunts(matrix: &mut MNAMatrix, circuit: &Circuit, conductance: f64) {
    for node in 0..circuit.node_count().saturating_sub(1) {
        matrix.eq.add_matrix(node, node, conductance);
    }
}

/// Explain why the DC operating point of a circuit cannot be found.
///
/// Call after [`crate::SpicError::ConvergenceFailed`]. The report repeats the
/// solve at the present element values, so after a failed sweep or trial it
/// describes the nominal circuit. It names the node voltage with the largest
/// change in the last iteration of the ordinary solve that failed, the elements
/// at that node and how far shunt and source stepping got. It also names a node whose voltage was
/// refused because only the node shunts carry its current. The result is
/// `None` if this circuit has an operating point, or fails for another reason.
pub fn convergence_failure(circuit: &Circuit) -> Option<String> {
    let analysis = DCAnalysis::new();
    let mut progress = Progress::default();
    if !matches!(
        analysis.operating_point_traced(circuit, &HashMap::new(), &mut progress),
        Err(SpicError::ConvergenceFailed { .. })
    ) {
        return None;
    }
    let mut worst = (0, 0.0);
    let latches = Latches::of(circuit);
    let mut state = ElementState::new();
    let mut visited = Vec::new();
    loop {
        let iteration = Iteration {
            accept: Accept::Settled,
            released: None,
            averaged: true,
            watch: &mut |solution, previous| {
                let change = |i: usize| previous.map_or(0.0, |p| (solution[i] - p[i]).abs());
                worst = (0..solution.len())
                    .map(|i| (i, change(i)))
                    .fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
            },
        };
        let solved = analysis.iterate(circuit, state, iteration, |bias, _| {
            Ok(MNAMatrix::stamp_operating_point(circuit, bias))
        });
        let Ok((_, next)) = solved else { break };
        // This run converged, so a later one failed: after switches with
        // hysteresis followed this bias.
        state = next;
        let states = latches.next(&state);
        if states == latches.held(&state) || visited.contains(&states) {
            return None;
        }
        latches.set(&mut state, &states);
        visited.push(states);
    }

    let node = worst.0 + 1;
    let mut text = format!(
        "At the nominal DC values, V({}) still changed by {:.3e} V in iteration {}",
        circuit.node_name(node)?,
        worst.1,
        analysis.newton.max_iterations
    );
    let connected: Vec<_> = circuit
        .elements()
        .iter()
        .filter(|e| e.get_nodes().contains(&node))
        .map(|e| e.get_name())
        .collect();
    let shown = connected.len().min(8);
    write!(
        text,
        ". Connected elements: {}",
        connected[..shown].join(", ")
    )
    .ok()?;
    if shown < connected.len() {
        write!(text, " and {} more", connected.len() - shown).ok()?;
    }
    if progress.switched {
        text.push_str(". The searches failed after switches with hysteresis changed state");
    }
    match progress.shunt {
        Some(g) => write!(text, ". Shunt stepping converged down to {g:.1e} S"),
        None => write!(text, ". Shunt stepping found no first solution"),
    }
    .ok()?;
    match progress.drive {
        Some(drive) => write!(
            text,
            ", source stepping up to {:.1}% of the drive",
            // Only the full drive may show as 100%.
            (1000.0 * drive).floor() / 10.0
        ),
        None => write!(text, ", source stepping found none without drive"),
    }
    .ok()?;
    if let Some(outcome) = progress.unsettled {
        write!(text, ". Switches with hysteresis {outcome}").ok()?;
    }
    if let Some((node, voltage)) = progress.refused {
        write!(
            text,
            ". A solution with V({}) = {voltage:.1e} V was refused because it depends on the \
             1 pS node shunts. Check for a missing current path",
            circuit.node_name(node)?
        )
        .ok()?;
    }
    Some(text)
}
