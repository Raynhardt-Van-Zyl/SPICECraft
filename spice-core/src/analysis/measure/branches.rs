//! Retain only the branch currents requested by a DC or transient report.
//! AC results already carry the full named complex solution.

use super::{AnalysisKind, MeasureType, Measurement, TimingEvent};
use crate::{circuit::ElementState, parser::NetlistParser, Result, SpicError};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct BranchTraces {
    traces: BTreeMap<String, Vec<f64>>,
    /// The branch whose current could not be recorded.
    failed: Option<String>,
}

impl BranchTraces {
    pub(crate) fn requested<'m>(measurements: impl IntoIterator<Item = &'m Measurement>) -> Self {
        let mut traces = Self::default();
        let mut add = |expr: &str| {
            if let Some(name) = NetlistParser::current_probe(expr.trim()) {
                traces.traces.entry(name.to_ascii_lowercase()).or_default();
            }
        };
        for m in measurements {
            if m.analysis_type == AnalysisKind::Ac {
                continue;
            }
            match &m.measure_type {
                MeasureType::Param => {}
                MeasureType::Delay { trigger, target } => {
                    for event in [trigger, target] {
                        if let TimingEvent::Crossing(crossing) = event {
                            add(&crossing.probe);
                        }
                    }
                }
                MeasureType::When { condition, find } => {
                    add(&condition.probe);
                    if let Some(expr) = find {
                        add(expr);
                    }
                }
                MeasureType::FindAt { expr, .. } => add(expr),
                MeasureType::FindWhen {
                    expr, condition, ..
                } => {
                    add(expr);
                    if let Some((probe, _)) = condition.split_once('=') {
                        add(probe);
                    }
                }
                _ => add(&m.expr),
            }
        }
        traces
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.traces.is_empty()
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.traces.contains_key(name)
    }

    pub(crate) fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    pub(crate) fn record(&mut self, state: &ElementState) -> Result<()> {
        for (name, values) in &mut self.traces {
            let value = state.branch_currents.get(name).copied();
            if !value.is_some_and(f64::is_finite) {
                self.failed = Some(name.clone());
            }
            let value = value.ok_or_else(|| {
                SpicError::Analysis(format!(
                    "missing branch current for '{name}' at sample {}",
                    values.len()
                ))
            })?;
            if !value.is_finite() {
                return Err(SpicError::Analysis(format!(
                    "non-finite current for '{name}' at sample {}",
                    values.len()
                )));
            }
            values.push(value);
        }
        Ok(())
    }

    pub(super) fn trace(&self, name: &str) -> Result<Vec<f64>> {
        self.traces
            .get(name)
            .cloned()
            .ok_or_else(|| SpicError::Analysis(format!("no recorded current for branch '{name}'")))
    }
}
