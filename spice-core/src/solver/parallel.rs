pub struct ParallelDeviceEvaluator {
    num_threads: usize,
}

impl Default for ParallelDeviceEvaluator {
    fn default() -> Self {
        Self::new()
    }
}

impl ParallelDeviceEvaluator {
    pub fn new() -> Self {
        let num_threads = rayon::current_num_threads();
        Self { num_threads }
    }

    pub fn with_threads(num_threads: usize) -> Self {
        Self { num_threads }
    }

    pub fn num_threads(&self) -> usize {
        self.num_threads
    }

    pub fn should_parallelize(&self, item_count: usize) -> bool {
        item_count >= 100
    }

    pub fn optimal_chunk_size(&self, total_items: usize) -> usize {
        (total_items / self.num_threads).max(1)
    }
}

pub struct ParallelMatrixSolver {
    _num_threads: usize,
}

impl Default for ParallelMatrixSolver {
    fn default() -> Self {
        Self::new()
    }
}

impl ParallelMatrixSolver {
    pub fn new() -> Self {
        let num_threads = rayon::current_num_threads();
        Self {
            _num_threads: num_threads,
        }
    }

    pub fn matrix_vector_mult_parallel(
        &self,
        matrix: &[f64],
        vector: &[f64],
        n: usize,
    ) -> Vec<f64> {
        let mut result = vec![0.0; n];
        for i in 0..n {
            for j in 0..n {
                result[i] += matrix[i * n + j] * vector[j];
            }
        }
        result
    }
}

#[derive(Debug, Clone)]
pub enum ExprOp {
    AddScalar(f64),
    MulScalar(f64),
    Square,
    Sqrt,
    Exp,
    Ln,
}

pub fn parallel_reduce<T, F, R>(data: &[T], identity: R, op: F) -> R
where
    T: Send + Sync + Clone,
    R: Send + Clone,
    F: Fn(R, T) -> R + Send + Sync,
{
    data.iter()
        .cloned()
        .fold(identity.clone(), |acc, x| op(acc, x))
}

pub struct ThreadPoolConfig {
    pub num_workers: usize,
    pub stack_size: Option<usize>,
    pub thread_name_prefix: Option<String>,
}

impl Default for ThreadPoolConfig {
    fn default() -> Self {
        Self {
            num_workers: rayon::current_num_threads(),
            stack_size: None,
            thread_name_prefix: None,
        }
    }
}

impl ThreadPoolConfig {
    pub fn new(num_workers: usize) -> Self {
        Self {
            num_workers,
            ..Default::default()
        }
    }

    pub fn with_stack_size(mut self, size: usize) -> Self {
        self.stack_size = Some(size);
        self
    }

    pub fn with_thread_name_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.thread_name_prefix = Some(prefix.into());
        self
    }
}

pub fn create_thread_pool(config: ThreadPoolConfig) -> rayon::ThreadPool {
    let mut builder = rayon::ThreadPoolBuilder::new().num_threads(config.num_workers);

    if let Some(stack_size) = config.stack_size {
        builder = builder.stack_size(stack_size);
    }

    if let Some(ref prefix) = config.thread_name_prefix {
        let prefix_clone = prefix.clone();
        builder = builder.thread_name(move |idx| format!("{}-{}", prefix_clone, idx));
    }

    builder.build().expect("Failed to create thread pool")
}

pub fn create_global_thread_pool(num_workers: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(num_workers)
        .thread_name(|idx| format!("spice-worker-{}", idx))
        .build()
        .expect("Failed to create thread pool")
}

pub struct ParallelEvaluator {
    enabled: bool,
}

impl Default for ParallelEvaluator {
    fn default() -> Self {
        Self::new()
    }
}

impl ParallelEvaluator {
    pub fn new() -> Self {
        Self { enabled: true }
    }

    pub fn with_enabled(enabled: bool) -> Self {
        Self { enabled }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn should_parallelize(&self, item_count: usize) -> bool {
        self.enabled && item_count >= 100
    }

    pub fn optimal_chunk_size(&self, total_items: usize) -> usize {
        let threads = rayon::current_num_threads();
        (total_items / threads).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parallel_evaluator() {
        let eval = ParallelDeviceEvaluator::new();
        assert!(eval.num_threads() > 0);
    }

    #[test]
    fn test_parallel_matrix_solver() {
        let solver = ParallelMatrixSolver::new();
        assert!(solver._num_threads > 0);
    }

    #[test]
    fn test_parallel_reduce() {
        let data = vec![1, 2, 3, 4, 5];
        let sum = parallel_reduce(&data, 0, |acc, x| acc + x);
        assert_eq!(sum, 15);
    }

    #[test]
    fn test_thread_pool_config() {
        let config = ThreadPoolConfig::new(4);
        assert_eq!(config.num_workers, 4);
    }

    #[test]
    fn test_parallel_evaluator_threshold() {
        let eval = ParallelEvaluator::new();
        assert!(!eval.should_parallelize(50));
        assert!(eval.should_parallelize(100));
        assert!(eval.should_parallelize(1000));
    }
}
