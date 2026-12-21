//! Bounded execution of independent sweep points in input order.

use crate::{Result, SpicError};
use rayon::{prelude::*, ThreadPool, ThreadPoolBuilder};

/// A reusable worker pool for AC solves and prepared DC parameter trials.
///
/// The default executes on the calling thread. Larger budgets use a private
/// Rayon pool. No global Rayon settings are changed. A budget limits the
/// number of in-flight points, not the size of the returned result vectors.
#[derive(Default)]
pub struct SweepExecutor {
    pool: Option<ThreadPool>,
}

impl SweepExecutor {
    /// Upper bound on explicit parallelism for a single executor.
    pub const MAX_WORKERS: usize = 256;

    /// Create a serial executor (one worker) or a local pool. Invalid budgets
    /// and OS thread creation failures are returned as analysis errors.
    pub fn new(workers: usize) -> Result<Self> {
        if !(1..=Self::MAX_WORKERS).contains(&workers) {
            return Err(SpicError::Analysis(format!(
                "sweep workers must be in 1..={}",
                Self::MAX_WORKERS
            )));
        }
        if workers == 1 {
            return Ok(Self::default());
        }
        let pool = ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|n| format!("spice-sweep-{n}"))
            .build()
            .map_err(|e| SpicError::Analysis(format!("could not start sweep workers: {e}")))?;
        Ok(Self { pool: Some(pool) })
    }

    /// Maximum number of independent points dispatched in a batch.
    pub fn workers(&self) -> usize {
        self.pool
            .as_ref()
            .map_or(1, ThreadPool::current_num_threads)
    }

    // Only owned work items cross the thread boundary. The iterator stays
    // on the caller, where it may borrow custom elements that are not Sync.
    pub(crate) fn map_into<I, T, F>(
        &self,
        mut inputs: I,
        output: &mut Vec<T>,
        compute: F,
    ) -> Result<()>
    where
        I: Iterator,
        I::Item: Send,
        T: Send,
        F: Fn(I::Item) -> Result<T> + Sync + Send,
    {
        let Some(pool) = &self.pool else {
            for item in inputs {
                output.push(compute(item)?);
            }
            return Ok(());
        };
        // Reuse both buffers across batches. Collecting results with an
        // indexed iterator preserves the first error in sweep order, even
        // when later points fail faster. A failed sweep drops its output.
        let workers = self.workers();
        let mut batch = Vec::with_capacity(workers);
        let mut completed = Vec::with_capacity(workers);
        loop {
            batch.extend(inputs.by_ref().take(workers));
            if batch.is_empty() {
                return Ok(());
            }
            pool.install(|| {
                batch
                    .par_drain(..)
                    .map(&compute)
                    .collect_into_vec(&mut completed);
            });
            for result in completed.drain(..) {
                output.push(result?);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, thread};

    #[test]
    fn serial_execution_stops_immediately_without_leaving_the_caller() {
        let caller = thread::current().id();
        let mut output = Vec::new();
        let consumed = Cell::new(0);
        let result = SweepExecutor::default().map_into(
            (0..5).inspect(|_| consumed.set(consumed.get() + 1)),
            &mut output,
            |i| {
                assert_eq!(thread::current().id(), caller);
                if i == 1 {
                    return Err(SpicError::SingularMatrix);
                }
                Ok(i)
            },
        );
        assert!(matches!(result, Err(SpicError::SingularMatrix)));
        assert_eq!(consumed.get(), 2);
    }

    #[test]
    fn local_pool_preserves_order_and_bounds_speculative_work() {
        let pool = SweepExecutor::new(3).unwrap();
        let caller = thread::current().id();
        let consumed = Cell::new(0);
        let mut output = Vec::new();
        let result = pool.map_into(
            (0..50).inspect(|_| {
                assert_eq!(thread::current().id(), caller);
                consumed.set(consumed.get() + 1);
            }),
            &mut output,
            |i| {
                assert_ne!(thread::current().id(), caller);
                assert_eq!(rayon::current_num_threads(), 3);
                if i >= 4 {
                    return Err(SpicError::Analysis(i.to_string()));
                }
                Ok(i)
            },
        );
        assert!(matches!(result, Err(SpicError::Analysis(msg)) if msg == "4"));
        assert_eq!(consumed.get(), 6);
        // Reuse the same pool after the failed batch, with a short final batch.
        output.clear();
        pool.map_into(0..8, &mut output, Ok).unwrap();
        assert_eq!(output, (0..8).collect::<Vec<_>>());
    }
}
