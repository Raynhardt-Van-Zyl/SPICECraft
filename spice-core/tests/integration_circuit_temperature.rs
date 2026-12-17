use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis},
    circuit::{
        elements::{Diode, BSIM3},
        Circuit, Element, ElementState, ElementType,
    },
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::any::Any;

const DEVICES: &str = "* Current-biased junctions and a MOSFET
    D1 d 0 DM
    Q1 q q 0 0 QM
    M1 m m 0 0 MM W=10u L=1u
    I1 0 d 1m
    I2 0 q 1m
    I3 0 m 100u
    .MODEL DM D(IS=1e-14)
    .MODEL QM NPN(IS=1e-15)
    .MODEL MM NMOS(VTO=0.7 KP=20u)";

fn temperatures(circuit: &Circuit) -> [f64; 3] {
    std::array::from_fn(|index| circuit.elements()[index].get_temperature())
}

#[test]
fn runtime_setting_agrees_with_the_sweep_and_persists_across_solves() {
    let mut circuit = parse_netlist(DEVICES).unwrap();
    assert_eq!(circuit.ambient_temperature_c(), None);
    assert_eq!(temperatures(&circuit), [27.; 3]);
    let nominal = DCAnalysis::new().run(&circuit).unwrap();
    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 27., 80., 2)
        .unwrap();
    assert_eq!(circuit.ambient_temperature_c(), None);
    assert_eq!(temperatures(&circuit), [27.; 3]);
    assert_eq!(nominal, result.node_voltages[0]);

    circuit.set_temperature(80.).unwrap();
    assert_eq!(circuit.ambient_temperature_c(), Some(80.));
    assert_eq!(temperatures(&circuit), [80.; 3]);
    let hot = DCAnalysis::new().run(&circuit).unwrap();
    assert_eq!(hot, result.node_voltages[1]);
    assert!(hot
        .iter()
        .zip(nominal.iter())
        .all(|(a, b)| (a - b).abs() > 1e-3));
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), hot);
}

#[test]
fn invalid_settings_and_unsupported_devices_leave_previous_state_intact() {
    let mut circuit = Circuit::default();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -273.15, -274.] {
        assert!(matches!(
            circuit.set_temperature(bad),
            Err(SpicError::Analysis(_))
        ));
        assert_eq!(circuit.ambient_temperature_c(), None);
    }
    circuit.set_temperature(35.).unwrap();
    let node = circuit.get_or_create_node("in");
    let id = circuit.add_element(Box::new(Diode::new("D1", node, 0)));
    assert_eq!(circuit.elements()[id].get_temperature(), 27.);
    circuit.add_element(Box::new(BSIM3::new("M1", node, node, 0, 0)));
    let error = circuit.set_temperature(90.).unwrap_err().to_string();
    assert!(
        error.contains("unsupported") && error.contains("M1"),
        "{error}"
    );
    assert_eq!(circuit.ambient_temperature_c(), Some(35.));
    assert_eq!(circuit.elements()[id].get_temperature(), 27.);
}

#[test]
fn success_model_failure_and_solver_failure_restore_ambient_and_local_overrides() {
    let mut circuit = parse_netlist(DEVICES).unwrap();
    circuit.set_temperature(40.).unwrap();
    circuit.elements_mut()[0].set_temperature(10.);
    circuit.elements_mut()[1].set_temperature(70.);
    let before = DCAnalysis::new().run(&circuit).unwrap();
    let check = |c: &Circuit| {
        assert_eq!(c.ambient_temperature_c(), Some(40.));
        assert_eq!(temperatures(c), [10., 70., 40.]);
        assert_eq!(DCAnalysis::new().run(c).unwrap(), before);
    };

    // PHI(T) becomes negative after both junction models accepted the change.
    let error = circuit.set_temperature(500.).unwrap_err().to_string();
    assert!(error.contains("M1"), "{error}");
    check(&circuit);
    let mut sweep = ParamSweepAnalysis::new();
    sweep.sweep_temp(&mut circuit, 15., 60., 3).unwrap();
    check(&circuit);
    let error = sweep.sweep_temp(&mut circuit, 20., 500., 2).unwrap_err();
    assert!(error.to_string().contains("M1"), "{error}");
    check(&circuit);
    sweep.inner.max_iterations = 1;
    assert!(matches!(
        sweep.sweep_temp(&mut circuit, 10., 50., 2),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    check(&circuit);
}

// This custom component uses a passive element type, whose default capabilities
// omit temperature. Its hooks must still be called during settings and sweeps.
struct Thermistor(f64);

impl Element for Thermistor {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }
    fn get_nodes(&self) -> Vec<usize> {
        vec![1, 0]
    }
    fn get_name(&self) -> &str {
        "Rth"
    }
    fn stamp_dc(&self, eq: &mut EquationSystem) {
        eq.add_matrix(0, 0, 1. / (100. + self.0));
    }
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}
    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_temperature(&self) -> f64 {
        self.0
    }
    fn set_temperature(&mut self, celsius: f64) {
        self.0 = celsius;
    }
}

#[test]
fn custom_temperature_hooks_work_for_otherwise_passive_elements() {
    let mut circuit = parse_netlist("I1 0 x 1m\n").unwrap();
    let id = circuit.add_element(Box::new(Thermistor(22.)));
    circuit.set_temperature(32.).unwrap();
    assert_eq!(circuit.elements()[id].get_temperature(), 32.);
    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 0., 25., 2)
        .unwrap();
    for (voltages, expected) in result.node_voltages.iter().zip([0.1, 0.125]) {
        assert!((voltages[0] - expected).abs() < 1e-9);
    }
    assert_eq!(circuit.elements()[id].get_temperature(), 32.);
    assert_eq!(circuit.ambient_temperature_c(), Some(32.));
}
