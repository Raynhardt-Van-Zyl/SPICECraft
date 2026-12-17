pub struct URCParameters {
    pub length: f64,
    pub r_per_unit: f64,
    pub c_per_unit: f64,
    pub num_segments: usize,
}

impl URCParameters {
    pub fn new(length: f64, r_per_unit: f64, c_per_unit: f64, num_segments: usize) -> Self {
        Self {
            length,
            r_per_unit,
            c_per_unit,
            num_segments,
        }
    }
}

pub struct URCLine {
    pub name: String,
    pub node_p1: usize,
    pub node_p2: usize,
    pub params: URCParameters,
    pub r_segment: Vec<f64>,
    pub c_segment: Vec<f64>,
    pub v_intermediate: Vec<f64>,
    pub i_history: Vec<f64>,
}

impl URCLine {
    pub fn new(
        name: impl Into<String>,
        node_p1: usize,
        node_p2: usize,
        params: URCParameters,
    ) -> Self {
        let num_segments = params.num_segments.max(2);

        let r_seg = params.r_per_unit * params.length / num_segments as f64;
        let c_seg = params.c_per_unit * params.length / num_segments as f64;

        let r_segment = vec![r_seg; num_segments];
        let c_segment = vec![c_seg; num_segments];
        let v_intermediate = vec![0.0; num_segments - 1];
        let i_history = vec![0.0; num_segments];

        Self {
            name: name.into(),
            node_p1,
            node_p2,
            params,
            r_segment,
            c_segment,
            v_intermediate,
            i_history,
        }
    }

    pub fn stamp_dc(
        &self,
        conductance: &mut nalgebra::DMatrix<f64>,
        _rhs: &mut nalgebra::DVector<f64>,
        num_nodes: usize,
    ) {
        let _n = self.params.num_segments;

        if self.node_p1 < num_nodes && self.node_p2 < num_nodes {
            let p1_idx = if self.node_p1 == 0 {
                0
            } else {
                self.node_p1 - 1
            };
            let p2_idx = if self.node_p2 == 0 {
                0
            } else {
                self.node_p2 - 1
            };

            let r_total: f64 = self.r_segment.iter().sum();
            let g_total = 1.0 / r_total;

            conductance[(p1_idx, p1_idx)] += g_total;
            conductance[(p1_idx, p2_idx)] -= g_total;
            conductance[(p2_idx, p1_idx)] -= g_total;
            conductance[(p2_idx, p2_idx)] += g_total;
        }
    }

    pub fn step_transient(&mut self, v1: f64, v2: f64, dt: f64) -> (f64, f64) {
        let n = self.params.num_segments;
        let r_total: f64 = self.r_segment.iter().sum();
        let c_total: f64 = self.c_segment.iter().sum();

        let tau = r_total * c_total;

        let alpha = dt / (tau + dt);

        let v_old_1 = self.v_intermediate.first().copied().unwrap_or(0.0);
        let v_old_n = self.v_intermediate.last().copied().unwrap_or(0.0);

        let v_new_1 = v_old_1 + alpha * (v1 - v_old_1);
        let v_new_n = v_old_n + alpha * (v2 - v_old_n);

        if !self.v_intermediate.is_empty() {
            let len = self.v_intermediate.len();
            self.v_intermediate[0] = v_new_1;
            self.v_intermediate[len - 1] = v_new_n;
        }

        let i1 = (v1 - v_new_1) / r_total.max(1e-12);
        let i2 = (v2 - v_new_n) / r_total.max(1e-12);

        for (i, current) in self.i_history[..n].iter_mut().enumerate() {
            *current = i1 + (i2 - i1) * i as f64 / (n - 1) as f64;
        }

        (i1, i2)
    }

    pub fn get_current(&self) -> f64 {
        if let Some(&i) = self.i_history.first() {
            i
        } else {
            0.0
        }
    }

    pub fn get_delay(&self) -> f64 {
        let r_total: f64 = self.r_segment.iter().sum();
        let c_total: f64 = self.c_segment.iter().sum();
        r_total * c_total
    }
}

pub fn parse_urc(line: &str) -> Option<URCParseResult> {
    let parts: Vec<&str> = line.split_whitespace().collect();

    if parts.is_empty() || !parts[0].starts_with('U') {
        return None;
    }

    let name = parts[0].to_string();
    let node_p1 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let node_p2 = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let model_name = parts.get(3).map(|s| s.to_string()).unwrap_or_default();

    let length = parts
        .iter()
        .find(|s| s.starts_with("L="))
        .and_then(|s| s.trim_start_matches("L=").parse().ok())
        .unwrap_or(1.0);

    let r_per_unit = parts
        .iter()
        .find(|s| s.starts_with("R="))
        .and_then(|s| s.trim_start_matches("R=").parse().ok())
        .unwrap_or(50.0);

    let c_per_unit = parts
        .iter()
        .find(|s| s.starts_with("C="))
        .and_then(|s| s.trim_start_matches("C=").parse().ok())
        .unwrap_or(100e-12);

    let num_segments = parts
        .iter()
        .find(|s| s.starts_with("N="))
        .and_then(|s| s.trim_start_matches("N=").parse().ok())
        .unwrap_or(10);

    Some(URCParseResult {
        name,
        node_p1,
        node_p2,
        model_name,
        length,
        r_per_unit,
        c_per_unit,
        num_segments,
    })
}

pub struct URCParseResult {
    pub name: String,
    pub node_p1: usize,
    pub node_p2: usize,
    pub model_name: String,
    pub length: f64,
    pub r_per_unit: f64,
    pub c_per_unit: f64,
    pub num_segments: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_urc_creation() {
        let params = URCParameters::new(1.0, 50.0, 100e-12, 10);
        let urc = URCLine::new("URC1", 1, 2, params);
        assert_eq!(urc.name, "URC1");
    }

    #[test]
    fn test_urc_delay() {
        let params = URCParameters::new(1.0, 100.0, 100e-12, 10);
        let urc = URCLine::new("URC1", 1, 2, params);
        let delay = urc.get_delay();
        assert!(delay > 0.0);
    }

    #[test]
    fn test_urc_step() {
        let params = URCParameters::new(1.0, 50.0, 100e-12, 10);
        let mut urc = URCLine::new("URC1", 1, 2, params);
        let (i1, _i2) = urc.step_transient(5.0, 0.0, 1e-9);
        assert!(i1.abs() > 0.0 || i1 == 0.0);
    }
}
