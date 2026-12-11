use super::LogicLevel;

#[derive(Debug, Clone, PartialEq)]
pub enum StateMachineState {
    State0,
    State1,
    State2,
    State3,
    State4,
    State5,
    State6,
    State7,
}

pub struct StateMachine {
    pub name: String,
    pub current_state: StateMachineState,
    pub inputs: Vec<String>,
    pub output: String,
    pub state_transitions: Vec<StateTransition>,
}

#[derive(Debug, Clone)]
pub struct StateTransition {
    pub from_state: StateMachineState,
    pub to_state: StateMachineState,
    pub condition: StateCondition,
}

#[derive(Debug, Clone)]
pub enum StateCondition {
    AllHigh,
    AllLow,
    AnyHigh,
    AnyLow,
    Pattern(Vec<LogicLevel>),
}

impl StateMachine {
    pub fn new(name: impl Into<String>, inputs: Vec<String>, output: String) -> Self {
        Self {
            name: name.into(),
            current_state: StateMachineState::State0,
            inputs,
            output,
            state_transitions: Vec::new(),
        }
    }

    pub fn add_transition(&mut self, transition: StateTransition) {
        self.state_transitions.push(transition);
    }

    pub fn evaluate(&mut self, input_values: &[LogicLevel]) -> LogicLevel {
        for transition in &self.state_transitions {
            if transition.from_state == self.current_state
                && self.check_condition(&transition.condition, input_values)
            {
                self.current_state = transition.to_state.clone();
                break;
            }
        }
        self.get_output_value()
    }

    fn check_condition(&self, condition: &StateCondition, inputs: &[LogicLevel]) -> bool {
        match condition {
            StateCondition::AllHigh => inputs.iter().all(|v| *v == LogicLevel::High),
            StateCondition::AllLow => inputs.iter().all(|v| *v == LogicLevel::Low),
            StateCondition::AnyHigh => inputs.iter().any(|v| *v == LogicLevel::High),
            StateCondition::AnyLow => inputs.iter().any(|v| *v == LogicLevel::Low),
            StateCondition::Pattern(pattern) => {
                inputs.len() == pattern.len()
                    && inputs.iter().zip(pattern.iter()).all(|(a, b)| a == b)
            }
        }
    }

    fn get_output_value(&self) -> LogicLevel {
        match self.current_state {
            StateMachineState::State0 => LogicLevel::Low,
            StateMachineState::State1 => LogicLevel::High,
            _ => LogicLevel::Unknown,
        }
    }

    pub fn reset(&mut self) {
        self.current_state = StateMachineState::State0;
    }
}
