use spice_core::circuit::elements::{
    Element, ElementType, LosslessTransmissionLine, LossyTransmissionLine,
};
use spice_core::stamping::EquationSystem;

#[test]
fn lossless_line_stamps_characteristic_conductance_at_ports() {
    let line = LosslessTransmissionLine::new("T1", 1, 0, 2, 0, 50.0, 1e-9);
    let mut eq = EquationSystem::new(2);

    line.stamp_dc(&mut eq);

    assert_eq!(line.element_type(), ElementType::LosslessTransmissionLine);
    assert_eq!(eq.matrix_entries[&(0, 0)], 0.02);
    assert_eq!(eq.matrix_entries[&(1, 1)], 0.02);
}

#[test]
fn lossy_line_constructor_preserves_distributed_parameters() {
    let line = LossyTransmissionLine::new("O1", 1, 0, 2, 0, 10.0, 1e-6, 1e-9, 1e-12, 2.0);

    assert_eq!(line.element_type(), ElementType::LossyTransmissionLine);
    assert_eq!(line.get_nodes(), vec![1, 0, 2, 0]);
    assert_eq!(line.length, 2.0);
    assert_eq!(line.r, 10.0);
}
