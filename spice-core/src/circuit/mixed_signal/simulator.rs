use super::{DigitalEvent, DigitalGate, DigitalNode, EventQueue, LogicLevel, ADC, DAC};
use std::sync::{Arc, Mutex};

pub struct MixedSignalSimulator {
    digital_nodes: Vec<DigitalNode>,
    event_queue: EventQueue,
    analog_to_digital: Vec<ADC>,
    digital_to_analog: Vec<DAC>,
    gates: Vec<Box<dyn DigitalGate>>,
    current_time: f64,
    _min_timestep: f64,
    max_timestep: f64,
}

impl MixedSignalSimulator {
    pub fn new() -> Self {
        Self {
            digital_nodes: Vec::new(),
            event_queue: EventQueue::new(),
            analog_to_digital: Vec::new(),
            digital_to_analog: Vec::new(),
            gates: Vec::new(),
            current_time: 0.0,
            _min_timestep: 1e-12,
            max_timestep: 1e-3,
        }
    }

    pub fn add_digital_node(&mut self, name: impl Into<String>) -> usize {
        let idx = self.digital_nodes.len();
        self.digital_nodes.push(DigitalNode::new(name));
        idx
    }

    pub fn add_gate(&mut self, gate: Box<dyn DigitalGate>) {
        for input in gate.get_inputs() {
            if !self.digital_nodes.iter().any(|n| n.name == input) {
                self.add_digital_node(input);
            }
        }
        let output = gate.get_output().to_string();
        if !self.digital_nodes.iter().any(|n| n.name == output) {
            self.add_digital_node(output);
        }
        self.gates.push(gate);
    }

    pub fn add_adc(&mut self, adc: ADC) {
        self.analog_to_digital.push(adc);
    }

    pub fn add_dac(&mut self, dac: DAC) {
        self.digital_to_analog.push(dac);
    }

    pub fn schedule_event(&mut self, time: f64, node: impl Into<String>, value: LogicLevel) {
        self.event_queue.push_event(DigitalEvent {
            time,
            node_name: node.into(),
            new_value: value,
        });
    }

    pub fn evaluate_gates(&mut self) {
        let gate_count = self.gates.len();
        let _node_count = self.digital_nodes.len();

        let mut input_values_list: Vec<Vec<LogicLevel>> = Vec::with_capacity(gate_count);

        for gate in &self.gates {
            let input_values: Vec<LogicLevel> = gate
                .get_inputs()
                .iter()
                .filter_map(|name| {
                    self.digital_nodes
                        .iter()
                        .find(|n| &n.name == name)
                        .map(|n| n.current_value.clone())
                })
                .collect();
            input_values_list.push(input_values);
        }

        let mut output_changes: Vec<(String, LogicLevel, f64)> = Vec::new();

        for (i, gate) in self.gates.iter().enumerate() {
            let input_values = &input_values_list[i];
            if input_values.len() == gate.get_inputs().len() {
                let output = gate.evaluate(input_values);
                let output_name = gate.get_output().to_string();
                let delay = gate.get_propagation_delay();

                if let Some(node) = self
                    .digital_nodes
                    .iter_mut()
                    .find(|n| n.name == output_name)
                {
                    if node.current_value != output {
                        output_changes.push((output_name, output, delay));
                    }
                }
            }
        }

        for (output_name, output, delay) in output_changes {
            if let Some(node) = self
                .digital_nodes
                .iter_mut()
                .find(|n| n.name == output_name)
            {
                node.set_value(output.clone(), self.current_time + delay);
            }
            self.schedule_event(self.current_time + delay, output_name, output);
        }
    }

    pub fn process_events(&mut self) {
        loop {
            let next_event_time = self.event_queue.peek_next_event().map(|e| e.time);
            if let Some(event_time) = next_event_time {
                if event_time > self.current_time + self.max_timestep {
                    break;
                }
            } else {
                break;
            }

            if let Some(evt) = self.event_queue.pop_next_event() {
                let event_time = evt.time;
                let node_name = evt.node_name.clone();
                let new_value = evt.new_value;

                if let Some(node) = self.digital_nodes.iter_mut().find(|n| n.name == node_name) {
                    node.set_value(new_value, event_time);
                }
                self.current_time = event_time;
                self.evaluate_gates();
            } else {
                break;
            }
        }
    }

    pub fn advance_time(&mut self, dt: f64) {
        self.current_time += dt;
        self.process_events();
    }

    pub fn get_digital_node(&self, name: &str) -> Option<&DigitalNode> {
        self.digital_nodes.iter().find(|n| n.name == name)
    }

    pub fn get_digital_voltage(&self, name: &str) -> f64 {
        self.digital_nodes
            .iter()
            .find(|n| n.name == name)
            .map(|n| n.get_voltage())
            .unwrap_or(0.0)
    }

    pub fn get_current_time(&self) -> f64 {
        self.current_time
    }
}

impl Default for MixedSignalSimulator {
    fn default() -> Self {
        Self::new()
    }
}

pub struct MixedSignalCoupling {
    pub simulator: Arc<Mutex<MixedSignalSimulator>>,
    pub analog_interface_nodes: Vec<String>,
}

impl MixedSignalCoupling {
    pub fn new() -> Self {
        Self {
            simulator: Arc::new(Mutex::new(MixedSignalSimulator::new())),
            analog_interface_nodes: Vec::new(),
        }
    }

    pub fn connect_analog_node(&mut self, node_name: impl Into<String>) {
        self.analog_interface_nodes.push(node_name.into());
    }

    pub fn transfer_to_digital(&self, voltage: f64, node_name: &str) {
        if let Ok(mut sim) = self.simulator.lock() {
            let current_time = sim.get_current_time();
            if let Some(digital_val) = sim.digital_nodes.iter().find(|n| n.name == node_name) {
                let logic_val = LogicLevel::from_voltage(
                    voltage,
                    digital_val.high_threshold,
                    digital_val.low_threshold,
                );
                let _ = digital_val;
                sim.schedule_event(current_time, node_name, logic_val);
            }
        }
    }

    pub fn transfer_to_analog(&self, digital_value: LogicLevel, _voltage_node: &str) -> f64 {
        match digital_value {
            LogicLevel::High => 5.0,
            LogicLevel::Low => 0.0,
            LogicLevel::Unknown => 2.5,
            LogicLevel::HighZ => 0.0,
        }
    }
}

impl Default for MixedSignalCoupling {
    fn default() -> Self {
        Self::new()
    }
}
