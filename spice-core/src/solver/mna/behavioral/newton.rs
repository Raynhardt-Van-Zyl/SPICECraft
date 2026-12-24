//! Newton iteration of nonlinear behavioral sources.
//!
//! Each source is replaced by its tangent at a trial point, which holds one
//! value per circuit quantity in its expression. A large step can leave the
//! domain of the expression or raise an exponential beyond the number range.
//! The trial point then moves only part of the way.
use super::{BehavioralSource, CircuitNames, SourceKind};
use crate::{
    circuit::{Circuit, Element, ElementState},
    expression::{
        affine::{is_nonlinear, needs_newton, AffineExpression, CircuitReference},
        tangent::{Fault, Nonlinear, Tangent},
    },
    stamping::EquationSystem,
    SpicError,
};
use nalgebra::DVector;
use std::collections::BTreeMap;

/// Slope of a trial where the expression has an infinite one, as `sqrt(0)`.
const STEEPEST: f64 = 1e6;
/// Largest distance between a tangent and the expression at the solution.
const RELATIVE_ERROR: f64 = 1e-9;
/// The same distance in amperes for a current near zero. It moves a node
/// that has only the 1 pS shunt by 1 mV.
const CURRENT_ERROR: f64 = 1e-15;
/// Rounding of a linear solve, relative to the quantity and to the largest one.
const ROUNDING: (f64, f64) = (1e-12, 1e-14);
/// Rounding of a quantity in the equations, relative to its value.
const RESOLUTION: f64 = 8.0 * f64::EPSILON;
/// Trials without a value and without progress before a run gives up.
const STALLED_TRIALS: usize = 5;
/// Distances in volts or amperes at which a stalled source looks for a value.
const NEARBY: [f64; 4] = [1e-3, -1e-3, 1.0, -1.0];

fn trial_slope(slope: f64) -> f64 {
    if slope.is_nan() {
        0.0
    } else {
        // Large finite slopes stay exact.
        if slope.is_infinite() {
            STEEPEST.copysign(slope)
        } else {
            slope
        }
    }
}

/// The point at which a source is linearized. A state without one, as at the
/// start, has the node voltages and branch currents or zero.
fn trial_point(
    model: &Nonlinear<'_>,
    names: &CircuitNames<'_>,
    id: usize,
    state: &ElementState,
) -> Vec<f64> {
    if let Some(point) = state.behavioral_points.get(&id) {
        if point.len() == model.references.len() {
            return point.clone();
        }
    }
    let value = |reference: &CircuitReference<'_>| match reference {
        CircuitReference::Voltage(name) => {
            let column = names.node_column(name).ok().flatten()?;
            state.node_voltages.get(&(column + 1)).copied()
        }
        CircuitReference::Current(name) => state
            .branch_currents
            .get(&name.to_ascii_lowercase())
            .copied(),
    };
    let point = model.references.iter().map(value);
    point.map(Option::unwrap_or_default).collect()
}

/// Linearize at the trial point of `state`. A Newton trial without a value
/// contributes nothing. It never counts as a solution.
pub(super) fn tangent_line<'a>(
    source: &BehavioralSource<'a>,
    time: f64,
    names: &CircuitNames<'_>,
    (id, state): (usize, &ElementState),
    is_trial: bool,
) -> Result<AffineExpression<'a>, String> {
    let model = Nonlinear::new(source.expression, source.params, time);
    let point = trial_point(&model, names, id, state);
    let is_silent = state.behavioral_points.get(&id).is_some_and(Vec::is_empty);
    let mut line = AffineExpression {
        constant: 0.0,
        coefficients: BTreeMap::new(),
        references: model.references.iter().copied().collect(),
    };
    if is_silent && !point.is_empty() {
        return Ok(line);
    }
    let tangent = match model.at(&point) {
        Ok(tangent) => tangent,
        Err(Fault::Domain(_)) if is_trial => return Ok(line),
        Err(fault) => return Err(fault.to_string()),
    };
    if !is_trial && !has_slopes(&tangent) {
        return Err("the expression has an infinite slope at the operating point".into());
    }
    line.constant = tangent.value;
    for ((&reference, &x), slope) in model.references.iter().zip(&point).zip(tangent.slopes) {
        let slope = trial_slope(slope);
        line.constant -= slope * x;
        if slope != 0.0 {
            line.coefficients.insert(reference, slope);
        }
    }
    Ok(line)
}

fn has_slopes(tangent: &Tangent) -> bool {
    tangent.slopes.iter().all(|slope| slope.is_finite())
}

/// Whether this is a behavioral source with a nonlinear expression.
pub(crate) fn is_nonlinear_source(element: &dyn Element) -> bool {
    BehavioralSource::read(element)
        .is_some_and(|source| is_nonlinear(source.expression, source.params))
}

/// Refuse a small-signal analysis where a source has no finite slope.
pub(crate) fn require_slopes(circuit: &Circuit, state: &ElementState) -> crate::Result<()> {
    let names = CircuitNames::new(circuit);
    for (id, element) in circuit.elements().iter().enumerate() {
        let Some(source) = BehavioralSource::read(element.as_ref()) else {
            continue;
        };
        if is_nonlinear(source.expression, source.params) {
            tangent_line(&source, 0.0, &names, (id, state), false)
                .map_err(|error| SpicError::Analysis(source.error(error)))?;
        }
    }
    Ok(())
}

/// Sources that need more than one linear solve.
fn newton_sources(circuit: &Circuit) -> impl Iterator<Item = (usize, BehavioralSource<'_>)> {
    circuit
        .elements()
        .iter()
        .enumerate()
        .filter_map(|(id, element)| Some((id, BehavioralSource::read(element.as_ref())?)))
        .filter(|(_, source)| needs_newton(source.expression, source.params))
}

/// Let the nonlinear sources contribute nothing to the next equations, like a
/// source without a value. Tell whether there is one.
pub(crate) fn silence(circuit: &Circuit, state: &mut ElementState) -> bool {
    for (id, _) in newton_sources(circuit) {
        state.behavioral_points.insert(id, Vec::new());
    }
    !state.behavioral_points.is_empty()
}

struct Tracked<'a> {
    id: usize,
    name: &'a str,
    model: Nonlinear<'a>,
    /// Unknown of each reference. Ground has none.
    columns: Vec<Option<usize>>,
    is_voltage: bool,
    /// The last solution at which the expression had no value.
    fault: Option<(Vec<f64>, String)>,
    stalled: usize,
}

/// The trial points of one Newton run.
pub(crate) struct TrialPoints<'a> {
    sources: Vec<Tracked<'a>>,
    names: Option<CircuitNames<'a>>,
}

/// What the trial points did after a linear solve.
#[derive(Clone, Copy)]
pub(crate) struct Moved {
    /// Every tangent predicted the value of its expression at the solution.
    pub(crate) settled: bool,
    /// A source stopped before the solution.
    pub(crate) limited: bool,
}

impl<'a> TrialPoints<'a> {
    /// `equations` must have every branch of the circuit already.
    pub(crate) fn new(circuit: &'a Circuit, equations: &EquationSystem, time: f64) -> Self {
        let mut names = None;
        let sources = newton_sources(circuit)
            .map(|(id, source)| {
                let names = names.get_or_insert_with(|| CircuitNames::new(circuit));
                let model = Nonlinear::new(source.expression, source.params, time);
                let columns = model.references.iter().map(|reference| match reference {
                    CircuitReference::Voltage(name) => names.node_column(name).ok().flatten(),
                    CircuitReference::Current(name) => equations.branch_current_index(name),
                });
                Tracked {
                    id,
                    name: source.name,
                    columns: columns.collect(),
                    model,
                    is_voltage: matches!(source.kind, SourceKind::Voltage { .. }),
                    fault: None,
                    stalled: 0,
                }
            })
            .collect();
        Self { sources, names }
    }

    /// Move every trial point to this solution, or halfway if `averaged`.
    pub(crate) fn follow(
        &mut self,
        solution: &DVector<f64>,
        averaged: bool,
        voltage_error: f64,
        state: &mut ElementState,
    ) -> Moved {
        let mut moved = Moved {
            settled: true,
            limited: false,
        };
        let Some(names) = &self.names else {
            return moved;
        };
        let largest = solution.amax();
        let mut others_limited = false;
        for source in &mut self.sources {
            let old = trial_point(&source.model, names, source.id, state);
            let solved = source.read(solution);
            let before = source.model.at(&old).ok();
            let after = source.model.at(&solved);
            // Rounding can move a quantity across its threshold in every trial.
            // Both sides are right there, so keep the one from before.
            if let (Some(before), Ok(after)) = (&before, &after) {
                if before.conditions != after.conditions && rounded(&old, &solved, largest) {
                    source.record(solved, None);
                    state.behavioral_points.insert(source.id, old);
                    continue;
                }
            }
            let mut target = solved.clone();
            if averaged && before.is_some() {
                for (value, &old) in target.iter_mut().zip(&old) {
                    *value = f64::midpoint(old, *value);
                }
            }
            let next = match &before {
                Some(before) => source.limit((&old, before), &target),
                None => source.beside(&solved).unwrap_or_else(|| target.clone()),
            };
            moved.limited |= next != target;
            moved.settled &= next == solved
                && before
                    .zip(after.as_ref().ok())
                    .is_some_and(|(before, after)| {
                        let floor = source.floor(voltage_error);
                        predicts(&before, after, (&old, &solved), floor)
                    });
            others_limited |= next != target && after.is_ok();
            source.record(solved, after.err());
            state.behavioral_points.insert(source.id, next);
        }
        if others_limited {
            // The solution can rest while an exponential still climbs.
            for source in &mut self.sources {
                source.stalled = 0;
            }
        }
        moved
    }

    /// Whether every expression has the value at this solution that its tangent
    /// gave to the equations. A small Newton step does not show this at a corner
    /// such as `abs(0)`, at a double root or beside an infinite slope.
    /// `state` still holds the points of the tangents.
    pub(crate) fn agree(
        &self,
        solution: &DVector<f64>,
        voltage_error: f64,
        state: &ElementState,
    ) -> bool {
        self.names.as_ref().is_none_or(|names| {
            self.sources.iter().all(|source| {
                let old = trial_point(&source.model, names, source.id, state);
                let solved = source.read(solution);
                let tangents = source
                    .model
                    .at(&old)
                    .ok()
                    .zip(source.model.at(&solved).ok());
                tangents.is_some_and(|(before, after)| {
                    let floor = source.floor(voltage_error);
                    predicts(&before, &after, (&old, &solved), floor)
                })
            })
        })
    }

    /// Put every trial point on this solution, unless one has no value there.
    pub(crate) fn place(&self, solution: &DVector<f64>, state: &mut ElementState) -> bool {
        self.sources.iter().all(|source| {
            let point = source.read(solution);
            let valid = source.model.at(&point).is_ok();
            state.behavioral_points.insert(source.id, point);
            valid
        })
    }

    /// The source that has no value at the solution to which the run settles.
    pub(crate) fn dead_end(&self) -> Option<SpicError> {
        self.sources
            .iter()
            .filter(|source| source.stalled >= STALLED_TRIALS)
            .find_map(|source| {
                let (_, reason) = source.fault.as_ref()?;
                Some(SpicError::Solver(format!(
                    "behavioral source '{}': {reason}",
                    source.name
                )))
            })
    }
}

/// Whether two points differ by no more than the rounding of a linear solve.
fn rounded(old: &[f64], new: &[f64], largest: f64) -> bool {
    old.iter()
        .zip(new)
        .all(|(a, b)| (a - b).abs() <= ROUNDING.0 * a.abs() + ROUNDING.1 * largest)
}

fn repeated(last: &[f64], solved: &[f64]) -> bool {
    last.iter()
        .zip(solved)
        .all(|(a, b)| (a - b).abs() <= RELATIVE_ERROR * (a.abs() + b.abs()))
}

/// Whether the tangent at the old point gives the value at the new one. After
/// a jump of the expression two equal solutions do not show this.
fn predicts(before: &Tangent, after: &Tangent, points: (&[f64], &[f64]), floor: f64) -> bool {
    let mut predicted = before.value;
    let mut error = RELATIVE_ERROR * (before.value.abs() + after.value.abs()) + floor;
    for ((&old, &new), &slope) in points.0.iter().zip(points.1).zip(&before.slopes) {
        let slope = trial_slope(slope);
        predicted += slope * (new - old);
        // The linear solve can round each quantity. A steep source turns this
        // into a large error, but it must not hide more than that.
        error += slope.abs() * RESOLUTION * (new.abs() + old.abs());
    }
    (predicted - after.value).abs() <= error
}

impl Tracked<'_> {
    fn read(&self, solution: &DVector<f64>) -> Vec<f64> {
        let value = |column: &Option<usize>| column.map_or(0.0, |column| solution[column]);
        self.columns.iter().map(value).collect()
    }

    /// The error of a value near zero.
    fn floor(&self, voltage_error: f64) -> f64 {
        if self.is_voltage {
            voltage_error
        } else {
            CURRENT_ERROR
        }
    }

    fn record(&mut self, solved: Vec<f64>, fault: Option<Fault>) {
        let same = self
            .fault
            .as_ref()
            .is_some_and(|(last, _)| repeated(last, &solved));
        self.stalled = if same && fault.is_some() {
            self.stalled + 1
        } else {
            0
        };
        self.fault = fault.map(|fault| (solved, fault.to_string()));
    }

    /// A point with a value next to `solved`, if the last solution was already
    /// here and had none. A source without a value contributes nothing, so
    /// `V(o)/2+1/V(o)` at its own output `o` would keep the node at zero.
    fn beside(&self, solved: &[f64]) -> Option<Vec<f64>> {
        let (last, _) = self.fault.as_ref()?;
        if !repeated(last, solved) || self.model.at(solved).is_ok() {
            return None;
        }
        NEARBY.iter().find_map(|distance| {
            (0..solved.len()).find_map(|index| {
                let mut point = solved.to_vec();
                point[index] += distance;
                self.model.at(&point).is_ok().then_some(point)
            })
        })
    }

    /// Stop before a point without a value. An exponential also grows by a
    /// logarithm at most, as at a junction, or the next steps return slowly.
    fn limit(&self, (old, before): (&[f64], &Tangent), target: &[f64]) -> Vec<f64> {
        const HARMLESS_RISE: f64 = 2.0;
        let mut fraction = 1.0;
        let mut bounds: Option<Vec<f64>> = None;
        for _ in 0..64 {
            let trial: Vec<f64> = if fraction == 1.0 {
                target.to_vec()
            } else {
                let step = |(&a, &b): (&f64, &f64)| a + fraction * (b - a);
                old.iter().zip(target).map(step).collect()
            };
            let tangent = match self.model.at(&trial) {
                Ok(tangent) => tangent,
                Err(Fault::Domain(_)) => {
                    fraction *= 0.5;
                    continue;
                }
                // The next stamp reports it.
                Err(Fault::Invalid(_)) => return target.to_vec(),
            };
            // Another branch of a condition has other exponentials.
            if tangent.exponents.len() != before.exponents.len() {
                return trial;
            }
            if let Some(bounds) = &bounds {
                if tangent.exponents.iter().zip(bounds).all(|(a, b)| a <= b) {
                    return trial;
                }
                fraction *= 0.5;
                continue;
            }
            let mut allowed: f64 = 1.0;
            let limits = before.exponents.iter().zip(&tangent.exponents);
            let limits = limits.map(|(&old, &new)| {
                let start = old.max(0.0);
                let rise = new - start;
                if rise <= HARMLESS_RISE {
                    return f64::INFINITY;
                }
                allowed = allowed.min((start + rise.ln_1p() - old) / (new - old));
                // The fraction is exact only for a linear argument.
                start + 2.0 * rise.ln_1p()
            });
            bounds = Some(limits.collect());
            if allowed == 1.0 {
                return trial;
            }
            fraction *= allowed;
        }
        old.to_vec()
    }
}

/// Finds jumps of an expression between two accepted transient samples.
pub(crate) struct JumpDetector<'a> {
    id: usize,
    model: Nonlinear<'a>,
}

impl<'a> JumpDetector<'a> {
    pub(crate) fn all(circuit: &'a Circuit) -> Vec<Self> {
        newton_sources(circuit)
            .map(|(id, source)| Self {
                id,
                model: Nonlinear::new(source.expression, source.params, 0.0),
            })
            .collect()
    }

    /// Follow the straight line between two samples. A condition that changes
    /// where the value stays continuous, as in `V(a) > 0 ? V(a) : 0`, needs no
    /// sample of its own.
    pub(crate) fn jumps(
        &mut self,
        (from_time, from): (f64, &ElementState),
        (to_time, to): (f64, &ElementState),
    ) -> bool {
        const CONDITIONS: usize = 8;
        let (Some(a), Some(b)) = (
            from.behavioral_points.get(&self.id),
            to.behavioral_points.get(&self.id),
        ) else {
            return false;
        };
        let mut sample = |fraction: f64| {
            let step = |(&a, &b): (&f64, &f64)| {
                if fraction == 1.0 {
                    b
                } else {
                    a + fraction * (b - a)
                }
            };
            let point: Vec<f64> = a.iter().zip(b).map(step).collect();
            self.model.set_time(step((&from_time, &to_time)));
            self.model.at(&point)
        };
        let (Ok(mut before), Ok(end)) = (sample(0.0), sample(1.0)) else {
            return false;
        };
        let mut low = 0.0;
        for _ in 0..CONDITIONS {
            if before.conditions == end.conditions {
                return false;
            }
            let mut high = 1.0;
            loop {
                let middle = f64::midpoint(low, high);
                if middle <= low || middle >= high {
                    break;
                }
                match sample(middle) {
                    Ok(tangent) if tangent.conditions == before.conditions => low = middle,
                    Ok(_) => high = middle,
                    Err(_) => return true,
                }
            }
            let (Ok(left), Ok(right)) = (sample(low), sample(high)) else {
                return true;
            };
            let scale = left.value.abs() + right.value.abs();
            if (left.value - right.value).abs() > RELATIVE_ERROR * scale + CURRENT_ERROR {
                return true;
            }
            low = high;
            before = right;
        }
        // Locate the last one rather than miss a jump.
        true
    }
}
