use super::dc::{solve_dc_node_voltages, DCAnalysis};
use crate::{
    circuit::{
        elements::{Diode, BJT},
        Circuit, ElementType,
    },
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
            inner: DCAnalysis::new().newton,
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
        let result = super::dc::DCSweepAnalysis { newton: self.inner }.sweep_1d(
            circuit,
            source_name,
            start,
            end,
            points,
        )?;
        Ok(StepResult {
            step_values: result.source_values,
            step_type: StepType::Source {
                name: result.source_name,
            },
            node_voltages: result.node_voltages,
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
        let values = fixed_sweep_grid(start, end, points)?;
        self.solve_parameter_trials(prepared, param_name, values)
    }

    /// Runs the DC trials on the specified signed increment grid.
    pub fn sweep_step(
        &self,
        prepared: &PreparedNetlist,
        step: &ParameterStep,
    ) -> Result<StepResult> {
        prepared.validate_target(&step.name)?;
        self.solve_parameter_trials(prepared, &step.name, step.increment_grid()?)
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

    /// DC operating points over a temperature grid in degrees Celsius.
    /// Diodes and BJTs use temperature-scaled junctions. Other built-in
    /// semiconductor models are rejected until they support temperature.
    pub fn sweep_temp(
        &self,
        circuit: &mut Circuit,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        MNAMatrix::validate_dc_references(circuit)?;
        if !(1..=1_000_000).contains(&points) {
            return Err(SpicError::Analysis(
                "temperature sweep requires 1 to 1000000 samples".into(),
            ));
        }
        if !start.is_finite() || !end.is_finite() || start <= -273.15 || end <= -273.15 {
            return Err(SpicError::Analysis(
                "temperature bounds must be finite and above absolute zero (-273.15 °C)".into(),
            ));
        }
        let mut needs_bias = false;
        for element in circuit.elements() {
            if matches!(
                element.element_type(),
                ElementType::Diode
                    | ElementType::Mosfet
                    | ElementType::VDMOS
                    | ElementType::BJT
                    | ElementType::JFET
                    | ElementType::BSIM3
            ) && !element.capabilities().supports_temperature
            {
                return Err(SpicError::Analysis(format!(
                    "temperature sweep unsupported for {:?} '{}'",
                    element.element_type(),
                    element.get_name()
                )));
            }
            needs_bias |= element.as_any().is::<Diode>()
                || element.as_any().is::<BJT>()
                || matches!(
                    element.element_type(),
                    ElementType::VoltageControlledSwitch | ElementType::CurrentControlledSwitch
                );
        }
        let step_values = fixed_sweep_grid(start, end, points)?;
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
                    let device = element.as_any();
                    let invalid = device
                        .downcast_ref::<Diode>()
                        .is_some_and(|d| !d.valid_temperature_model())
                        || device
                            .downcast_ref::<BJT>()
                            .is_some_and(|q| !q.model.valid_temperature_model());
                    if invalid {
                        return Err(SpicError::Analysis(format!(
                            "{:?} '{}' model out of range at {temperature} °C",
                            element.element_type(),
                            element.get_name()
                        )));
                    }
                }
                if needs_bias {
                    DCAnalysis { newton: self.inner }.run(circuit)
                } else {
                    // One DC stamp suffices for linear circuits and custom probes.
                    solve_dc_node_voltages(circuit)
                }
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

pub(super) fn fixed_sweep_grid(start: f64, end: f64, points: usize) -> Result<Vec<f64>> {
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
    Ok(values)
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
