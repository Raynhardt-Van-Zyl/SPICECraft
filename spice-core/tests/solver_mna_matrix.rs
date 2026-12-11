use spice_core::circuit::elements::{Resistor, VoltageSource};
use spice_core::circuit::Circuit;
use spice_core::solver::mna::MNAMatrix;

#[test]
fn mna_stamps_and_solves_simple_voltage_divider() {
    let mut circuit = Circuit::default();
    let vin = circuit.get_or_create_node("vin");
    let out = circuit.get_or_create_node("out");
    circuit.add_element(Box::new(VoltageSource::dc("V1", vin, 0, 10.0)));
    circuit.add_element(Box::new(Resistor::new("R1", vin, out, 1_000.0)));
    circuit.add_element(Box::new(Resistor::new("R2", out, 0, 1_000.0)));

    let mut matrix = MNAMatrix::stamp_dc(&circuit);
    let solution = matrix.solve_dc().unwrap();
    let nodes = matrix.node_solution(&solution);

    assert!((nodes[vin - 1] - 10.0).abs() < 1e-9);
    assert!((nodes[out - 1] - 5.0).abs() < 1e-6);
    assert!(matrix.branch_current_solution(&solution).contains_key("v1"));
}
