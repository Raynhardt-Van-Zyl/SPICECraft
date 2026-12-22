//! Bounded execution of independent sweep points in input order.

use crate::{Result, SpicError};
use rayon::{prelude::*, ThreadPool, ThreadPoolBuilder};
use std::ops::ControlFlow;

/// A reusable worker pool for AC solves, prepared DC parameter trials,
/// temperature steps and seeded Monte Carlo on unchanged prepared sessions.
///
/// The default executes on the calling thread. Larger budgets use a private
/// Rayon pool. No global Rayon settings are changed. The budget sets the pool
/// size and the AC batch size per call. Collecting APIs retain all rows.
/// A session can instead deliver AC rows incrementally with
/// [`SimulationSession::visit_ac`](crate::engine::SimulationSession::visit_ac).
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

    // Query all the test threads that could have run a factorization.
    // Individual slots may move between those threads.
    #[cfg(test)]
    pub(crate) fn take_factorization_counts(&self) -> (usize, usize) {
        use crate::solver::sparse_solver::take_factorization_counts;
        let Some(pool) = &self.pool else {
            return take_factorization_counts();
        };
        pool.broadcast(|_| take_factorization_counts())
            .into_iter()
            .fold((0, 0), |(s, n), (symbolic, numeric)| {
                (s + symbolic, n + numeric)
            })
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

    // Each Rayon job creates and drops its own mutable state on the same
    // thread, so S can contain non-Send devices. Limit splitting to amortize
    // setup while still allowing load balancing across nonlinear trials.
    pub(super) fn fill_indexed_trials<S, T: Send>(
        &self,
        rows: &mut [T],
        init: impl Fn() -> Result<S> + Sync + Send,
        compute: impl Fn(&mut S, usize) -> Result<T> + Sync + Send,
    ) -> Result<()> {
        let Some(pool) = &self.pool else {
            let mut state = init()?;
            for (trial, row) in rows.iter_mut().enumerate() {
                *row = compute(&mut state, trial)?;
            }
            return Ok(());
        };
        let min_len = (rows.len() / (2 * self.workers())).max(1);
        let failure = pool.install(|| {
            rows.par_iter_mut()
                .enumerate()
                .with_min_len(min_len)
                .map_init(
                    || None,
                    |slot, (trial, row)| -> Result<()> {
                        let state = match slot {
                            Some(state) => state,
                            None => slot.insert(init()?),
                        };
                        *row = compute(state, trial)?;
                        Ok(())
                    },
                )
                .find_map_first(Result::err)
        });
        failure.map_or(Ok(()), Err)
    }

    pub(crate) fn map_into<I, T, F>(&self, inputs: I, output: &mut Vec<T>, compute: F) -> Result<()>
    where
        I: Iterator,
        I::Item: Send,
        T: Send,
        F: Fn(I::Item) -> Result<T> + Sync + Send,
    {
        self.map_into_with_state(inputs, output, |_: &mut (), item| compute(item))
    }

    // Only owned work items cross the thread boundary. The iterator stays
    // on the caller, where it may borrow custom elements that are not Sync.
    // State belongs to a slot for one call. Rayon may schedule that slot
    // on different threads in successive batches.
    pub(crate) fn map_into_with_state<I, T, S, F>(
        &self,
        inputs: I,
        output: &mut Vec<T>,
        compute: F,
    ) -> Result<()>
    where
        I: Iterator,
        I::Item: Send,
        T: Send,
        S: Default + Send,
        F: Fn(&mut S, I::Item) -> Result<T> + Sync + Send,
    {
        self.visit_with_state(
            inputs,
            |row| {
                output.push(row);
                Ok(ControlFlow::Continue(()))
            },
            compute,
        )
        .map(|_| ())
    }

    // The compiled AC plan and all frequencies are ready before dispatch.
    // Enter the private pool once, then fork and join each bounded batch
    // inside the pool. Preserve slot state and check results in input order.
    pub(super) fn collect_batches<T, S, F>(
        &self,
        values: &[f64],
        output: &mut Vec<T>,
        compute: F,
    ) -> Result<()>
    where
        T: Send,
        S: Default + Send,
        F: Fn(&mut S, f64) -> Result<T> + Sync + Send,
    {
        let Some(pool) = &self.pool else {
            return self.map_into_with_state(values.iter().copied(), output, compute);
        };
        let workers = self.workers();
        pool.install(|| {
            let mut states = Vec::with_capacity(workers);
            states.resize_with(workers, S::default);
            let mut rows = Vec::with_capacity(workers);
            for batch in values.chunks(workers) {
                states
                    .par_iter_mut()
                    .zip(batch.par_iter())
                    .map(|(state, &value)| compute(state, value))
                    .collect_into_vec(&mut rows);
                for row in rows.drain(..) {
                    output.push(row?);
                }
            }
            Ok(())
        })
    }

    // Deliver each row on the caller thread. A break, callback failure, or
    // failed solve ends delivery before the next input or batch is polled.
    pub(crate) fn visit_with_state<I, T, S, F>(
        &self,
        mut inputs: I,
        mut visit: impl FnMut(T) -> Result<ControlFlow<()>>,
        compute: F,
    ) -> Result<ControlFlow<()>>
    where
        I: Iterator,
        I::Item: Send,
        T: Send,
        S: Default + Send,
        F: Fn(&mut S, I::Item) -> Result<T> + Sync + Send,
    {
        let Some(pool) = &self.pool else {
            let mut state = S::default();
            for item in inputs {
                if visit(compute(&mut state, item)?)?.is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
            return Ok(ControlFlow::Continue(()));
        };
        // Dispatch each owned system as soon as it is stamped, so workers
        // can solve while the caller prepares later points. Each worker
        // writes one exclusive slot. Join before reading in input order.
        let compute = &compute;
        let mut slots = Vec::with_capacity(self.workers());
        slots.resize_with(self.workers(), || (S::default(), None));
        loop {
            pool.in_place_scope(|scope| {
                for ((state, slot), item) in slots.iter_mut().zip(inputs.by_ref()) {
                    scope.spawn(move |_| *slot = Some(compute(state, item)));
                }
            });
            for (_, slot) in &mut slots {
                let Some(result) = slot.take() else {
                    return Ok(ControlFlow::Continue(()));
                };
                if visit(result?)?.is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, thread};

    #[test]
    fn indexed_jobs_reuse_non_send_state_and_keep_errors_in_trial_order() {
        use std::{
            rc::Rc,
            sync::atomic::{AtomicUsize, Ordering},
        };

        for workers in [1, 2, 4] {
            let pool = SweepExecutor::new(workers).unwrap();
            let setups = AtomicUsize::new(0);
            let init = || {
                setups.fetch_add(1, Ordering::Relaxed);
                Ok(Rc::new(thread::current().id()))
            };
            let mut rows = [0; 256];
            pool.fill_indexed_trials(&mut rows, init, |owner, trial| {
                assert_eq!(**owner, thread::current().id());
                Ok(trial)
            })
            .unwrap();
            assert_eq!(rows, std::array::from_fn(|i| i));
            assert!((1..=2 * workers).contains(&setups.load(Ordering::Relaxed)));

            let error = pool
                .fill_indexed_trials(&mut rows, init, |_, trial| {
                    if matches!(trial, 71 | 129 | 199) {
                        return Err(SpicError::Analysis(trial.to_string()));
                    }
                    Ok(trial)
                })
                .unwrap_err();
            assert!(matches!(error, SpicError::Analysis(message) if message == "71"));
        }
    }

    #[test]
    fn streaming_rows_live_for_at_most_one_batch() {
        use std::sync::Arc;
        for workers in [1, 4] {
            let executor = SweepExecutor::new(workers).unwrap();
            let lifetime = Arc::new(());
            for stop in [Some(10), None] {
                let mut count = 0;
                let status = executor
                    .visit_with_state(
                        0..103,
                        |(index, _row)| {
                            assert_eq!(count, index);
                            assert!(Arc::strong_count(&lifetime) <= 1 + workers);
                            count += 1;
                            if Some(count) == stop {
                                return Ok(ControlFlow::Break(()));
                            }
                            Ok(ControlFlow::Continue(()))
                        },
                        |_: &mut (), index| Ok((index, Arc::clone(&lifetime))),
                    )
                    .unwrap();
                assert_eq!(status.is_break(), stop.is_some());
                assert_eq!(count, stop.unwrap_or(103));
                assert_eq!(Arc::strong_count(&lifetime), 1);
            }
        }
    }

    #[test]
    fn slot_state_is_exclusive_across_batches_and_reset_after_a_failure() {
        for workers in [1, 3] {
            let executor = SweepExecutor::new(workers).unwrap();
            for fail in [true, false] {
                let mut output = Vec::new();
                let result =
                    executor.map_into_with_state(0..8, &mut output, |state: &mut Vec<usize>, i| {
                        assert_eq!(state.len(), i / workers);
                        if let Some(previous) = state.last() {
                            assert_eq!(*previous + workers, i);
                        }
                        state.push(i);
                        if fail && i >= 4 {
                            return Err(SpicError::Analysis(i.to_string()));
                        }
                        Ok(i)
                    });
                if fail {
                    assert!(matches!(result, Err(SpicError::Analysis(msg)) if msg == "4"));
                    assert_eq!(output, [0, 1, 2, 3]);
                } else {
                    result.unwrap();
                    assert_eq!(output, (0..8).collect::<Vec<_>>());
                }
            }
        }
    }

    #[test]
    fn collected_batches_keep_slot_state_and_stop_at_the_earliest_failed_batch() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let caller = thread::current().id();
        let values: Vec<_> = (0..11).map(f64::from).collect();
        for workers in [1, 3, 4] {
            let executor = SweepExecutor::new(workers).unwrap();
            for fail in [true, false] {
                let calls = AtomicUsize::new(0);
                let mut rows = Vec::new();
                let result = executor.collect_batches(
                    &values,
                    &mut rows,
                    |slot: &mut Option<usize>, value| {
                        let index = value as usize;
                        if workers == 1 {
                            assert_eq!(thread::current().id(), caller);
                        } else {
                            assert_ne!(thread::current().id(), caller);
                            assert_eq!(rayon::current_num_threads(), workers);
                        }
                        assert_eq!(slot.replace(index), index.checked_sub(workers));
                        calls.fetch_add(1, Ordering::Relaxed);
                        if fail && index >= 4 {
                            return Err(SpicError::Analysis(index.to_string()));
                        }
                        Ok(value)
                    },
                );
                if fail {
                    assert!(matches!(result, Err(SpicError::Analysis(msg)) if msg == "4"));
                    assert_eq!(rows, values[..4]);
                    assert_eq!(
                        calls.load(Ordering::Relaxed),
                        5_usize.div_ceil(workers) * workers
                    );
                } else {
                    result.unwrap();
                    assert_eq!(rows, values);
                    assert_eq!(calls.load(Ordering::Relaxed), values.len());
                }
            }
        }
    }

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
