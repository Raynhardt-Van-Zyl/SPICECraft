use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct NodeTable {
    names: HashMap<String, usize>,
    indices: HashMap<usize, String>,
    voltages: Vec<f64>,
    next_index: usize,
}

impl NodeTable {
    pub fn new() -> Self {
        let mut table = Self {
            names: HashMap::new(),
            indices: HashMap::new(),
            voltages: vec![0.0],
            next_index: 1,
        };
        table.names.insert("0".to_string(), 0);
        table.indices.insert(0, "0".to_string());
        table
    }

    pub fn create(&mut self, name: &str) -> usize {
        if let Some(&idx) = self.names.get(name) {
            return idx;
        }
        let idx = self.next_index;
        self.names.insert(name.to_string(), idx);
        self.indices.insert(idx, name.to_string());
        self.voltages.push(0.0);
        self.next_index += 1;
        idx
    }

    pub fn get_or_create(&mut self, name: &str) -> usize {
        if let Some(&idx) = self.names.get(name) {
            idx
        } else {
            self.create(name)
        }
    }

    pub fn get(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    pub fn get_name(&self, idx: usize) -> Option<&str> {
        self.indices.get(&idx).map(|s| s.as_str())
    }

    pub fn get_voltage(&self, idx: usize) -> Option<f64> {
        self.voltages.get(idx).copied()
    }

    pub fn set_voltage(&mut self, idx: usize, voltage: f64) {
        if idx < self.voltages.len() {
            self.voltages[idx] = voltage;
        }
    }

    pub fn len(&self) -> usize {
        self.voltages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.voltages.len() <= 1
    }

    pub fn reserve(&mut self, additional: usize) {
        self.voltages.reserve(additional);
    }

    pub fn voltages_mut(&mut self) -> &mut [f64] {
        &mut self.voltages
    }

    pub fn voltages(&self) -> &[f64] {
        &self.voltages
    }
}

impl Default for NodeTable {
    fn default() -> Self {
        Self::new()
    }
}
