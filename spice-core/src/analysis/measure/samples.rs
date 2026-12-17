//! Turn a recorded sweep into scalar traces on its physical coordinate axis.

use super::{
    directive, measure_ordered_trace, ACResult, Circuit, Crossing, DCSweepResult, Edge,
    MeasureType, Measurement, Result, SpicError, TransientResult, VoltageProbe, WindowStatistic,
};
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
            "V" | "VM" => Self::Magnitude,
            "VDB" => Self::Decibels,
            "VR" => Self::Real,
            "VI" => Self::Imaginary,
            "VP" => Self::Phase,
            _ => return None,
        })
    }

    fn project(self, value: Complex64, index: usize) -> Result<f64> {
        if !value.is_finite() {
            return Err(SpicError::Analysis(format!(
                "non-finite AC voltage at sample {index}"
            )));
        }
        if value == Complex64::default() && matches!(self, Self::Decibels | Self::Phase) {
            return Err(SpicError::Analysis(format!(
                "zero voltage has no finite dB level or defined phase at AC sample {index}"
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

pub(super) enum Samples<'a> {
    Transient(&'a TransientResult),
    Dc(&'a DCSweepResult),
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
            Self::Transient(result) => &result.time_points,
            Self::Dc(result) => &result.source_values,
            Self::Ac(_, frequencies) => frequencies,
        }
    }

    pub(super) fn descending(&self) -> bool {
        matches!(self, Self::Dc(_)) && self.axis().first() > self.axis().last()
    }

    pub(super) fn probe<'b>(
        &self,
        circuit: Option<&Circuit>,
        expr: &'b str,
    ) -> Result<VoltageProbe<'b>> {
        VoltageProbe::parse(circuit, expr, matches!(self, Self::Ac(..)))
    }

    pub(super) fn trace(&self, probe: &VoltageProbe<'_>) -> Result<Vec<f64>> {
        match self {
            Self::Transient(result) => probe.trace(&result.voltages),
            Self::Dc(result) => probe.trace(&result.node_voltages),
            Self::Ac(results, _) => results
                .iter()
                .enumerate()
                .map(|(i, sample)| {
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
                    let value = probe.read(sample.voltages.as_slice(), i)?;
                    probe.projection.project(value, i)
                })
                .collect(),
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
                if matches!(self, Self::Dc(_)) && matches!((low, high), (Some(a), Some(b)) if a > b)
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
