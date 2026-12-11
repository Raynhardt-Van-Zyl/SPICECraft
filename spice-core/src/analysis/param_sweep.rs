use super::dc::solve_dc_node_voltages;
use crate::{
    circuit::Circuit,
    netlist::{ParameterStep, PreparedNetlist},
    solver::{mna::require_no_live_references, MNAMatrix},
    Result, SpicError,
};
use nalgebra::DVector;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum StepType {
    Source { name: String },
    Param { name: String },
    Temp,
}

#[derive(Debug, Clone)]
pub struct StepConfig {
    pub step_type: StepType,
    pub start: f64,
    pub end: f64,
    pub points: usize,
}

impl StepConfig {
    pub fn new_source(name: &str, start: f64, end: f64, points: usize) -> Self {
        Self {
            step_type: StepType::Source {
                name: name.to_string(),
            },
            start,
            end,
            points,
        }
    }

    pub fn new_param(name: &str, start: f64, end: f64, points: usize) -> Self {
        Self {
            step_type: StepType::Param {
                name: name.to_string(),
            },
            start,
            end,
            points,
        }
    }

    pub fn new_temp(start: f64, end: f64, points: usize) -> Self {
        Self {
            step_type: StepType::Temp,
            start,
            end,
            points,
        }
    }

    pub fn step_values(&self) -> Vec<f64> {
        if self.points == 0 {
            return vec![self.start];
        }
        if self.points == 1 {
            return vec![self.start];
        }
        let step = (self.end - self.start) / (self.points - 1) as f64;
        (0..self.points)
            .map(|i| self.start + step * i as f64)
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct StepResult {
    pub step_values: Vec<f64>,
    pub step_type: StepType,
    pub node_voltages: Vec<DVector<f64>>,
    pub measurements: HashMap<String, f64>,
}

pub struct ParamSweepAnalysis {
    pub inner: crate::solver::NewtonRaphson,
}

impl Default for ParamSweepAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl ParamSweepAnalysis {
    pub fn new() -> Self {
        Self {
            inner: crate::solver::NewtonRaphson::default(),
        }
    }

    pub fn sweep_source(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        MNAMatrix::validate_dc_references(circuit)?;
        let source_idx = circuit
            .elements()
            .iter()
            .position(|e| e.get_name() == source_name)
            .ok_or_else(|| {
                crate::SpicError::Analysis(format!("Source '{}' not found", source_name))
            })?;

        let original_value = circuit.elements()[source_idx].get_value();
        let step_values = StepConfig::new_source(source_name, start, end, points).step_values();

        let node_voltages = step_values
            .iter()
            .map(|&value| {
                circuit.elements_mut()[source_idx].set_value(value);
                MNAMatrix::stamp_dc(circuit).solve_dc()
            })
            .collect::<Result<Vec<_>>>();
        circuit.elements_mut()[source_idx].set_value(original_value);

        Ok(StepResult {
            step_values,
            step_type: StepType::Source {
                name: source_name.to_string(),
            },
            node_voltages: node_voltages?,
            measurements: HashMap::new(),
        })
    }

    /// A materialized circuit lacks the expressions needed for parameter sweeps.
    /// Use [Self::sweep_prepared] with a prepared netlist.
    pub fn sweep_param(
        &self,
        circuit: &mut Circuit,
        _param_name: &str,
        _start: f64,
        _end: f64,
        _points: usize,
        _params: &mut HashMap<String, f64>,
    ) -> Result<StepResult> {
        require_no_live_references(circuit, "parameter sweep")?;
        Err(SpicError::Analysis(
            "parameter sweep requires a prepared netlist".into(),
        ))
    }

    /// Runs DC trials at evenly spaced points between the supplied bounds.
    pub fn sweep_prepared(
        &self,
        prepared: &PreparedNetlist,
        param_name: &str,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        prepared.validate_target(param_name)?;
        if !start.is_finite() || !end.is_finite() {
            return Err(SpicError::Analysis(
                "parameter sweep bounds must be finite".into(),
            ));
        }
        let count = points.max(1);
        let mut values = sweep_buffer(count)?;
        values.push(start);
        if count > 1 {
            let span = end - start;
            for index in 1..count - 1 {
                let fraction = index as f64 / (count - 1) as f64;
                let value = if span.is_finite() {
                    span.mul_add(fraction, start)
                } else {
                    start * (1.0 - fraction) + end * fraction
                };
                push_grid_value(&mut values, value, start, end)?;
            }
            push_grid_value(&mut values, end, start, end)?;
        }
        self.solve_parameter_trials(prepared, param_name, values)
    }

    /// Runs the DC trials on the specified signed increment grid.
    pub fn sweep_step(
        &self,
        prepared: &PreparedNetlist,
        step: &ParameterStep,
    ) -> Result<StepResult> {
        prepared.validate_target(&step.name)?;
        self.solve_parameter_trials(prepared, &step.name, increment_grid(step)?)
    }

    fn solve_parameter_trials(
        &self,
        prepared: &PreparedNetlist,
        param_name: &str,
        step_values: Vec<f64>,
    ) -> Result<StepResult> {
        let mut node_voltages = sweep_buffer(step_values.len())?;
        for &value in &step_values {
            let trial = prepared.assemble_trial(param_name, value)?;
            node_voltages.push(solve_dc_node_voltages(&trial.circuit)?);
        }
        Ok(StepResult {
            step_values,
            step_type: StepType::Param {
                name: param_name.to_string(),
            },
            node_voltages,
            measurements: HashMap::new(),
        })
    }

    pub fn sweep_temp(
        &self,
        circuit: &mut Circuit,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        MNAMatrix::validate_dc_references(circuit)?;
        let step_values = StepConfig::new_temp(start, end, points).step_values();
        let original_temperatures = circuit
            .elements()
            .iter()
            .map(|element| element.get_temperature())
            .collect::<Vec<_>>();

        let node_voltages = step_values
            .iter()
            .map(|&temperature| {
                for element in circuit.elements_mut() {
                    element.set_temperature(temperature);
                }
                MNAMatrix::stamp_dc(circuit).solve_dc()
            })
            .collect::<Result<Vec<_>>>();
        for (element, original_temperature) in
            circuit.elements_mut().iter_mut().zip(original_temperatures)
        {
            element.set_temperature(original_temperature);
        }

        Ok(StepResult {
            step_values,
            step_type: StepType::Temp,
            node_voltages: node_voltages?,
            measurements: HashMap::new(),
        })
    }
}

const MAX_EXACT_GRID_INDEX: u64 = 1 << f64::MANTISSA_DIGITS;

fn grid_size_error() -> SpicError {
    SpicError::Analysis("parameter sweep grid has too many representable points".into())
}

fn sweep_buffer<T>(count: usize) -> Result<Vec<T>> {
    if count.saturating_sub(1) as u128 > u128::from(MAX_EXACT_GRID_INDEX) {
        return Err(grid_size_error());
    }
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(count)
        .map_err(|_| SpicError::Analysis("cannot allocate parameter sweep samples".into()))?;
    Ok(buffer)
}

fn push_grid_value(values: &mut Vec<f64>, value: f64, start: f64, stop: f64) -> Result<()> {
    let previous = *values
        .last()
        .expect("sweep grid starts with its first value");
    if !value.is_finite()
        || (start < stop && (value <= previous || value > stop))
        || (start > stop && (value >= previous || value < stop))
    {
        return Err(SpicError::Analysis(
            "parameter sweep grid cannot advance within its bounds".into(),
        ));
    }
    values.push(value);
    Ok(())
}

fn increment_grid(step: &ParameterStep) -> Result<Vec<f64>> {
    let (start, stop, increment) = (step.start, step.stop, step.increment);
    if !start.is_finite() || !stop.is_finite() || !increment.is_finite() || increment == 0.0 {
        return Err(SpicError::Analysis(
            "parameter sweep requires finite bounds and a finite, nonzero increment".into(),
        ));
    }
    if start == stop {
        return Ok(vec![start]);
    }
    if (stop > start) != (increment > 0.0) {
        return Err(SpicError::Analysis(
            "parameter sweep increment must advance toward the stop value".into(),
        ));
    }

    let span = stop - start;
    let intervals = if span.is_finite() {
        span / increment
    } else {
        stop / increment - start / increment
    };
    if !intervals.is_finite() || intervals > MAX_EXACT_GRID_INDEX as f64 {
        return Err(grid_size_error());
    }

    let sample_at = |index| increment.mul_add(index as f64, start);
    let ascending = increment > 0.0;
    let before_stop = |value| {
        if ascending {
            value < stop
        } else {
            value > stop
        }
    };
    let adjacent = if ascending {
        stop.next_up()
    } else {
        stop.next_down()
    };
    let in_grid = |value: f64| {
        value.is_finite() && (before_stop(value) || value == stop || value == adjacent)
    };

    // Subtracting nearby decimal bounds can round the quotient down.
    // Check the fused trial values before fixing the grid length.
    let mut last_index = intervals.floor() as u64;
    while last_index > 0 && !in_grid(sample_at(last_index)) {
        last_index -= 1;
    }
    while last_index < MAX_EXACT_GRID_INDEX && before_stop(sample_at(last_index)) {
        let next = sample_at(last_index + 1);
        if !in_grid(next) {
            break;
        }
        if next == sample_at(last_index) {
            return Err(SpicError::Analysis(
                "parameter sweep grid cannot advance within its bounds".into(),
            ));
        }
        last_index += 1;
    }
    let last_index = usize::try_from(last_index).map_err(|_| grid_size_error())?;
    let count = last_index.checked_add(1).ok_or_else(grid_size_error)?;
    let mut values = sweep_buffer(count)?;
    values.push(start);
    for index in 1..count {
        let trial = sample_at(index as u64);
        let value = if index == last_index && (trial == stop.next_up() || trial == stop.next_down())
        {
            stop
        } else {
            trial
        };
        push_grid_value(&mut values, value, start, stop)?;
    }
    Ok(values)
}

impl StepResult {
    pub fn num_points(&self) -> usize {
        self.step_values.len()
    }

    pub fn node_voltage_at(&self, point_idx: usize, node_idx: usize) -> Option<f64> {
        self.node_voltages
            .get(point_idx)
            .and_then(|v| v.get(node_idx).copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_step_config_source() {
        let config = StepConfig::new_source("V1", 0.0, 10.0, 11);
        let values = config.step_values();
        assert_eq!(values.len(), 11);
        assert!((values[0] - 0.0).abs() < 1e-9);
        assert!((values[10] - 10.0).abs() < 1e-9);
    }

    #[test]
    fn test_step_config_param() {
        let config = StepConfig::new_param("R1", 1e3, 10e3, 10);
        let values = config.step_values();
        assert_eq!(values.len(), 10);
        assert!((values[0] - 1e3).abs() < 1e-9);
        assert!((values[9] - 10e3).abs() < 1e-9);
    }

    #[test]
    fn test_step_config_temp() {
        let config = StepConfig::new_temp(-40.0, 125.0, 5);
        let values = config.step_values();
        assert_eq!(values.len(), 5);
        assert!((values[0] - (-40.0)).abs() < 1e-9);
        assert!((values[4] - 125.0).abs() < 1e-9);
    }

    #[test]
    fn test_step_result() {
        let result = StepResult {
            step_values: vec![1.0, 2.0, 3.0],
            step_type: StepType::Temp,
            node_voltages: vec![
                DVector::from_vec(vec![1.0, 2.0]),
                DVector::from_vec(vec![3.0, 4.0]),
                DVector::from_vec(vec![5.0, 6.0]),
            ],
            measurements: HashMap::new(),
        };
        assert_eq!(result.num_points(), 3);
        assert_eq!(result.node_voltage_at(0, 0), Some(1.0));
        assert_eq!(result.node_voltage_at(1, 1), Some(4.0));
    }
}
