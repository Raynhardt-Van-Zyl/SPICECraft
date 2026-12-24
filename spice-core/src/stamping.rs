//! Shared equation-system types used by device stamping and solver assembly.
//!
//! This module is intentionally outside `solver` so circuit/device code can
//! stamp equations without depending on solver internals.

use nalgebra::{DMatrix, DVector};
use num_complex::Complex64;
use std::collections::HashMap;

/// Nodes behind the series resistances of the transistors in one circuit.
/// Private nodes take the numbers after the last public node, in element
/// order. A terminal without resistance keeps its public node.
#[derive(Clone, Default)]
pub(crate) struct IntrinsicNodes {
    /// Element id, public terminals and intrinsic terminals (C, B, E).
    devices: Vec<(usize, [usize; 3], [usize; 3])>,
    public: usize,
    private: usize,
}

impl IntrinsicNodes {
    /// `public` counts the public nodes with ground.
    pub fn new(public: usize) -> Self {
        Self {
            devices: Vec::new(),
            public,
            private: 0,
        }
    }

    /// Give each terminal with a series resistance its own private node.
    pub fn add(&mut self, id: usize, terminals: [usize; 3], resistive: [bool; 3]) {
        let mut nodes = terminals;
        for (node, resistive) in nodes.iter_mut().zip(resistive) {
            if resistive {
                *node = self.public + self.private;
                self.private += 1;
            }
        }
        self.devices.push((id, terminals, nodes));
    }

    pub fn private_count(&self) -> usize {
        self.private
    }

    /// Nodes of one element. The devices are in element order.
    pub fn of(&self, id: usize) -> Option<[usize; 3]> {
        let index = self.devices.binary_search_by_key(&id, |d| d.0).ok()?;
        Some(self.devices[index].2)
    }

    /// The private nodes in ascending order, each as its element id, the
    /// position of its terminal and the public node of that terminal.
    pub fn private_terminals(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.devices.iter().flat_map(|&(id, terminals, nodes)| {
            let pins = nodes.into_iter().zip(terminals).enumerate();
            pins.filter(|&(_, (node, _))| node >= self.public)
                .map(move |(position, (_, terminal))| (id, position, terminal))
        })
    }
}

#[derive(Clone)]
pub struct EquationSystem {
    pub node_unknowns: usize,
    pub num_nodes: usize,
    pub matrix_entries: HashMap<(usize, usize), f64>,
    pub rhs: DVector<f64>,
    branch_currents: HashMap<String, usize>,
    intrinsic: IntrinsicNodes,
}

impl EquationSystem {
    pub(crate) const GMIN: f64 = 1e-12;

    pub fn new(num_nodes: usize) -> Self {
        Self {
            node_unknowns: num_nodes,
            num_nodes,
            matrix_entries: HashMap::new(),
            rhs: DVector::zeros(num_nodes),
            branch_currents: HashMap::new(),
            intrinsic: IntrinsicNodes::default(),
        }
    }

    /// Add the private nodes of transistors with series resistances, right
    /// after the public nodes. They have no public name and no ground shunt.
    pub(crate) fn reserve_intrinsic_nodes(&mut self, devices: IntrinsicNodes) {
        self.num_nodes += devices.private;
        resize_rhs(&mut self.rhs, self.num_nodes);
        self.intrinsic = devices;
    }

    /// Unknowns before this one are node voltages, public or private.
    pub(crate) fn voltage_unknowns(&self) -> usize {
        self.node_unknowns + self.intrinsic.private
    }

    /// Collector, base and emitter behind the series resistances of an element.
    pub(crate) fn intrinsic_nodes(&self, id: usize) -> Option<[usize; 3]> {
        self.intrinsic.of(id)
    }

    /// Voltages at the intrinsic terminals of every transistor that has them.
    pub(crate) fn intrinsic_voltages(&self, solution: &DVector<f64>) -> HashMap<usize, [f64; 3]> {
        let voltage = |node: usize| node.checked_sub(1).map_or(0.0, |index| solution[index]);
        let devices = self.intrinsic.devices.iter();
        devices
            .map(|&(id, _, nodes)| (id, nodes.map(voltage)))
            .collect()
    }

    pub fn register_branch_current(&mut self, name: &str) -> usize {
        let key = name.to_ascii_lowercase();
        if let Some(&idx) = self.branch_currents.get(&key) {
            return idx;
        }

        let idx = self.add_auxiliary_unknown();
        self.branch_currents.insert(key, idx);
        idx
    }

    pub(crate) fn add_auxiliary_unknown(&mut self) -> usize {
        let idx = self.num_nodes;
        self.num_nodes += 1;
        resize_rhs(&mut self.rhs, self.num_nodes);
        idx
    }

    pub fn branch_current_index(&self, name: &str) -> Option<usize> {
        self.branch_currents
            .get(&name.to_ascii_lowercase())
            .copied()
    }

    pub fn branch_current_solution(&self, solution: &DVector<f64>) -> HashMap<String, f64> {
        self.branch_currents
            .iter()
            .filter_map(|(name, &idx)| {
                solution
                    .get(idx)
                    .copied()
                    .map(|value| (name.clone(), value))
            })
            .collect()
    }

    pub fn node_solution(&self, solution: &DVector<f64>) -> DVector<f64> {
        solution
            .rows(0, self.node_unknowns.min(solution.len()))
            .into_owned()
    }

    pub fn add_matrix(&mut self, row: usize, col: usize, val: f64) {
        if row < self.num_nodes && col < self.num_nodes {
            let entry = self.matrix_entries.entry((row, col)).or_insert(0.0);
            *entry += val;
            if *entry == 0.0 {
                self.matrix_entries.remove(&(row, col));
            }
        }
    }

    pub fn add_rhs(&mut self, row: usize, val: f64) {
        if row < self.num_nodes {
            self.rhs[row] += val;
        }
    }

    /// Stamp a capacitor companion with current G * (Vp - Vn) - history.
    pub(crate) fn stamp_capacitor(&mut self, p: usize, n: usize, g: f64, history: f64) {
        self.stamp_norton(p, n, g, history);
    }

    /// Parallel conductance and a current source flowing from n to p.
    pub(crate) fn stamp_norton(&mut self, p: usize, n: usize, g: f64, injection: f64) {
        if p == n {
            return;
        }
        if p > 0 {
            self.add_matrix(p - 1, p - 1, g);
            self.add_rhs(p - 1, injection);
        }
        if n > 0 {
            self.add_matrix(n - 1, n - 1, g);
            self.add_rhs(n - 1, -injection);
        }
        if p > 0 && n > 0 {
            self.add_matrix(p - 1, n - 1, -g);
            self.add_matrix(n - 1, p - 1, -g);
        }
    }

    pub fn add_gmin_shunts(&mut self) {
        for idx in 0..self.node_unknowns {
            self.add_matrix(idx, idx, Self::GMIN);
        }
    }

    pub fn dense_matrix(&self) -> DMatrix<f64> {
        let mut matrix = DMatrix::zeros(self.num_nodes, self.num_nodes);
        for (&(row, col), &value) in &self.matrix_entries {
            matrix[(row, col)] = value;
        }
        matrix
    }

    pub fn sparse_entries(&self) -> impl Iterator<Item = (usize, usize, f64)> + '_ {
        self.matrix_entries
            .iter()
            .map(|(&(row, col), &value)| (row, col, value))
    }
}

pub struct ComplexEquationSystem {
    pub node_unknowns: usize,
    pub num_nodes: usize,
    pub matrix_entries: HashMap<(usize, usize), Complex64>,
    pub rhs: DVector<Complex64>,
    branch_currents: HashMap<String, usize>,
    diode_anodes: HashMap<usize, usize>,
    intrinsic: IntrinsicNodes,
}

impl ComplexEquationSystem {
    const GMIN: f64 = 1e-12;

    pub fn new(num_nodes: usize) -> Self {
        Self {
            node_unknowns: num_nodes,
            num_nodes,
            matrix_entries: HashMap::new(),
            rhs: DVector::zeros(num_nodes),
            branch_currents: HashMap::new(),
            diode_anodes: HashMap::new(),
            intrinsic: IntrinsicNodes::default(),
        }
    }

    /// Use the layout of the real system, with private nodes before branches.
    pub(crate) fn reserve_intrinsic_nodes(&mut self, devices: IntrinsicNodes) {
        self.num_nodes += devices.private;
        resize_rhs(&mut self.rhs, self.num_nodes);
        self.intrinsic = devices;
    }

    /// Unknowns before this one are node voltages, public or private.
    pub(crate) fn voltage_unknowns(&self) -> usize {
        self.node_unknowns + self.intrinsic.private
    }

    /// Collector, base and emitter behind the series resistances of an element.
    pub(crate) fn intrinsic_nodes(&self, id: usize) -> Option<[usize; 3]> {
        self.intrinsic.of(id)
    }

    pub fn register_branch_current(&mut self, name: &str) -> usize {
        let key = name.to_ascii_lowercase();
        if let Some(&idx) = self.branch_currents.get(&key) {
            return idx;
        }

        let idx = self.allocate_branch();
        self.branch_currents.insert(key, idx);
        idx
    }

    /// Add a matrix-only port without reserving a user-visible device name.
    pub(crate) fn allocate_branch(&mut self) -> usize {
        let idx = self.num_nodes;
        self.num_nodes += 1;
        resize_rhs(&mut self.rhs, self.num_nodes);
        idx
    }

    /// Append private diode voltages in element order after named branches.
    /// They need neither a public vector name nor a ground shunt.
    pub(crate) fn register_diode_anodes(&mut self, ids: impl Iterator<Item = usize>) {
        for id in ids {
            self.num_nodes += 1;
            self.diode_anodes.insert(id, self.num_nodes);
        }
        if self.rhs.len() != self.num_nodes {
            resize_rhs(&mut self.rhs, self.num_nodes);
        }
    }

    /// One-based node number, compatible with circuit terminals and ports.
    pub(crate) fn diode_anode(&self, id: usize) -> Option<usize> {
        self.diode_anodes.get(&id).copied()
    }

    pub fn branch_current_index(&self, name: &str) -> Option<usize> {
        self.branch_currents
            .get(&name.to_ascii_lowercase())
            .copied()
    }

    pub fn branch_current_solution(
        &self,
        solution: &DVector<Complex64>,
    ) -> HashMap<String, Complex64> {
        self.branch_currents
            .iter()
            .filter_map(|(name, &idx)| solution.get(idx).map(|&value| (name.clone(), value)))
            .collect()
    }

    pub fn node_solution(&self, solution: &DVector<Complex64>) -> DVector<Complex64> {
        solution
            .rows(0, self.node_unknowns.min(solution.len()))
            .into_owned()
    }

    pub fn add_matrix(&mut self, row: usize, col: usize, val: Complex64) {
        if row < self.num_nodes && col < self.num_nodes {
            let entry = self
                .matrix_entries
                .entry((row, col))
                .or_insert_with(|| Complex64::new(0.0, 0.0));
            *entry += val;
            if *entry == Complex64::new(0.0, 0.0) {
                self.matrix_entries.remove(&(row, col));
            }
        }
    }

    pub(crate) fn stamp_capacitor(&mut self, p: usize, n: usize, susceptance: f64) {
        self.stamp_admittance(p, n, Complex64::new(0.0, susceptance));
    }

    pub(crate) fn stamp_admittance(&mut self, p: usize, n: usize, y: Complex64) {
        if p == n {
            return;
        }
        if p > 0 {
            self.add_matrix(p - 1, p - 1, y);
        }
        if n > 0 {
            self.add_matrix(n - 1, n - 1, y);
        }
        if p > 0 && n > 0 {
            self.add_matrix(p - 1, n - 1, -y);
            self.add_matrix(n - 1, p - 1, -y);
        }
    }

    pub fn add_rhs(&mut self, row: usize, val: Complex64) {
        if row < self.num_nodes {
            self.rhs[row] += val;
        }
    }

    pub fn add_gmin_shunts(&mut self) {
        for idx in 0..self.node_unknowns {
            self.add_matrix(idx, idx, Complex64::new(Self::GMIN, 0.0));
        }
    }

    pub fn dense_matrix(&self) -> DMatrix<Complex64> {
        let mut matrix = DMatrix::zeros(self.num_nodes, self.num_nodes);
        for (&(row, col), &value) in &self.matrix_entries {
            matrix[(row, col)] = value;
        }
        matrix
    }

    pub fn sparse_entries(&self) -> impl Iterator<Item = (usize, usize, Complex64)> + '_ {
        self.matrix_entries
            .iter()
            .map(|(&(row, col), &value)| (row, col, value))
    }
}

// DVector::extend keeps the backing Vec's spare capacity and updates the row
// count immediately, including when a custom stamp adds a branch mid-assembly.
fn resize_rhs<T: nalgebra::Scalar + Default>(rhs: &mut DVector<T>, len: usize) {
    if len >= rhs.len() {
        rhs.extend(std::iter::repeat_n(T::default(), len - rhs.len()));
    } else {
        // Only possible if a caller replaced the public RHS or dimension.
        rhs.resize_vertically_mut(len, T::default());
    }
}
