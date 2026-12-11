use crate::circuit::Circuit;
use crate::Result;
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
        crate::solver::MNAMatrix::validate_dc_references(circuit)?;
        let source_idx = circuit
            .elements()
            .iter()
            .position(|e| e.get_name() == source_name)
            .ok_or_else(|| {
                crate::SpicError::Analysis(format!("Source '{}' not found", source_name))
            })?;

        let original_value = circuit.elements()[source_idx].get_value();
        let step_values = StepConfig::new_source(source_name, start, end, points).step_values();

        let mut node_voltages = Vec::with_capacity(points);

        for value in &step_values {
            circuit.elements_mut()[source_idx].set_value(*value);
            let mut mna = crate::solver::MNAMatrix::stamp_dc(circuit);
            let solution = match mna.solve_dc() {
                Ok(solution) => solution,
                Err(error) => {
                    circuit.elements_mut()[source_idx].set_value(original_value);
                    return Err(error);
                }
            };
            node_voltages.push(solution);
        }

        circuit.elements_mut()[source_idx].set_value(original_value);

        Ok(StepResult {
            step_values,
            step_type: StepType::Source {
                name: source_name.to_string(),
            },
            node_voltages,
            measurements: HashMap::new(),
        })
    }

    pub fn sweep_param(
        &self,
        circuit: &mut Circuit,
        param_name: &str,
        start: f64,
        end: f64,
        points: usize,
        params: &mut HashMap<String, f64>,
    ) -> Result<StepResult> {
        crate::solver::mna::require_no_live_references(circuit, "parameter sweep")?;
        let step_values = StepConfig::new_param(param_name, start, end, points).step_values();

        let mut node_voltages = Vec::with_capacity(points);

        for value in &step_values {
            params.insert(param_name.to_string(), *value);
            let mut mna = crate::solver::MNAMatrix::stamp_dc(circuit);
            let solution = mna.solve_dc()?;
            node_voltages.push(solution);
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
        crate::solver::MNAMatrix::validate_dc_references(circuit)?;
        let step_values = StepConfig::new_temp(start, end, points).step_values();
        let mut node_voltages = Vec::with_capacity(points);

        for temp in &step_values {
            for elem in circuit.elements_mut() {
                elem.set_temperature(*temp);
            }
            let mut mna = crate::solver::MNAMatrix::stamp_dc(circuit);
            let solution = mna.solve_dc()?;
            node_voltages.push(solution);
        }

        Ok(StepResult {
            step_values,
            step_type: StepType::Temp,
            node_voltages,
            measurements: HashMap::new(),
        })
    }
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
