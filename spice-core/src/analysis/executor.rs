//! Bounded execution of independent sweep points in input order.

use crate::{Result, SpicError};
use rayon::{prelude::*, ThreadPool, ThreadPoolBuilder};

/// A reusable worker pool for AC solves and prepared DC parameter trials.
///
/// The default executes on the calling thread. Larger budgets use a private
/// Rayon pool. No global Rayon settings are changed. The budget sets the pool
/// size and the AC batch size per call. Result buffers still hold the full grid.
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

    /// Configured pool size, or one for execution on the caller thread.
    pub fn workers(&self) -> usize {
        self.pool
            .as_ref()
            .map_or(1, ThreadPool::current_num_threads)
    }

    // Parameter trials start from an immutable prepared netlist, so a worker
    // can pull a new job as soon as it finishes. Write directly to the final
    // preallocated slots. find_map_first selects by input order even if
    // multiple trials fail, and can stop work beyond a known failure.
    pub(crate) fn fill_trials<T, F>(
        &self,
        values: &[f64],
        rows: &mut Vec<T>,
        compute: F,
    ) -> Result<()>
    where
        T: Send + Default,
        F: Fn(f64) -> Result<T> + Sync + Send,
    {
        debug_assert!(rows.is_empty());
        let Some(pool) = &self.pool else {
            return self.map_into(values.iter().copied(), rows, compute);
        };
        rows.resize_with(values.len(), T::default);
        let failure = pool.install(|| {
            rows.par_iter_mut().zip(values.par_iter()).find_map_first(
                |(row, &value)| match compute(value) {
                    Ok(result) => {
                        *row = result;
                        None
                    }
                    Err(error) => Some(error),
                },
            )
        });
        failure.map_or(Ok(()), Err)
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
        // Dispatch each owned system as soon as it is stamped, so workers
        // can solve while the caller prepares later points. Each worker
        // writes one exclusive slot. Join before reading in input order.
        let compute = &compute;
        let mut slots = Vec::with_capacity(self.workers());
        slots.resize_with(self.workers(), || None);
        loop {
            pool.in_place_scope(|scope| {
                for (slot, item) in slots.iter_mut().zip(inputs.by_ref()) {
                    scope.spawn(move |_| *slot = Some(compute(item)));
                }
            });
            for slot in &mut slots {
                let Some(result) = slot.take() else {
                    return Ok(());
                };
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
