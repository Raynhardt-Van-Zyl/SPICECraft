//! Isolate the cost of registering N named branches after N node voltages.
//! To compare with the parent revision checked out at `../before`, run from
//! the workspace root and copy just this test to the other checkout.
//!
//! ```sh
//! cp spice-core/tests/branch_registration.rs ../before/spice-core/tests/
//! (cd ../before && cargo test --locked --release --test branch_registration -- --ignored --nocapture)
//! cargo test --locked --release --test branch_registration -- --ignored --nocapture
//! ```

use spice_core::stamping::{ComplexEquationSystem, EquationSystem};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn measure<T>(
    kind: &str,
    names: &[String],
    new: impl Fn(usize) -> T,
    register: impl Fn(&mut T, &str) -> usize,
    capacity: impl Fn(&T) -> usize,
) {
    let n = names.len();
    // Measure RHS capacity changes during warmup, outside the timing loop.
    // The previous implementation replaced the vector N times and copied
    // N*N + N*(N-1)/2 entries from the previous right-hand sides.
    let mut system = new(n);
    let mut growths = 0;
    for (i, name) in names.iter().enumerate() {
        let before = capacity(&system);
        assert_eq!(register(&mut system, name), n + i);
        growths += usize::from(capacity(&system) != before);
    }
    drop(system);

    let mut samples = [Duration::ZERO; 9];
    for sample in &mut samples {
        let mut system = new(n);
        let start = Instant::now();
        for name in names {
            register(&mut system, name);
        }
        black_box(&system);
        *sample = start.elapsed();
    }
    samples.sort_unstable();
    let median_us = samples[samples.len() / 2].as_secs_f64() * 1e6;
    println!("{kind}, N={n}, RHS capacity changes={growths}, median={median_us:.3} us");
}

#[test]
#[ignore = "manual release benchmark"]
fn register_named_branches() {
    for n in [512, 2048, 8192] {
        let names: Vec<_> = (0..n).map(|i| format!("V{i}")).collect();
        measure(
            "real",
            &names,
            EquationSystem::new,
            EquationSystem::register_branch_current,
            |eq| eq.rhs.data.as_vec().capacity(),
        );
        measure(
            "complex",
            &names,
            ComplexEquationSystem::new,
            ComplexEquationSystem::register_branch_current,
            |eq| eq.rhs.data.as_vec().capacity(),
        );
    }
}
