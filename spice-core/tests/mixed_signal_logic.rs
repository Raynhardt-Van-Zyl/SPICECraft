use spice_core::circuit::{
    AndGate, DigitalEvent, DigitalGate, DigitalNode, EventQueue, LogicLevel, XorGate,
};

#[test]
fn digital_node_tracks_previous_value_and_stability_time() {
    let mut node = DigitalNode::new("clk");

    node.set_value(LogicLevel::Low, 1.0);
    node.set_value(LogicLevel::High, 2.0);

    assert_eq!(node.previous_value, LogicLevel::Low);
    assert_eq!(node.current_value, LogicLevel::High);
    assert_eq!(node.get_voltage(), 5.0);
    assert!(node.is_stable(3.5, 1.0));
    assert!(!node.is_stable(2.5, 1.0));
}

#[test]
fn event_queue_orders_and_filters_events() {
    let mut queue = EventQueue::new();
    queue.push_event(DigitalEvent {
        time: 2.0,
        node_name: "b".into(),
        new_value: LogicLevel::Low,
    });
    queue.push_event(DigitalEvent {
        time: 1.0,
        node_name: "a".into(),
        new_value: LogicLevel::High,
    });
    queue.push_event(DigitalEvent {
        time: 1.0,
        node_name: "b".into(),
        new_value: LogicLevel::High,
    });

    assert_eq!(queue.get_events_at_time(1.0).len(), 2);
    queue.remove_events_at_node("b");
    let event = queue.pop_next_event().unwrap();
    assert_eq!(event.node_name, "a");
    assert!(queue.is_empty());
}

#[test]
fn logic_gates_propagate_unknowns_and_xor_parity() {
    let and_gate = AndGate::new(vec!["a".into(), "b".into()], "y".into());
    let xor_gate = XorGate::new(vec!["a".into(), "b".into(), "c".into()], "x".into());

    assert_eq!(
        and_gate.evaluate(&[LogicLevel::High, LogicLevel::Unknown]),
        LogicLevel::Unknown
    );
    assert_eq!(
        xor_gate.evaluate(&[LogicLevel::High, LogicLevel::Low, LogicLevel::High]),
        LogicLevel::Low
    );
    assert_eq!(
        xor_gate.evaluate(&[LogicLevel::High, LogicLevel::Low, LogicLevel::Low]),
        LogicLevel::High
    );
}
