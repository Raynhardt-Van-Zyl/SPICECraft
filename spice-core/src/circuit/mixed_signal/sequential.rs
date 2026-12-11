use super::LogicLevel;

pub struct DFlipFlop {
    pub d: String,
    pub clk: String,
    pub q: String,
    pub qn: String,
    propagation_delay: f64,
    last_clk_value: LogicLevel,
    q_state: LogicLevel,
}

impl DFlipFlop {
    pub fn new(d: String, clk: String, q: String, qn: String) -> Self {
        Self {
            d,
            clk,
            q: q.clone(),
            qn,
            propagation_delay: 1e-9,
            last_clk_value: LogicLevel::Low,
            q_state: LogicLevel::Low,
        }
    }

    pub fn evaluate(&mut self, d_val: LogicLevel, clk_val: LogicLevel) -> (LogicLevel, LogicLevel) {
        if self.last_clk_value == LogicLevel::Low && clk_val == LogicLevel::High {
            self.q_state = d_val;
        }
        self.last_clk_value = clk_val;
        (self.q_state.clone(), self.q_state.not())
    }

    pub fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct JKFlipFlop {
    pub j: String,
    pub k: String,
    pub clk: String,
    pub q: String,
    pub qn: String,
    propagation_delay: f64,
    last_clk_value: LogicLevel,
    q_state: LogicLevel,
}

impl JKFlipFlop {
    pub fn new(j: String, k: String, clk: String, q: String, qn: String) -> Self {
        Self {
            j,
            k,
            clk,
            q: q.clone(),
            qn,
            propagation_delay: 1e-9,
            last_clk_value: LogicLevel::Low,
            q_state: LogicLevel::Low,
        }
    }

    pub fn evaluate(
        &mut self,
        j_val: LogicLevel,
        k_val: LogicLevel,
        clk_val: LogicLevel,
    ) -> (LogicLevel, LogicLevel) {
        if self.last_clk_value == LogicLevel::Low && clk_val == LogicLevel::High {
            match (&j_val, &k_val) {
                (LogicLevel::High, LogicLevel::Low) => self.q_state = LogicLevel::High,
                (LogicLevel::Low, LogicLevel::High) => self.q_state = LogicLevel::Low,
                (LogicLevel::High, LogicLevel::High) => self.q_state = self.q_state.not(),
                _ => {}
            }
        }
        self.last_clk_value = clk_val;
        (self.q_state.clone(), self.q_state.not())
    }

    pub fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}

pub struct SRFlipFlop {
    pub s: String,
    pub r: String,
    pub q: String,
    pub qn: String,
    propagation_delay: f64,
    q_state: LogicLevel,
}

impl SRFlipFlop {
    pub fn new(s: String, r: String, q: String, qn: String) -> Self {
        Self {
            s,
            r,
            q: q.clone(),
            qn,
            propagation_delay: 1e-9,
            q_state: LogicLevel::Low,
        }
    }

    pub fn evaluate(&mut self, s_val: LogicLevel, r_val: LogicLevel) -> (LogicLevel, LogicLevel) {
        match (&s_val, &r_val) {
            (LogicLevel::High, LogicLevel::Low) => self.q_state = LogicLevel::High,
            (LogicLevel::Low, LogicLevel::High) => self.q_state = LogicLevel::Low,
            (LogicLevel::Low, LogicLevel::Low) => {}
            (LogicLevel::High, LogicLevel::High) => self.q_state = LogicLevel::Unknown,
            _ => {}
        }
        (self.q_state.clone(), self.q_state.not())
    }

    pub fn get_propagation_delay(&self) -> f64 {
        self.propagation_delay
    }
}
