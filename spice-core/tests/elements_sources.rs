use spice_core::circuit::elements::{
    CurrentSource, Element, ElementType, SourceWaveform, VoltageSource,
};
use spice_core::stamping::EquationSystem;

#[test]
fn voltage_source_stamps_registered_ideal_branch() {
    let source = VoltageSource::dc("V1", 1, 0, 5.0);
    let mut eq = EquationSystem::new(1);
    let branch = eq.register_branch_current("v1");

    source.stamp_dc(&mut eq);

    assert_eq!(source.element_type(), ElementType::VoltageSource);
    assert_eq!(branch, 1);
    assert_eq!(eq.rhs[branch], 5.0);
    assert_eq!(eq.matrix_entries[&(0, branch)], 1.0);
}

#[test]
fn current_source_pushes_current_from_positive_to_negative_node() {
    let source = CurrentSource::new("I1", 1, 2, 0.002);
    let mut eq = EquationSystem::new(2);

    source.stamp_dc(&mut eq);

    assert_eq!(source.element_type(), ElementType::CurrentSource);
    assert_eq!(eq.rhs[0], -0.002);
    assert_eq!(eq.rhs[1], 0.002);
}

#[test]
fn transient_voltage_source_uses_waveform_value() {
    let mut source = VoltageSource::dc("V1", 1, 0, 0.0);
    source.waveform = Some(SourceWaveform::Pulse {
        initial: 0.0,
        pulsed: 5.0,
        delay: 0.0,
        rise: 0.0,
        fall: 0.0,
        width: 1e-6,
        period: 2e-6,
    });
    let mut eq = EquationSystem::new(1);
    let branch = eq.register_branch_current("v1");
    let mut state = spice_core::circuit::elements::ElementState::new();
    state.time = 0.5e-6;

    source.stamp_transient(&mut eq, 1e-9, &state);

    assert_eq!(eq.rhs[branch], 5.0);
}
