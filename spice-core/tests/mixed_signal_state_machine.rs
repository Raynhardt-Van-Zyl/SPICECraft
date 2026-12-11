use spice_core::circuit::{
    LogicLevel, StateCondition, StateMachine, StateMachineState, StateTransition,
};

#[test]
fn state_machine_applies_first_matching_transition() {
    let mut sm = StateMachine::new("fsm", vec!["a".into(), "b".into()], "y".into());
    sm.add_transition(StateTransition {
        from_state: StateMachineState::State0,
        to_state: StateMachineState::State1,
        condition: StateCondition::Pattern(vec![LogicLevel::High, LogicLevel::Low]),
    });
    sm.add_transition(StateTransition {
        from_state: StateMachineState::State1,
        to_state: StateMachineState::State2,
        condition: StateCondition::AllLow,
    });

    assert_eq!(
        sm.evaluate(&[LogicLevel::High, LogicLevel::Low]),
        LogicLevel::High
    );
    assert_eq!(sm.current_state, StateMachineState::State1);
    assert_eq!(
        sm.evaluate(&[LogicLevel::Low, LogicLevel::Low]),
        LogicLevel::Unknown
    );
    sm.reset();
    assert_eq!(sm.current_state, StateMachineState::State0);
}
