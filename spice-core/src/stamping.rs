//! Shared equation-system types used by device stamping and solver assembly.
//!
//! This module is intentionally outside `solver` so circuit/device code can
//! stamp equations without depending on solver internals.

use nalgebra::{DMatrix, DVector};
use num_complex::Complex64;
use std::collections::HashMap;

#[derive(Clone)]
pub struct EquationSystem {
    pub node_unknowns: usize,
    pub num_nodes: usize,
    pub matrix_entries: HashMap<(usize, usize), f64>,
    pub rhs: DVector<f64>,
    branch_currents: HashMap<String, usize>,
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
        }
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
        self.rhs = resize_real_vector(&self.rhs, self.num_nodes);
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
        }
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
        self.rhs = resize_complex_vector(&self.rhs, self.num_nodes);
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
            self.rhs = resize_complex_vector(&self.rhs, self.num_nodes);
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

fn resize_real_vector(vector: &DVector<f64>, len: usize) -> DVector<f64> {
    let mut resized = DVector::zeros(len);
    for idx in 0..vector.len().min(len) {
        resized[idx] = vector[idx];
    }
    resized
}

fn resize_complex_vector(vector: &DVector<Complex64>, len: usize) -> DVector<Complex64> {
    let mut resized = DVector::zeros(len);
    for idx in 0..vector.len().min(len) {
        resized[idx] = vector[idx];
    }
    resized
}
