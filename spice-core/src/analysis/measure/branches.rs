//! Retain the branch currents of a DC or transient run. A report asks for a
//! few of them and a RAW file for all. AC results already carry the full named
//! complex solution.

use super::{AnalysisKind, MeasureType, Measurement, TimingEvent};
use crate::{parser::NetlistParser, Result, SpicError};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(crate) struct BranchTraces {
    traces: BTreeMap<String, Vec<f64>>,
    /// Take the names from the first sample.
    every: bool,
}

impl BranchTraces {
    /// Record every branch that the solution names.
    pub(crate) fn every() -> Self {
        Self {
            traces: BTreeMap::new(),
            every: true,
        }
    }

    pub(crate) fn requested(measurements: &[Measurement]) -> Self {
        let mut requested = Self::default();
        let mut add = |expr: &str| {
            if let Some(name) = NetlistParser::current_probe(expr.trim()) {
                let name = name.to_ascii_lowercase();
                requested.traces.entry(name).or_default();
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
        requested
    }

    /// Whether a run can skip its recording.
    pub(crate) fn is_empty(&self) -> bool {
        !self.every && self.traces.is_empty()
    }

    pub(crate) fn record(&mut self, currents: &HashMap<String, f64>) -> Result<()> {
        if self.every && self.traces.is_empty() {
            let names = currents.keys().cloned();
            self.traces = names.map(|name| (name, Vec::new())).collect();
        }
        for (name, values) in &mut self.traces {
            let value = currents.get(name).ok_or_else(|| {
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
            values.push(*value);
        }
        Ok(())
    }

    pub(super) fn trace(&self, name: &str) -> Result<Vec<f64>> {
        self.traces
            .get(name)
            .cloned()
            .ok_or_else(|| SpicError::Analysis(format!("no recorded current for branch '{name}'")))
    }

    /// Lowercase branch names with one value per sample.
    pub(crate) fn into_traces(self) -> impl Iterator<Item = (String, Vec<f64>)> {
        self.traces.into_iter()
    }
}
