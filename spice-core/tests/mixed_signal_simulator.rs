use spice_core::circuit::{LogicLevel, MixedSignalCoupling, MixedSignalSimulator, NotGate};

#[test]
fn simulator_processes_scheduled_events_and_gate_outputs() {
    let mut simulator = MixedSignalSimulator::new();
    simulator.add_gate(Box::new(NotGate::new("a".into(), "y".into())));
    simulator.schedule_event(0.0, "a", LogicLevel::High);

    simulator.advance_time(1e-6);

    assert_eq!(
        simulator.get_digital_node("a").unwrap().current_value,
        LogicLevel::High
    );
    assert_eq!(
        simulator.get_digital_node("y").unwrap().current_value,
        LogicLevel::Low
    );
    assert_eq!(simulator.get_digital_voltage("y"), 0.0);
}

#[test]
fn coupling_translates_logic_level_to_analog_voltage() {
    let coupling = MixedSignalCoupling::new();

    assert_eq!(coupling.transfer_to_analog(LogicLevel::High, "out"), 5.0);
    assert_eq!(coupling.transfer_to_analog(LogicLevel::Unknown, "out"), 2.5);
}
