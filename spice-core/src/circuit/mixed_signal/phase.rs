use super::LogicLevel;

pub struct PHSDetector {
    pub name: String,
    pub input_a: String,
    pub input_b: String,
    pub output: String,
    last_a: LogicLevel,
    last_b: LogicLevel,
    count: u32,
}

impl PHSDetector {
    pub fn new(name: impl Into<String>, input_a: String, input_b: String, output: String) -> Self {
        Self {
            name: name.into(),
            input_a,
            input_b,
            output,
            last_a: LogicLevel::Low,
            last_b: LogicLevel::Low,
            count: 0,
        }
    }

    pub fn evaluate(&mut self, a: LogicLevel, b: LogicLevel) -> LogicLevel {
        let rising_a = self.last_a != LogicLevel::High && a == LogicLevel::High;
        let _rising_b = self.last_b != LogicLevel::High && b == LogicLevel::High;

        if rising_a {
            if b == LogicLevel::High {
                self.count = self.count.wrapping_add(1);
            }
        }

        self.last_a = a;
        self.last_b = b;

        if self.count % 2 == 0 {
            LogicLevel::High
        } else {
            LogicLevel::Low
        }
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.last_a = LogicLevel::Low;
        self.last_b = LogicLevel::Low;
    }
}
