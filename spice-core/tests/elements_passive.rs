use spice_core::circuit::elements::{Capacitor, Element, ElementType, Inductor, Resistor};
use spice_core::stamping::{ComplexEquationSystem, EquationSystem};

#[test]
fn resistor_stamps_conductance_between_two_nodes() {
    let resistor = Resistor::new("R1", 1, 2, -1_000.0);
    let mut eq = EquationSystem::new(2);

    resistor.stamp_dc(&mut eq);

    assert_eq!(resistor.element_type(), ElementType::Resistor);
    // A negative resistance keeps its sign.
    assert_eq!(resistor.get_value(), -1_000.0);
    assert_eq!(eq.matrix_entries[&(0, 0)], -0.001);
    assert_eq!(eq.matrix_entries[&(1, 1)], -0.001);
    assert_eq!(eq.matrix_entries[&(0, 1)], 0.001);
    assert_eq!(eq.matrix_entries[&(1, 0)], 0.001);
}

#[test]
fn capacitor_is_dc_open_but_ac_admittance() {
    let capacitor = Capacitor::new("C1", 1, 0, 1e-6);
    let mut dc = EquationSystem::new(1);
    let mut ac = ComplexEquationSystem::new(1);

    capacitor.stamp_dc(&mut dc);
    capacitor.stamp_ac(&mut ac, 1_000.0);

    assert!(dc.matrix_entries.is_empty());
    assert_eq!(ac.matrix_entries[&(0, 0)].im, 1e-3);
}

#[test]
fn inductor_registers_branch_current_for_dc_short() {
    let inductor = Inductor::new("L1", 1, 0, 1e-3);
    let mut eq = EquationSystem::new(1);

    inductor.stamp_dc(&mut eq);

    assert_eq!(eq.branch_current_index("l1"), Some(1));
    assert_eq!(eq.matrix_entries[&(0, 1)], 1.0);
    assert_eq!(eq.matrix_entries[&(1, 0)], 1.0);
}

#[test]
fn resistor_temperature_changes_preserve_the_nominal_value() {
    let mut r = Resistor::new("R1", 1, 0, 1_000.);
    assert!(r.capabilities().supports_temperature);
    r.tc1 = 0.002;
    r.tc2 = 5e-6;
    r.tnom = 20.;
    for (celsius, expected) in [(85., 1151.125), (0., 962.), (20., 1000.)] {
        r.set_temperature(celsius);
        assert_eq!(r.get_temperature(), celsius);
        assert_eq!(r.get_value(), 1000.);
        assert!((r.effective_resistance() - expected).abs() < 1e-10);
        let mut ac = ComplexEquationSystem::new(1);
        r.stamp_ac(&mut ac, 100.);
        assert!((ac.matrix_entries[&(0, 0)].re - 1. / expected).abs() < 1e-16);
    }
}
