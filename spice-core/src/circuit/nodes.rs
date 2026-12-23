use std::{borrow::Cow, collections::HashMap};

/// Netlists call node 0 also `GND`, in any case. Tables of circuits built in
/// Rust keep exact names.
pub(crate) fn is_ground(name: &str) -> bool {
    name == "0" || name.eq_ignore_ascii_case("gnd")
}

#[derive(Debug, Clone)]
pub struct NodeTable {
    names: HashMap<String, usize>,
    display_names: Vec<Option<String>>,
    voltages: Vec<f64>,
    fold_ascii: bool,
}

impl NodeTable {
    pub fn new() -> Self {
        Self {
            names: HashMap::from([("0".to_owned(), 0)]),
            display_names: vec![Some("0".to_owned())],
            voltages: vec![0.0],
            fold_ascii: false,
        }
    }

    pub(super) fn for_netlist() -> Self {
        let mut table = Self::new();
        table.names.insert("gnd".to_owned(), 0);
        table.fold_ascii = true;
        table
    }

    fn key<'a>(&self, name: &'a str) -> Cow<'a, str> {
        if self.fold_ascii && name.as_bytes().iter().any(u8::is_ascii_uppercase) {
            Cow::Owned(name.to_ascii_lowercase())
        } else {
            Cow::Borrowed(name)
        }
    }

    // Forward references need an index before the first terminal using
    // this net is assembled. Only that terminal sets the reported spelling.
    pub(super) fn reserve_index(&mut self, name: &str) -> usize {
        let key = self.key(name);
        if let Some(&idx) = self.names.get(key.as_ref()) {
            return idx;
        }
        let idx = self.voltages.len();
        self.names.insert(key.into_owned(), idx);
        self.display_names.push(None);
        self.voltages.push(0.0);
        idx
    }

    pub fn create(&mut self, name: &str) -> usize {
        let idx = self.reserve_index(name);
        self.display_names[idx].get_or_insert_with(|| name.to_owned());
        idx
    }

    pub fn get_or_create(&mut self, name: &str) -> usize {
        self.create(name)
    }

    pub fn get(&self, name: &str) -> Option<usize> {
        self.names.get(self.key(name).as_ref()).copied()
    }

    pub fn get_name(&self, idx: usize) -> Option<&str> {
        self.display_names.get(idx)?.as_deref()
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
