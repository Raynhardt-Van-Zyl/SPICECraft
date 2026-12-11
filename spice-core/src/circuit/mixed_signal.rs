mod analog;
mod logic;
mod phase;
mod sequential;
mod simulator;
mod state_machine;

pub use analog::{SchmittTrigger, VoltageComparator, ADC, DAC};
pub use logic::{
    AndGate, Buffer, DigitalEvent, DigitalGate, DigitalNode, EventQueue, LogicLevel, NandGate,
    NorGate, NotGate, OrGate, XorGate,
};
pub use phase::PHSDetector;
pub use sequential::{DFlipFlop, JKFlipFlop, SRFlipFlop};
pub use simulator::{MixedSignalCoupling, MixedSignalSimulator};
pub use state_machine::{StateCondition, StateMachine, StateMachineState, StateTransition};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_logic_level_from_voltage() {
        assert_eq!(LogicLevel::from_voltage(5.0, 2.5, 2.5), LogicLevel::High);
        assert_eq!(LogicLevel::from_voltage(0.0, 2.5, 2.5), LogicLevel::Low);
        assert_eq!(LogicLevel::from_voltage(2.5, 2.5, 2.5), LogicLevel::Unknown);
    }

    #[test]
    fn test_and_gate() {
        let and_gate = AndGate::new(vec!["A".to_string(), "B".to_string()], "Y".to_string());
        assert_eq!(
            and_gate.evaluate(&[LogicLevel::High, LogicLevel::High]),
            LogicLevel::High
        );
        assert_eq!(
            and_gate.evaluate(&[LogicLevel::High, LogicLevel::Low]),
            LogicLevel::Low
        );
        assert_eq!(
            and_gate.evaluate(&[LogicLevel::Unknown, LogicLevel::High]),
            LogicLevel::Unknown
        );
    }

    #[test]
    fn test_or_gate() {
        let or_gate = OrGate::new(vec!["A".to_string(), "B".to_string()], "Y".to_string());
        assert_eq!(
            or_gate.evaluate(&[LogicLevel::Low, LogicLevel::Low]),
            LogicLevel::Low
        );
        assert_eq!(
            or_gate.evaluate(&[LogicLevel::High, LogicLevel::Low]),
            LogicLevel::High
        );
    }

    #[test]
    fn test_not_gate() {
        let not_gate = NotGate::new("A".to_string(), "Y".to_string());
        assert_eq!(not_gate.evaluate(&[LogicLevel::High]), LogicLevel::Low);
        assert_eq!(not_gate.evaluate(&[LogicLevel::Low]), LogicLevel::High);
    }

    #[test]
    fn test_event_queue() {
        let mut queue = EventQueue::new();
        queue.push_event(DigitalEvent {
            time: 1.0,
            node_name: "A".to_string(),
            new_value: LogicLevel::High,
        });
        queue.push_event(DigitalEvent {
            time: 0.5,
            node_name: "B".to_string(),
            new_value: LogicLevel::Low,
        });

        let evt = queue.pop_next_event().unwrap();
        assert_eq!(evt.time, 0.5);
    }

    #[test]
    fn test_adc_conversion() {
        let adc = ADC::new("VIN".to_string(), "DOUT".to_string(), 8);
        assert_eq!(adc.convert(2.5), 128);
        assert_eq!(adc.convert(5.0), 255);
        assert_eq!(adc.convert(0.0), 0);
    }

    #[test]
    fn test_dac_conversion() {
        let dac = DAC::new("DIN".to_string(), "VOUT".to_string(), 8);
        assert!((dac.convert(128) - 2.5).abs() < 0.1);
        assert!((dac.convert(255) - 5.0).abs() < 0.1);
        assert!((dac.convert(0) - 0.0).abs() < 0.1);
    }
}
