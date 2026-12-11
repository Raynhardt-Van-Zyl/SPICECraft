use super::LogicLevel;

pub struct ADC {
    pub input_voltage: String,
    pub output_digital: String,
    pub vref_high: f64,
    pub vref_low: f64,
    pub resolution: usize,
    conversion_time: f64,
}

impl ADC {
    pub fn new(input_voltage: String, output_digital: String, resolution: usize) -> Self {
        Self {
            input_voltage,
            output_digital,
            vref_high: 5.0,
            vref_low: 0.0,
            resolution,
            conversion_time: 1e-6,
        }
    }

    pub fn convert(&self, voltage: f64) -> u32 {
        let range = self.vref_high - self.vref_low;
        let normalized = ((voltage - self.vref_low) / range).clamp(0.0, 1.0);
        (normalized * ((1 << self.resolution) as f64 - 1.0)).round() as u32
    }

    pub fn get_conversion_time(&self) -> f64 {
        self.conversion_time
    }
}

pub struct DAC {
    pub input_digital: String,
    pub output_voltage: String,
    pub vref_high: f64,
    pub vref_low: f64,
    pub resolution: usize,
    settling_time: f64,
}

impl DAC {
    pub fn new(input_digital: String, output_voltage: String, resolution: usize) -> Self {
        Self {
            input_digital,
            output_voltage,
            vref_high: 5.0,
            vref_low: 0.0,
            resolution,
            settling_time: 1e-6,
        }
    }

    pub fn convert(&self, digital_value: u32) -> f64 {
        let max_value = (1 << self.resolution) as f64 - 1.0;
        let normalized = digital_value as f64 / max_value;
        self.vref_low + normalized * (self.vref_high - self.vref_low)
    }

    pub fn get_settling_time(&self) -> f64 {
        self.settling_time
    }
}

pub struct VoltageComparator {
    pub input_p: String,
    pub input_n: String,
    pub output: String,
    pub propagation_delay: f64,
    pub output_high_voltage: f64,
    pub output_low_voltage: f64,
}

impl VoltageComparator {
    pub fn new(input_p: String, input_n: String, output: String) -> Self {
        Self {
            input_p,
            input_n,
            output,
            propagation_delay: 1e-7,
            output_high_voltage: 5.0,
            output_low_voltage: 0.0,
        }
    }

    pub fn evaluate(&self, vp: f64, vn: f64) -> LogicLevel {
        if vp > vn {
            LogicLevel::High
        } else {
            LogicLevel::Low
        }
    }

    pub fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct SchmittTrigger {
    pub input: String,
    pub output: String,
    pub high_threshold: f64,
    pub low_threshold: f64,
    pub propagation_delay: f64,
    current_state: LogicLevel,
}

impl SchmittTrigger {
    pub fn new(input: String, output: String) -> Self {
        Self {
            input,
            output,
            high_threshold: 3.5,
            low_threshold: 1.5,
            propagation_delay: 1e-9,
            current_state: LogicLevel::Low,
        }
    }

    pub fn evaluate(&mut self, input_voltage: f64) -> LogicLevel {
        match self.current_state {
            LogicLevel::Low => {
                if input_voltage >= self.high_threshold {
                    self.current_state = LogicLevel::High;
                }
            }
            LogicLevel::High => {
                if input_voltage <= self.low_threshold {
                    self.current_state = LogicLevel::Low;
                }
            }
            _ => {
                if input_voltage >= self.high_threshold {
                    self.current_state = LogicLevel::High;
                } else if input_voltage <= self.low_threshold {
                    self.current_state = LogicLevel::Low;
                }
            }
        }
        self.current_state.clone()
    }

    pub fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}
