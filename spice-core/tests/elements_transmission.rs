use spice_core::circuit::elements::{
    Element, ElementType, LosslessTransmissionLine, LossyTransmissionLine,
};

#[test]
fn lossless_line_constructor_preserves_its_parameters() {
    let line = LosslessTransmissionLine::new("T1", 1, 0, 2, 0, 50.0, 1e-9);

    assert_eq!(line.element_type(), ElementType::LosslessTransmissionLine);
    assert_eq!(line.get_nodes(), vec![1, 0, 2, 0]);
    assert_eq!((line.z0, line.td), (50.0, 1e-9));
}

#[test]
fn lossy_line_constructor_preserves_distributed_parameters() {
    let line = LossyTransmissionLine::new("O1", 1, 0, 2, 0, 10.0, 1e-6, 1e-9, 1e-12, 2.0);

    assert_eq!(line.element_type(), ElementType::LossyTransmissionLine);
    assert_eq!(line.get_nodes(), vec![1, 0, 2, 0]);
    assert_eq!(line.length, 2.0);
    assert_eq!(line.r, 10.0);
}
