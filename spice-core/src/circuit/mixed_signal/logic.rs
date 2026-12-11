use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq)]
pub enum LogicLevel {
    Low,
    High,
    Unknown,
    HighZ,
}

impl LogicLevel {
    pub fn from_voltage(voltage: f64, high_threshold: f64, low_threshold: f64) -> Self {
        if voltage > high_threshold {
            LogicLevel::High
        } else if voltage < low_threshold {
            LogicLevel::Low
        } else {
            LogicLevel::Unknown
        }
    }

    pub fn to_voltage(&self) -> f64 {
        match self {
            LogicLevel::High => 5.0,
            LogicLevel::Low => 0.0,
            LogicLevel::Unknown => 2.5,
            LogicLevel::HighZ => 0.0,
        }
    }

    pub fn not(&self) -> Self {
        match self {
            LogicLevel::Low => LogicLevel::High,
            LogicLevel::High => LogicLevel::Low,
            LogicLevel::Unknown => LogicLevel::Unknown,
            LogicLevel::HighZ => LogicLevel::HighZ,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DigitalEvent {
    pub time: f64,
    pub node_name: String,
    pub new_value: LogicLevel,
}

pub struct EventQueue {
    events: VecDeque<DigitalEvent>,
}

impl EventQueue {
    pub fn new() -> Self {
        Self {
            events: VecDeque::new(),
        }
    }

    pub fn push_event(&mut self, event: DigitalEvent) {
        let idx = self
            .events
            .binary_search_by(|e| {
                e.time
                    .partial_cmp(&event.time)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or_else(|e| e);

        if idx >= self.events.len() {
            self.events.push_back(event);
        } else {
            self.events.insert(idx, event);
        }
    }

    pub fn pop_next_event(&mut self) -> Option<DigitalEvent> {
        self.events.pop_front()
    }

    pub fn peek_next_event(&self) -> Option<&DigitalEvent> {
        self.events.front()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn get_events_at_time(&self, time: f64) -> Vec<DigitalEvent> {
        self.events
            .iter()
            .filter(|e| (e.time - time).abs() < 1e-12)
            .cloned()
            .collect()
    }

    pub fn remove_events_at_node(&mut self, node_name: &str) {
        self.events.retain(|e| e.node_name != node_name);
    }
}

impl Default for EventQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct DigitalNode {
    pub name: String,
    pub current_value: LogicLevel,
    pub previous_value: LogicLevel,
    pub last_change_time: f64,
    pub rise_time: f64,
    pub fall_time: f64,
    pub high_threshold: f64,
    pub low_threshold: f64,
}

impl DigitalNode {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            current_value: LogicLevel::Unknown,
            previous_value: LogicLevel::Unknown,
            last_change_time: 0.0,
            rise_time: 1e-9,
            fall_time: 1e-9,
            high_threshold: 2.5,
            low_threshold: 2.5,
        }
    }

    pub fn set_value(&mut self, value: LogicLevel, time: f64) {
        if value != self.current_value {
            self.previous_value = self.current_value.clone();
            self.current_value = value;
            self.last_change_time = time;
        }
    }

    pub fn get_voltage(&self) -> f64 {
        match self.current_value {
            LogicLevel::High => 5.0,
            LogicLevel::Low => 0.0,
            LogicLevel::Unknown => 2.5,
            LogicLevel::HighZ => 0.0,
        }
    }

    pub fn is_stable(&self, time: f64, stability_time: f64) -> bool {
        time - self.last_change_time >= stability_time
    }
}

pub trait DigitalGate: Send + Sync {
    fn get_inputs(&self) -> Vec<String>;
    fn get_output(&self) -> &str;
    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel;
    fn get_propagation_delay(&self) -> f64;
}

pub struct AndGate {
    inputs: Vec<String>,
    output: String,
    propagation_delay: f64,
}

impl AndGate {
    pub fn new(inputs: Vec<String>, output: String) -> Self {
        Self {
            inputs,
            output,
            propagation_delay: 1e-9,
        }
    }

    pub fn with_delay(mut self, delay: f64) -> Self {
        self.propagation_delay = delay;
        self
    }
}

impl DigitalGate for AndGate {
    fn get_inputs(&self) -> Vec<String> {
        self.inputs.clone()
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        if inputs.iter().any(|i| *i == LogicLevel::Unknown) {
            return LogicLevel::Unknown;
        }
        if inputs.iter().all(|i| *i == LogicLevel::High) {
            LogicLevel::High
        } else {
            LogicLevel::Low
        }
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct OrGate {
    inputs: Vec<String>,
    output: String,
    propagation_delay: f64,
}

impl OrGate {
    pub fn new(inputs: Vec<String>, output: String) -> Self {
        Self {
            inputs,
            output,
            propagation_delay: 1e-9,
        }
    }

    pub fn with_delay(mut self, delay: f64) -> Self {
        self.propagation_delay = delay;
        self
    }
}

impl DigitalGate for OrGate {
    fn get_inputs(&self) -> Vec<String> {
        self.inputs.clone()
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        if inputs.iter().any(|i| *i == LogicLevel::Unknown) {
            if inputs.iter().any(|i| *i == LogicLevel::High) {
                return LogicLevel::High;
            }
            return LogicLevel::Unknown;
        }
        if inputs.iter().any(|i| *i == LogicLevel::High) {
            LogicLevel::High
        } else {
            LogicLevel::Low
        }
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct NotGate {
    input: String,
    output: String,
    propagation_delay: f64,
}

impl NotGate {
    pub fn new(input: String, output: String) -> Self {
        Self {
            input,
            output,
            propagation_delay: 1e-9,
        }
    }
}

impl DigitalGate for NotGate {
    fn get_inputs(&self) -> Vec<String> {
        vec![self.input.clone()]
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        inputs[0].not()
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct NandGate {
    inputs: Vec<String>,
    output: String,
    propagation_delay: f64,
}

impl NandGate {
    pub fn new(inputs: Vec<String>, output: String) -> Self {
        Self {
            inputs,
            output,
            propagation_delay: 1e-9,
        }
    }
}

impl DigitalGate for NandGate {
    fn get_inputs(&self) -> Vec<String> {
        self.inputs.clone()
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        if inputs.iter().any(|i| *i == LogicLevel::Unknown) {
            return LogicLevel::Unknown;
        }
        if inputs.iter().all(|i| *i == LogicLevel::High) {
            LogicLevel::Low
        } else {
            LogicLevel::High
        }
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct NorGate {
    inputs: Vec<String>,
    output: String,
    propagation_delay: f64,
}

impl NorGate {
    pub fn new(inputs: Vec<String>, output: String) -> Self {
        Self {
            inputs,
            output,
            propagation_delay: 1e-9,
        }
    }
}

impl DigitalGate for NorGate {
    fn get_inputs(&self) -> Vec<String> {
        self.inputs.clone()
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        if inputs.iter().any(|i| *i == LogicLevel::Unknown) {
            if inputs.iter().any(|i| *i == LogicLevel::Low) {
                return LogicLevel::Unknown;
            }
            return LogicLevel::Unknown;
        }
        if inputs.iter().all(|i| *i == LogicLevel::Low) {
            LogicLevel::High
        } else {
            LogicLevel::Low
        }
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct XorGate {
    inputs: Vec<String>,
    output: String,
    propagation_delay: f64,
}

impl XorGate {
    pub fn new(inputs: Vec<String>, output: String) -> Self {
        Self {
            inputs,
            output,
            propagation_delay: 1e-9,
        }
    }
}

impl DigitalGate for XorGate {
    fn get_inputs(&self) -> Vec<String> {
        self.inputs.clone()
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        if inputs.iter().any(|i| *i == LogicLevel::Unknown) {
            return LogicLevel::Unknown;
        }
        let high_count = inputs.iter().filter(|i| **i == LogicLevel::High).count();
        if high_count % 2 == 1 {
            LogicLevel::High
        } else {
            LogicLevel::Low
        }
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct Buffer {
    input: String,
    output: String,
    propagation_delay: f64,
}

impl Buffer {
    pub fn new(input: String, output: String) -> Self {
        Self {
            input,
            output,
            propagation_delay: 1e-9,
        }
    }
}

impl DigitalGate for Buffer {
    fn get_inputs(&self) -> Vec<String> {
        vec![self.input.clone()]
    }

    fn get_output(&self) -> &str {
        &self.output
    }

    fn evaluate(&self, inputs: &[LogicLevel]) -> LogicLevel {
        inputs[0].clone()
    }

    fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}
