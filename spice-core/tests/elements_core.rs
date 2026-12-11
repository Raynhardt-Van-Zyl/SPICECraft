use spice_core::circuit::elements::{Element, ElementType, Resistor, VoltageSource};

#[test]
fn element_trait_exposes_type_name_nodes_and_value() {
    let resistor = Resistor::new("Rload", 2, 0, 470.0);
    let element: &dyn Element = &resistor;

    assert_eq!(element.element_type(), ElementType::Resistor);
    assert_eq!(element.get_name(), "Rload");
    assert_eq!(element.get_nodes(), vec![2, 0]);
    assert_eq!(element.get_value(), 470.0);
    assert!(element.capabilities().supports_scalar_value_mutation);
    assert!(element.as_any().downcast_ref::<Resistor>().is_some());

    let source = VoltageSource::dc("V1", 2, 0, 5.0);
    let capabilities = source.capabilities();
    assert_eq!(source.element_type(), ElementType::VoltageSource);
    assert!(capabilities.requires_branch_current);
    assert!(capabilities.supports_scalar_value_mutation);
}
