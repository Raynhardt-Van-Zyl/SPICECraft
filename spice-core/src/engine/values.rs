use crate::{analysis::ACSweepMode, circuit::Circuit, parser::AcSweep, SpicError};
use nalgebra::DVector;
use num_complex::Complex64;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunErrorCategory {
    Usage,
    Parse,
    Unsupported,
    Analysis,
    Internal,
}

impl RunErrorCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Parse => "parse",
            Self::Unsupported => "unsupported",
            Self::Analysis => "analysis",
            Self::Internal => "internal",
        }
    }
}

pub fn error_category(error: &SpicError) -> RunErrorCategory {
    match error {
        SpicError::Parse(_) => RunErrorCategory::Parse,
        SpicError::InvalidElement(_) => RunErrorCategory::Unsupported,
        SpicError::NodeNotFound(_)
        | SpicError::Circuit(_)
        | SpicError::Solver(_)
        | SpicError::Analysis(_)
        | SpicError::ConvergenceFailed { .. }
        | SpicError::SingularMatrix => RunErrorCategory::Analysis,
    }
}

pub fn node_names(circuit: &Circuit) -> Vec<String> {
    (1..circuit.node_count())
        .map(|idx| circuit.node_name(idx).unwrap_or("?").to_string())
        .collect()
}

pub fn named_real_values(circuit: &Circuit, values: &DVector<f64>) -> Vec<NamedRealValue> {
    (1..circuit.node_count())
        .map(|idx| NamedRealValue {
            name: circuit.node_name(idx).unwrap_or("?").to_string(),
            value: node_solution_value(values, idx),
        })
        .collect()
}

pub fn named_real_series(
    circuit: &Circuit,
    value_points: &[DVector<f64>],
) -> Vec<Vec<NamedRealValue>> {
    value_points
        .iter()
        .map(|values| named_real_values(circuit, values))
        .collect()
}

pub fn named_complex_values(
    circuit: &Circuit,
    values: &DVector<Complex64>,
) -> Vec<NamedComplexValue> {
    (1..circuit.node_count())
        .map(|idx| {
            let value = values
                .get(idx - 1)
                .copied()
                .unwrap_or_else(|| Complex64::new(0.0, 0.0));
            NamedComplexValue {
                name: circuit.node_name(idx).unwrap_or("?").to_string(),
                value,
            }
        })
        .collect()
}

pub fn default_output_node(circuit: &Circuit) -> String {
    if circuit.get_node_index("out").is_some() {
        return "out".to_string();
    }
    if circuit.get_node_index("output").is_some() {
        return "output".to_string();
    }
    (1..circuit.node_count())
        .find_map(|idx| circuit.node_name(idx).map(str::to_string))
        .unwrap_or_else(|| "out".to_string())
}

pub fn real_node_value(circuit: &Circuit, values: &DVector<f64>, node: &str) -> crate::Result<f64> {
    let node_index = circuit
        .get_node_index(node)
        .ok_or_else(|| SpicError::NodeNotFound(node.to_string()))?;
    Ok(node_solution_value(values, node_index))
}

pub fn transient_node_trace(
    circuit: &Circuit,
    voltage_points: &[DVector<f64>],
    node: &str,
) -> crate::Result<Vec<f64>> {
    let node_index = circuit
        .get_node_index(node)
        .ok_or_else(|| SpicError::NodeNotFound(node.to_string()))?;
    Ok(voltage_points
        .iter()
        .map(|values| node_solution_value(values, node_index))
        .collect())
}

fn node_solution_value(values: &DVector<f64>, node_index: usize) -> f64 {
    if node_index == 0 {
        0.0
    } else {
        values.get(node_index - 1).copied().unwrap_or(0.0)
    }
}

pub fn sorted_complex_branch_currents(
    values: &HashMap<String, Complex64>,
) -> Vec<NamedComplexValue> {
    let mut entries = values
        .iter()
        .map(|(name, &value)| NamedComplexValue {
            name: name.clone(),
            value,
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries
}

#[derive(Debug, Clone, PartialEq)]
pub struct NamedRealValue {
    pub name: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NamedComplexValue {
    pub name: String,
    pub value: Complex64,
}

pub fn ac_sweep_mode(sweep: AcSweep) -> ACSweepMode {
    match sweep {
        AcSweep::Linear => ACSweepMode::Linear,
        AcSweep::Decade | AcSweep::Logarithmic => ACSweepMode::Decade,
        AcSweep::Octave => ACSweepMode::Octave,
    }
}

pub fn sweep_mode_name(sweep_mode: ACSweepMode) -> &'static str {
    match sweep_mode {
        ACSweepMode::Linear => "lin",
        ACSweepMode::Decade => "dec",
        ACSweepMode::Octave => "oct",
    }
}

pub fn points_from_step(start: f64, stop: f64, step: f64) -> usize {
    if step.abs() > f64::EPSILON {
        (((stop - start).abs() / step.abs()).floor() as usize).saturating_add(1)
    } else {
        1
    }
}

pub fn sampled_indices(len: usize, max_points: Option<usize>) -> Vec<usize> {
    let Some(max_points) = max_points else {
        return (0..len).collect();
    };
    if len <= max_points || len == 0 {
        return (0..len).collect();
    }

    let max_points = max_points.max(2);
    let last = len - 1;
    let mut indices = Vec::with_capacity(max_points);
    for i in 0..max_points {
        let idx = ((i * last) + (max_points - 1) / 2) / (max_points - 1);
        if indices.last().copied() != Some(idx) {
            indices.push(idx);
        }
    }
    indices
}

pub fn largest_power_of_two(len: usize) -> usize {
    let mut power: usize = 1;
    while power.saturating_mul(2) <= len {
        power *= 2;
    }
    power
}
