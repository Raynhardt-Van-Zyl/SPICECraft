use std::{any::Any, cell::RefCell, collections::HashMap};

use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis},
    circuit::{Circuit, Element, ElementState, ElementType},
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};

struct TemperatureProbe {
    name: &'static str,
    node: usize,
    temperature: f64,
    stamped_temperatures: RefCell<Vec<f64>>,
    fail_on_stamp: Option<usize>,
}

impl Element for TemperatureProbe {
    fn element_type(&self) -> ElementType {
        ElementType::Diode
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node, 0]
    }

    fn get_name(&self) -> &str {
        self.name
    }

    fn stamp_dc(&self, equations: &mut EquationSystem) {
        let mut stamped = self.stamped_temperatures.borrow_mut();
        stamped.push(self.temperature);
        let value = if self.fail_on_stamp == Some(stamped.len()) {
            f64::NAN
        } else {
            self.temperature
        };
        let row = self.node - 1;
        equations.add_matrix(row, row, 1.0);
        equations.add_rhs(row, value);
    }

    fn stamp_ac(&self, _equations: &mut ComplexEquationSystem, _omega: f64) {}

    fn stamp_transient(&self, _equations: &mut EquationSystem, _dt: f64, _state: &ElementState) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_temperature(&self) -> f64 {
        self.temperature
    }

    fn set_temperature(&mut self, value: f64) {
        self.temperature = value;
    }
}

fn add_probe(
    circuit: &mut Circuit,
    name: &'static str,
    temperature: f64,
    fail_on_stamp: Option<usize>,
) {
    let node = circuit.get_or_create_node(name);
    circuit.add_element(Box::new(TemperatureProbe {
        name,
        node,
        temperature,
        stamped_temperatures: RefCell::new(Vec::new()),
        fail_on_stamp,
    }));
}

fn probe(circuit: &Circuit, index: usize) -> &TemperatureProbe {
    circuit.elements()[index]
        .as_any()
        .downcast_ref::<TemperatureProbe>()
        .unwrap()
}

fn assert_voltage(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-8,
        "expected {expected}, got {actual}"
    );
}

fn caller_parameters(original: Option<f64>) -> HashMap<String, f64> {
    let mut params = HashMap::from([("OTHER".to_string(), 17.0)]);
    if let Some(value) = original {
        params.insert("GAIN".to_string(), value);
    }
    params
}

#[test]
fn successful_parameter_sweep_restores_present_and_absent_entries() {
    for original in [Some(-3.0), None] {
        let mut circuit = Circuit::new("successful parameter sweep");
        add_probe(&mut circuit, "probe", 20.0, None);
        let mut params = caller_parameters(original);
        let before = params.clone();

        let result = ParamSweepAnalysis::new()
            .sweep_param(&mut circuit, "GAIN", 1.0, 3.0, 3, &mut params)
            .unwrap();

        assert_eq!(result.step_values, [1.0, 2.0, 3.0]);
        assert_eq!(result.node_voltages.len(), 3);
        assert_eq!(probe(&circuit, 0).stamped_temperatures.borrow().len(), 3);
        assert_eq!(params, before, "original GAIN entry: {original:?}");
    }
}

#[test]
fn failed_parameter_sweep_restores_present_and_absent_entries() {
    for original in [Some(-3.0), None] {
        let mut circuit = Circuit::new("failed parameter sweep");
        add_probe(&mut circuit, "probe", 20.0, Some(2));
        let mut params = caller_parameters(original);
        let before = params.clone();

        let error = ParamSweepAnalysis::new()
            .sweep_param(&mut circuit, "GAIN", 1.0, 3.0, 3, &mut params)
            .unwrap_err();

        assert!(matches!(error, SpicError::Solver(_)), "{error}");
        assert_eq!(probe(&circuit, 0).stamped_temperatures.borrow().len(), 2);
        assert_eq!(params, before, "original GAIN entry: {original:?}");
    }
}

#[test]
fn successful_temperature_sweep_samples_then_restores_each_element() {
    let mut circuit = Circuit::new("successful temperature sweep");
    add_probe(&mut circuit, "cold", -5.0, None);
    add_probe(&mut circuit, "warm", 27.5, None);

    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 10.0, 50.0, 3)
        .unwrap();

    assert_eq!(result.step_values, [10.0, 30.0, 50.0]);
    for (sample, &temperature) in result.node_voltages.iter().zip(&result.step_values) {
        assert_voltage(sample[0], temperature);
        assert_voltage(sample[1], temperature);
    }
    for (index, original) in [(0, -5.0), (1, 27.5)] {
        let element = probe(&circuit, index);
        assert_eq!(*element.stamped_temperatures.borrow(), result.step_values);
        assert_eq!(element.get_temperature(), original, "{}", element.name);
    }

    let operating_point = DCAnalysis::new().run(&circuit).unwrap();
    assert_voltage(operating_point[0], -5.0);
    assert_voltage(operating_point[1], 27.5);
}

#[test]
fn temperature_sweep_restores_each_element_after_a_later_sample_fails() {
    let mut circuit = Circuit::new("failed temperature sweep");
    add_probe(&mut circuit, "cold", -5.0, None);
    add_probe(&mut circuit, "warm", 27.5, Some(2));

    let error = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 10.0, 50.0, 3)
        .unwrap_err();

    assert!(matches!(error, SpicError::Solver(_)), "{error}");
    for (index, original) in [(0, -5.0), (1, 27.5)] {
        let element = probe(&circuit, index);
        assert_eq!(*element.stamped_temperatures.borrow(), [10.0, 30.0]);
        assert_eq!(element.get_temperature(), original, "{}", element.name);
    }

    let operating_point = DCAnalysis::new().run(&circuit).unwrap();
    assert_voltage(operating_point[0], -5.0);
    assert_voltage(operating_point[1], 27.5);
}
