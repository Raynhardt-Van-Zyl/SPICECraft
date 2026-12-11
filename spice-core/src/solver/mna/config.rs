#[derive(Debug, Clone)]
pub struct SolverConfig {
    pub sparse_threshold: usize,
    pub use_sparse: bool,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            sparse_threshold: 100,
            use_sparse: true,
        }
    }
}

impl SolverConfig {
    pub fn new(sparse_threshold: usize) -> Self {
        Self {
            sparse_threshold,
            use_sparse: true,
        }
    }

    pub fn with_sparse_disabled(self) -> Self {
        Self {
            use_sparse: false,
            ..self
        }
    }

    pub fn should_use_sparse(&self, n: usize) -> bool {
        self.use_sparse && n >= self.sparse_threshold
    }
}
