//! Estimate the local error of the accepted steps of a transient run and
//! compare it with a limit. It only observes. No step or sample depends on it.

use super::*;
use crate::circuit::elements::JunctionBranch;
use crate::solver::integration::LocalError;

/// Accepted steps after which the distance to an old extreme value has
/// shrunk to 1/e.
const MEMORY: f64 = 50.0;
/// Absolute parts of the limits in volts and amperes.
const VOLTAGE_FLOOR: f64 = 1e-6;
const CURRENT_FLOOR: f64 = 1e-9;
/// A mean error of a junction current below this value in amperes over a step
/// does not count. A blocking diode without depletion capacitance has almost no
/// capacitance, so the smallest charge would be an error of many volts.
const LEAKAGE: f64 = 1e-12;

/// The largest ratio of an estimated error to its limit in a transient run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransientStepError {
    ratio: f64,
    time: f64,
    place: Place,
}

// The ratio is larger than an earlier one or zero, so it is never NaN.
impl Eq for TransientStepError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Element(usize),
    Node(usize),
}

impl TransientStepError {
    /// The estimated error divided by its limit.
    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// End of the step in seconds.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Name of the element, such as `C1`, or of the node, such as `V(out)`.
    /// Pass the circuit of the run.
    pub fn name(&self, circuit: &Circuit) -> String {
        match self.place {
            Place::Element(id) => {
                let element = circuit.elements().get(id);
                element.map_or_else(String::new, |element| element.get_name().into())
            }
            Place::Node(id) => format!("V({})", circuit.node_name(id).unwrap_or_default()),
        }
    }
}

enum Source<'a> {
    Capacitor(usize, usize),
    Diode(&'a Diode, usize),
    Junction(JunctionBranch),
    /// The lowercase name.
    Inductor(String),
    Node(usize),
}

/// A capacitor voltage, junction charge, inductor current or node voltage.
struct Quantity<'a> {
    source: Source<'a>,
    place: Place,
    /// The last accepted values, newest first.
    values: [f64; 4],
    /// Recent range of the value, or of the voltage of a junction.
    low: f64,
    high: f64,
    /// The present capacitance of a junction, or 1.
    scale: f64,
}

#[derive(Clone, Copy)]
struct Step {
    end: f64,
    length: f64,
    /// A source jumped just after the sample at the start.
    starts_with_jump: bool,
    error: LocalError,
    integration_checked: bool,
    line_checked: bool,
    above_limit: bool,
}

impl Quantity<'_> {
    /// Return the value, the voltage or current with the limit, and the slope
    /// of the first against the second.
    fn read(&self, solution: &DVector<f64>, state: &ElementState) -> (f64, f64, f64) {
        let across = |p, n| {
            TransientAnalysis::node_voltage(solution, p)
                - TransientAnalysis::node_voltage(solution, n)
        };
        let value = match &self.source {
            Source::Capacitor(p, n) => across(*p, *n),
            Source::Node(id) => across(*id, 0),
            Source::Inductor(name) => state.branch_currents.get(name).copied().unwrap_or(0.0),
            Source::Junction(branch) => return branch.stored(state),
            Source::Diode(diode, id) => {
                let (charge, current) = state.integration.charge(CapacitorKey::Diode(*id));
                let terminals = across(diode.node_p, diode.node_n);
                let (voltage, capacitance) = diode.charged_junction(terminals, current);
                return (charge, voltage, capacitance);
            }
        };
        (value, value, 1.0)
    }

    fn accept(&mut self, solution: &DVector<f64>, state: &ElementState) {
        let (value, level, scale) = self.read(solution, state);
        self.values.rotate_right(1);
        self.values[0] = value;
        let kept = (-1.0 / MEMORY).exp();
        self.low = level + (self.low - level).min(0.0) * kept;
        self.high = level + (self.high - level).max(0.0) * kept;
        self.scale = scale;
    }

    fn limit(&self, reltol: f64, step: f64) -> f64 {
        let (floor, charge) = match self.source {
            Source::Inductor(_) => (CURRENT_FLOOR, 0.0),
            Source::Diode(..) | Source::Junction(_) => (VOLTAGE_FLOOR, LEAKAGE * step),
            _ => (VOLTAGE_FLOOR, 0.0),
        };
        let relative = reltol.mul_add(self.high - self.low, floor);
        self.scale.mul_add(relative, charge)
    }

    /// Slope of the straight line over a step.
    fn slope(&self, steps: &[Step], i: usize) -> f64 {
        (self.values[i] - self.values[i + 1]) / steps[i].length
    }

    /// Second derivative during the last two steps.
    fn second_derivative(&self, steps: &[Step]) -> f64 {
        // The straight line over a step has the slope of the curve near the
        // middle. For a stored value after an Euler step, it is the slope at
        // the end.
        let before_end = |step: &Step| match self.source {
            Source::Node(_) => 0.5 * step.length,
            _ if step.error.first_order => 0.0,
            _ => 0.5 * step.length,
        };
        let distance = steps[0].length + before_end(&steps[1]) - before_end(&steps[0]);
        (self.slope(steps, 0) - self.slope(steps, 1)) / distance
    }

    /// Third derivative during the last three steps.
    fn third_derivative(&self, steps: &[Step]) -> f64 {
        let [a, b, c] = [0, 1, 2].map(|i| steps[i].length);
        let [x, y, z] = [0, 1, 2].map(|i| self.slope(steps, i));
        6.0 * ((x - y) / (a + b) - (y - z) / (b + c)) / (a + b + c)
    }

    /// The error that the integration method makes in step `i`.
    fn integration_error(&self, steps: &[Step], i: usize) -> f64 {
        let derivative = if steps[i].error.first_order {
            self.second_derivative(steps)
        } else {
            self.third_derivative(steps)
        };
        (steps[i].error.factor * derivative).abs()
    }

    /// The largest distance between the curve and a straight line over step `i`.
    fn line_error(&self, steps: &[Step], i: usize) -> f64 {
        (steps[i].length.powi(2) / 8.0 * self.second_derivative(steps)).abs()
    }
}

/// What the solution does at the end of an accepted step.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    None,
    /// The slope of a source changes.
    Corner,
    /// A source jumped or a switch changed during the step.
    Jump,
}

pub(super) struct ErrorEstimate<'a> {
    reltol: f64,
    /// Time of the last sample.
    last: f64,
    /// A source jumps just after that sample.
    has_jump: bool,
    /// The last steps since the history began, newest first.
    steps: Vec<Step>,
    quantities: Vec<Quantity<'a>>,
}

impl<'a> ErrorEstimate<'a> {
    /// Begin the history with the sample at time zero.
    pub fn new(
        circuit: &'a Circuit,
        startup: TransientStartup,
        reltol: f64,
        solution: &DVector<f64>,
        state: &ElementState,
    ) -> Self {
        let mut sources = Vec::new();
        for (id, element) in circuit.elements().iter().enumerate() {
            let device = element.as_any();
            let place = Place::Element(id);
            if let Some(c) = device.downcast_ref::<Capacitor>() {
                sources.push((Source::Capacitor(c.node_p, c.node_n), place));
            } else if let Some(l) = device.downcast_ref::<Inductor>() {
                sources.push((Source::Inductor(l.name.to_ascii_lowercase()), place));
            } else if let Some(d) = device.downcast_ref::<Diode>() {
                sources.extend(d.has_storage().then_some((Source::Diode(d, id), place)));
            } else {
                let branches = junction_capacitors(element.as_ref(), id);
                sources.extend(branches.map(|branch| (Source::Junction(branch), place)));
            }
        }
        sources.extend((1..circuit.node_count()).map(|id| (Source::Node(id), Place::Node(id))));
        let begin = |(source, place)| {
            let mut quantity = Quantity {
                source,
                place,
                values: [0.0; 4],
                low: f64::INFINITY,
                high: f64::NEG_INFINITY,
                scale: 1.0,
            };
            quantity.accept(solution, state);
            quantity
        };
        Self {
            reltol,
            last: state.time,
            // The zero start is no solution of the circuit.
            has_jump: startup == TransientStartup::Zero || startup::jumps_at_zero(circuit),
            steps: Vec::with_capacity(4),
            quantities: sources.into_iter().map(begin).collect(),
        }
    }

    /// A source jumps just after the last sample.
    pub fn jump(&mut self) {
        self.has_jump = true;
    }

    /// Follow an accepted step and record its errors in `counts`.
    pub fn accept(
        &mut self,
        [start, end]: [f64; 2],
        error: LocalError,
        edge: Edge,
        (solution, state): (&DVector<f64>, &ElementState),
        counts: &mut TransientStepCounts,
    ) {
        for quantity in &mut self.quantities {
            quantity.accept(solution, state);
        }
        // The solver can go back to the sample before the last one, if a step
        // over an ideal edge fails.
        let follows = std::mem::replace(&mut self.last, end) == start;
        let starts_with_jump = std::mem::take(&mut self.has_jump);
        if !follows || edge == Edge::Jump {
            self.steps.clear();
            return;
        }
        self.steps.truncate(2);
        self.steps.insert(
            0,
            Step {
                end,
                length: end - start,
                starts_with_jump,
                error,
                integration_checked: false,
                line_checked: false,
                above_limit: false,
            },
        );
        self.check(counts);
        if edge == Edge::Corner {
            self.steps.clear();
        }
    }

    /// Check each step once, as soon as the later samples allow it.
    fn check(&mut self, counts: &mut TransientStepCounts) {
        let has_second = self.steps.len() >= 2;
        // The error of an Euler step moves its samples off the smooth curve
        // that the third derivative needs.
        let has_third = self.steps.len() == 3 && self.steps.iter().all(|s| !s.error.first_order);
        for i in 0..self.steps.len() {
            let mut step = self.steps[i];
            let mut above = false;
            let has_derivative = if step.error.first_order {
                has_second
            } else {
                has_third
            };
            if has_derivative && !step.integration_checked {
                step.integration_checked = true;
                let stored = self.quantities.iter();
                let stored = stored.filter(|q| !matches!(q.source, Source::Node(_)));
                above |= self.record(&step, &mut counts.integration_error, stored, |q| {
                    q.integration_error(&self.steps, i)
                });
            }
            if has_second && !step.line_checked {
                step.line_checked = true;
                // Only the stored values are continuous at a jump.
                let jumps = self.steps[..2].iter().any(|s| s.starts_with_jump);
                let all = self.quantities.iter();
                let continuous = all.filter(|q| !(jumps && matches!(q.source, Source::Node(_))));
                above |= self.record(&step, &mut counts.line_error, continuous, |q| {
                    q.line_error(&self.steps, i)
                });
            }
            if above && !step.above_limit {
                step.above_limit = true;
                counts.steps_above_limit += 1;
            }
            self.steps[i] = step;
        }
    }

    /// Keep the largest ratio, and tell if one is above the limit.
    fn record<'q>(
        &self,
        step: &Step,
        largest: &mut Option<TransientStepError>,
        quantities: impl Iterator<Item = &'q Quantity<'a>>,
        error: impl Fn(&Quantity<'a>) -> f64,
    ) -> bool
    where
        'a: 'q,
    {
        let mut above = false;
        for quantity in quantities {
            let ratio = error(quantity) / quantity.limit(self.reltol, step.length);
            above |= ratio > 1.0;
            if ratio > largest.map_or(0.0, |largest| largest.ratio) {
                let (time, place) = (step.end, quantity.place);
                *largest = Some(TransientStepError { ratio, time, place });
            }
        }
        above
    }
}

#[cfg(test)]
mod tests;
