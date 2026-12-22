//! Bounded continuation to a bias that the ordinary Newton iteration
//! misses. Every stage solves a modified circuit from the device biases of
//! the last one. Only a solution of the original equations is returned.
use super::{
    Bias, Circuit, CurrentSource, DCAnalysis, DVector, ElementState, Iteration, MNAMatrix,
};
use crate::stamping::EquationSystem;
use crate::{Result, SpicError};
use std::fmt::Write;

const FIRST_SHUNT: f64 = 1e-2;
const LAST_SHUNT: f64 = 1e-12;
// Limits per method. A stage starts close to its solution, so a run that
// needs more iterations is better split.
const MAX_STAGES: usize = 60;
const STAGE_ITERATIONS: usize = 100;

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
}

pub(super) fn can_recover(error: &SpicError) -> bool {
    matches!(
        error,
        SpicError::ConvergenceFailed { .. } | SpicError::SingularMatrix | SpicError::Solver(_)
    )
}

/// `stamp` linearizes the circuit with its independent sources scaled by
/// the last argument. Hysteretic switches keep their states in `initial`.
pub(super) fn recover(
    analysis: &DCAnalysis,
    circuit: &Circuit,
    initial: &ElementState,
    progress: &mut Progress,
    mut stamp: impl FnMut(&ElementState, Option<&DVector<f64>>, f64) -> Result<MNAMatrix>,
) -> Option<Bias> {
    // Never bypass a deliberately reduced iteration budget.
    let limit = DCAnalysis::new().newton.max_iterations;
    if analysis.newton.max_iterations < limit {
        return None;
    }
    let mut solve = |seed: &ElementState, stage: Stage| {
        let original = stage.shunt == 0.0 && stage.drive == 1.0;
        let mut newton = DCAnalysis {
            newton: analysis.newton,
        };
        newton.newton.max_iterations = if original { limit } else { STAGE_ITERATIONS };
        log::debug!(
            "DC continuation with {:e} S shunts and drive {}",
            stage.shunt,
            stage.drive
        );
        // Plain Newton steps approach a nearby solution fastest and suit loops
        // with very high gain. Averaged ones can break a cycle of trials.
        [false, true].into_iter().find_map(|averaged| {
            let iteration = Iteration {
                released: None,
                averaged,
                watch: &mut |_, _| {},
            };
            newton
                .iterate(circuit, seed.clone(), iteration, |bias, previous| {
                    let mut matrix = stamp(bias, previous, stage.drive)?;
                    if stage.shunt != 0.0 {
                        for node in 0..circuit.node_count().saturating_sub(1) {
                            matrix.eq.add_matrix(node, node, stage.shunt);
                        }
                    }
                    Ok(matrix)
                })
                .ok()
        })
    };
    remove_shunts(initial, progress, &mut solve)
        .and_then(|seed| solve(&seed, ORIGINAL))
        .filter(|bias| !leans_on_shunts(circuit, &bias.0))
        .or_else(|| raise_sources(initial, progress, &mut solve))
        .filter(|bias| !leans_on_shunts(circuit, &bias.0))
}

/// Without a current path, the node shunts of 1 pS alone balance a current
/// source, at a voltage near I/GMIN. A long search that ends there has
/// found a broken circuit, not its operating point.
fn leans_on_shunts(circuit: &Circuit, nodes: &DVector<f64>) -> bool {
    let driven: f64 = circuit
        .elements()
        .iter()
        .filter_map(|e| e.as_any().downcast_ref::<CurrentSource>())
        .map(|i| i.value.abs())
        .sum();
    let shunted: f64 = nodes.iter().map(|v| EquationSystem::GMIN * v.abs()).sum();
    nodes.amax() > 1e3 && shunted > 0.01 * driven
}

fn remove_shunts(
    initial: &ElementState,
    progress: &mut Progress,
    solve: &mut impl FnMut(&ElementState, Stage) -> Option<Bias>,
) -> Option<ElementState> {
    let mut seed = initial.clone();
    let mut shunt = FIRST_SHUNT;
    let mut ratio: f64 = 0.1;
    for _ in 0..MAX_STAGES {
        let solved = solve(&seed, Stage { shunt, drive: 1.0 });
        match (solved, progress.shunt) {
            (Some((_, state)), _) => {
                seed = state;
                progress.shunt = Some(shunt);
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
                ratio = ratio.sqrt();
                if ratio > 0.95 {
                    return None;
                }
                shunt = solved * ratio;
            }
        }
    }
    None
}

fn raise_sources(
    initial: &ElementState,
    progress: &mut Progress,
    solve: &mut impl FnMut(&ElementState, Stage) -> Option<Bias>,
) -> Option<Bias> {
    let mut seed = initial.clone();
    let mut drive = 0.0;
    let mut step: f64 = 0.1;
    for _ in 0..MAX_STAGES {
        let solved = solve(&seed, Stage { shunt: 0.0, drive });
        match (solved, progress.drive) {
            (Some(bias), _) if drive == 1.0 => return Some(bias),
            (Some((_, state)), previous) => {
                seed = state;
                progress.drive = Some(drive);
                if previous.is_some() {
                    step = (step * 1.5).min(0.25);
                }
                drive = (drive + step).min(1.0);
            }
            (None, None) => return None,
            (None, Some(solved)) => {
                step *= 0.25;
                if step < 1e-4 {
                    return None;
                }
                drive = solved + step;
            }
        }
    }
    None
}

/// Explain why the DC operating point of a circuit cannot be found.
///
/// Call after [`crate::SpicError::ConvergenceFailed`]. The report repeats the
/// solve and names the node voltage with the largest change in its last Newton
/// iteration, the elements at that node and how far each recovery method
/// got. It returns `None` if the circuit has an operating point, or fails
/// for another reason, such as a transient step.
pub fn convergence_failure(circuit: &Circuit) -> Option<String> {
    let analysis = DCAnalysis::new();
    if !matches!(
        analysis.operating_point_state(circuit),
        Err(SpicError::ConvergenceFailed { .. })
    ) {
        return None;
    }
    let mut worst = (0, 0.0);
    let initial = ElementState::new();
    let iteration = Iteration {
        released: None,
        averaged: true,
        watch: &mut |solution, previous| {
            let change = |i: usize| previous.map_or(0.0, |p| (solution[i] - p[i]).abs());
            worst = (0..solution.len())
                .map(|i| (i, change(i)))
                .fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        },
    };
    let _ = analysis.iterate(circuit, initial.clone(), iteration, |bias, _| {
        Ok(MNAMatrix::stamp_operating_point(circuit, bias))
    });
    let mut progress = Progress::default();
    recover(
        &analysis,
        circuit,
        &initial,
        &mut progress,
        |bias, _, drive| Ok(super::stamp_driven(circuit, bias, drive)),
    );

    let node = worst.0 + 1;
    let mut text = format!(
        "V({}) still changed by {:.3e} V in iteration {}",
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
    match progress.shunt {
        Some(g) => write!(text, ". Shunt stepping converged down to {g:.1e} S"),
        None => write!(text, ". Shunt stepping found no first solution"),
    }
    .ok()?;
    match progress.drive {
        Some(drive) => write!(
            text,
            ", source stepping up to {:.1}% of the drive",
            100.0 * drive
        ),
        None => write!(text, ", source stepping found none without drive"),
    }
    .ok()?;
    Some(text)
}
