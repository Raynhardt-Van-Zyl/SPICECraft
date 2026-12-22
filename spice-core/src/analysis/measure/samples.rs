//! Turn a recorded sweep into scalar traces on its physical coordinate axis.

use super::{
    directive, measure_ordered_trace, ACResult, BranchTraces, Circuit, Crossing, DCSweepResult,
    Edge, MeasureType, Measurement, Result, SpicError, TransientResult, VoltageProbe,
    WindowStatistic,
};
use crate::{analysis::TransientSample, parser::NetlistParser};
use num_complex::Complex64;

#[derive(Clone, Copy)]
pub(super) enum Projection {
    Magnitude,
    Decibels,
    Real,
    Imaginary,
    Phase,
}

impl Projection {
    pub(super) fn parse(function: &str) -> Option<Self> {
        Some(match function.to_ascii_uppercase().as_str() {
            "V" | "VM" | "I" | "IM" => Self::Magnitude,
            "VDB" | "IDB" => Self::Decibels,
            "VR" | "IR" => Self::Real,
            "VI" | "II" => Self::Imaginary,
            "VP" | "IP" => Self::Phase,
            _ => return None,
        })
    }

    fn project(self, value: Complex64, quantity: &str, index: usize) -> Result<f64> {
        if !value.is_finite() {
            return Err(SpicError::Analysis(format!(
                "non-finite AC {quantity} at sample {index}"
            )));
        }
        if value == Complex64::default() && matches!(self, Self::Decibels | Self::Phase) {
            return Err(SpicError::Analysis(format!(
                "zero {quantity} has no finite dB level or defined phase at AC sample {index}"
            )));
        }
        Ok(match self {
            Self::Magnitude => value.norm(),
            Self::Real => value.re,
            Self::Imaginary => value.im,
            Self::Phase => value.arg(),
            Self::Decibels => {
                // Scale before taking the norm. The dB value can be finite
                // even when the unscaled magnitude would overflow.
                let scale = value.re.abs().max(value.im.abs());
                20.0 * (scale.log10() + (value / scale).norm().log10())
            }
        })
    }
}

pub(super) enum Probe<'a> {
    Voltage(VoltageProbe<'a>),
    Current {
        branch: String,
        projection: Projection,
    },
}

impl<'a> Probe<'a> {
    fn parse(circuit: Option<&Circuit>, expr: &'a str, ac: bool) -> Result<Self> {
        let expr = expr.trim();
        if let Some((function, args)) = expr
            .split_once('(')
            .filter(|(function, _)| function.starts_with(['i', 'I']))
        {
            let invalid = || SpicError::Analysis(format!("invalid current probe '{expr}'"));
            let function = function.trim_end();
            if !ac && !function.eq_ignore_ascii_case("I") {
                return Err(invalid());
            }
            let projection = Projection::parse(function).ok_or_else(invalid)?;
            let branch = args
                .strip_suffix(')')
                .and_then(NetlistParser::current_argument)
                .ok_or_else(invalid)?;
            return Ok(Probe::Current {
                branch: branch.to_ascii_lowercase(),
                projection,
            });
        }
        VoltageProbe::parse(circuit, expr, ac).map(Probe::Voltage)
    }

    fn read_ac(&self, sample: &ACResult, i: usize) -> Result<f64> {
        if !sample.frequency.is_finite()
            || sample.frequency < 0.0
            || !sample.omega.is_finite()
            || sample.omega < 0.0
        {
            return Err(SpicError::Analysis(format!(
                "invalid AC frequency at sample {i}"
            )));
        }
        // Subtract phasors first, then project each sample before
        // interpolation, even for a logarithmically spaced sweep.
        match self {
            Probe::Voltage(node) => {
                let value = node.read(sample.voltages.as_slice(), i)?;
                node.projection.project(value, "voltage", i)
            }
            Probe::Current { branch, projection } => {
                let value = sample.branch_currents.get(branch).ok_or_else(|| {
                    SpicError::Analysis(format!(
                        "missing branch current for '{branch}' at AC sample {i}"
                    ))
                })?;
                projection.project(*value, "current", i)
            }
        }
    }
}

/// Bind the measurement parser once per output column before streaming.
pub(crate) struct SampleProbe<'a>(Probe<'a>);

impl<'a> SampleProbe<'a> {
    pub(crate) fn new(circuit: &Circuit, expr: &'a str, ac: bool) -> Result<Self> {
        if !expr.contains('(') || expr.contains(char::is_control) {
            let kind = if ac { "an AC" } else { "a transient" };
            return Err(SpicError::Analysis(format!(
                "expected {kind} voltage or current probe, got '{expr}'"
            )));
        }
        Probe::parse(Some(circuit), expr, ac).map(Self)
    }

    pub(crate) fn unit(&self) -> &'static str {
        let (projection, unit) = match &self.0 {
            Probe::Voltage(node) => (node.projection, "V"),
            Probe::Current { projection, .. } => (*projection, "A"),
        };
        match projection {
            Projection::Decibels if unit == "V" => "dBV",
            Projection::Decibels => "dB re 1 A",
            Projection::Phase => "rad",
            _ => unit,
        }
    }

    pub(crate) fn read_ac(&self, point: &ACResult, index: usize) -> Result<f64> {
        self.0.read_ac(point, index)
    }

    pub(crate) fn read_transient(&self, point: TransientSample<'_>, index: usize) -> Result<f64> {
        match &self.0 {
            Probe::Voltage(node) => node.read(point.voltages, index),
            Probe::Current { branch, .. } => {
                point.branch_currents.get(branch).copied().ok_or_else(|| {
                    SpicError::Analysis(format!(
                        "missing branch current for '{branch}' at transient sample {index}"
                    ))
                })
            }
        }
    }
}

pub(crate) enum Samples<'a> {
    Transient(&'a TransientResult, &'a BranchTraces),
    Dc(&'a DCSweepResult, &'a BranchTraces),
    Ac(&'a [ACResult], Vec<f64>),
}

impl<'a> Samples<'a> {
    pub(super) fn ac(results: &'a [ACResult]) -> Self {
        Self::Ac(
            results,
            results.iter().map(|point| point.frequency).collect(),
        )
    }

    pub(super) fn axis(&self) -> &[f64] {
        match self {
            Self::Transient(result, _) => &result.time_points,
            Self::Dc(result, _) => &result.source_values,
            Self::Ac(_, frequencies) => frequencies,
        }
    }

    pub(super) fn descending(&self) -> bool {
        matches!(self, Self::Dc(..)) && self.axis().first() > self.axis().last()
    }

    pub(super) fn probe<'b>(&self, circuit: Option<&Circuit>, expr: &'b str) -> Result<Probe<'b>> {
        let ac = matches!(self, Self::Ac(..));
        Probe::parse(circuit, expr, ac)
    }

    pub(super) fn trace(&self, probe: &Probe<'_>) -> Result<Vec<f64>> {
        match (self, probe) {
            (Self::Transient(result, _), Probe::Voltage(probe)) => probe.trace(&result.voltages),
            (Self::Dc(result, _), Probe::Voltage(probe)) => probe.trace(&result.node_voltages),
            (Self::Ac(results, _), probe) => results
                .iter()
                .enumerate()
                .map(|(i, sample)| probe.read_ac(sample, i))
                .collect(),
            (
                Self::Dc(_, currents) | Self::Transient(_, currents),
                Probe::Current { branch, .. },
            ) => currents.trace(branch),
        }
    }

    pub(super) fn evaluate(
        &self,
        circuit: Option<&Circuit>,
        measurement: &Measurement,
    ) -> Result<f64> {
        let kind = &measurement.measure_type;
        let expr = match kind {
            MeasureType::Delay { trigger, target } => {
                return trigger.delay_to(target, circuit, self);
            }
            MeasureType::When { condition, find } => {
                return condition.evaluate(circuit, self, find.as_deref());
            }
            MeasureType::FindWhen {
                expr,
                condition,
                edge,
            } => {
                let (probe, options) =
                    directive::measurement_probe(condition.trim(), measurement.analysis_type)?;
                let mut crossing = directive::crossing(probe, options)?;
                crossing.edge = *edge;
                return crossing.evaluate(circuit, self, Some(expr));
            }
            MeasureType::Rise { count, threshold } | MeasureType::Fall { count, threshold } => {
                let edge = if matches!(kind, MeasureType::Rise { .. }) {
                    Edge::Rising
                } else {
                    Edge::Falling
                };
                return Crossing {
                    probe: measurement.expr.clone(),
                    threshold: *threshold,
                    edge,
                    count: Some(*count),
                    delay: None,
                }
                .evaluate(circuit, self, None);
            }
            MeasureType::FindAt { expr, .. } => expr,
            _ => &measurement.expr,
        };
        let mut values = self.trace(&self.probe(circuit, expr)?)?;
        // Interpolation and integration operate on an increasing axis.
        // Crossings above always use the original traversal order.
        let descending = self.descending();
        let reversed;
        let axis = if descending {
            values.reverse();
            reversed = self.axis().iter().rev().copied().collect::<Vec<_>>();
            &reversed[..]
        } else {
            self.axis()
        };
        let (value, integral) = match kind {
            MeasureType::Window {
                statistic,
                from,
                to,
            } => {
                // An omitted FROM or TO refers to the corresponding endpoint
                // in traversal order. A pair of DC bounds denotes the span.
                let (mut low, mut high) = if descending {
                    (*to, *from)
                } else {
                    (*from, *to)
                };
                if matches!(self, Self::Dc(..))
                    && matches!((low, high), (Some(a), Some(b)) if a > b)
                {
                    std::mem::swap(&mut low, &mut high);
                }
                (
                    statistic.measure(axis, &mut values, low, high, descending)?,
                    *statistic == WindowStatistic::Integral,
                )
            }
            _ => (
                measure_ordered_trace(kind, Some(axis), &values, descending)?,
                matches!(kind, MeasureType::Integr),
            ),
        };
        Ok(if descending && integral {
            -value
        } else {
            value
        })
    }
}
