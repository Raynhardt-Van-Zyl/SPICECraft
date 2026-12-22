//! Manual serial timings and sparse workspace requirements for the compiled solver.
use super::*;
use crate::circuit::elements::VoltageSource;
use crate::solver::mna::real_residual::{ac_correction_rhs, verify_ac_candidate};
use std::{alloc::Layout, f64::consts::TAU, hint::black_box, time::Instant};

/// Median time per call. Exclude destruction of the returned object.
fn micros<T>(mut run: impl FnMut() -> T) -> f64 {
    black_box(run());
    let mut samples = [0.; 21];
    for sample in &mut samples {
        let start = Instant::now();
        let output = black_box(run());
        *sample = start.elapsed().as_secs_f64() * 1e6;
        drop(output);
    }
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn ladder(n: usize) -> Circuit {
    let mut circuit = Circuit::new("RC profile");
    let mut previous = circuit.get_or_create_node("in");
    circuit.add_element(Box::new(VoltageSource::ac("V1", previous, 0, 1., 0.)));
    for i in 0..n - 2 {
        let node = circuit.get_or_create_node(&format!("n{i}"));
        circuit.add_element(Box::new(Resistor::new(
            format!("R{i}"),
            previous,
            node,
            1000.,
        )));
        circuit.add_element(Box::new(Capacitor::new(
            format!("C{i}"),
            node,
            0,
            1e-6 / (n * n) as f64,
        )));
        previous = node;
    }
    circuit
}

#[test]
#[ignore = "manual release profile, see benchmarks/ac_layout.md"]
fn profile_compiled_ac() {
    let omega = TAU * 1000.;
    println!("n,slots,compile_us,cold_stamp_us,symbolic_us,update_us,numeric_us,solve_us,verify_us,extra_correction_us");
    for n in [100, 512, 1024, 4096] {
        let circuit = ladder(n);
        let plan = AcPlan::compile(&circuit).unwrap();
        let values = plan.coefficients(omega).unwrap();
        let point = Point {
            plan: &plan,
            values: &values,
        };
        let solve = plan.columns.factor_ac(&values).unwrap();
        let mut solution = solve(point.rhs());
        verify_ac_candidate(&point, &mut solution).unwrap();
        let mut cold = MNAMatrixComplex::stamp_ac(&circuit, omega);
        assert_eq!(solution, cold.solve_ac().unwrap());
        // The fixture has a tridiagonal resistor ladder and two branch
        // incidence entries. Check that the layout grows linearly.
        assert_eq!(values.len(), 3 * n - 3);
        assert_eq!(plan.reactive_slots.len(), n - 2);

        let compile = micros(|| AcPlan::compile(&circuit).unwrap());
        let cold_stamp = micros(|| MNAMatrixComplex::stamp_ac(&circuit, omega));
        let symbolic = micros(|| plan.columns.reanalyze().unwrap());
        let update = micros(|| plan.coefficients(omega).unwrap());
        let numeric = micros(|| plan.columns.factor_ac(&values).unwrap());
        let triangular = micros(|| solve(point.rhs()));
        let verify = micros(|| verify_ac_candidate(&point, &mut solution).unwrap());
        // This is an isolated cost probe. The accepted solution above did
        // not require the kernel to take an extra correction step.
        let correction = micros(|| {
            let residual = ac_correction_rhs(&point, &solution).unwrap();
            &solution + solve(&residual)
        });
        println!("{n},{},{compile:.2},{cold_stamp:.2},{symbolic:.2},{update:.2},{numeric:.2},{triangular:.2},{verify:.2},{correction:.2}", values.len());
    }
}

/// faer's high-level LU hides its symbolic object. Repeat its public symbolic
/// analysis with the same defaults to query the two temporary buffer layouts.
/// Neither request includes the storage owned by the numeric factors.
fn scratch(columns: &CachedSymbolic) -> [Layout; 2] {
    let symbolic = faer::sparse::linalg::lu::factorize_symbolic_lu(
        columns.profile_pattern(),
        Default::default(),
    )
    .unwrap();
    let par = faer::get_global_parallelism();
    [
        symbolic
            .factorize_numeric_lu_scratch::<Complex64>(par, Default::default())
            .layout()
            .unwrap(),
        symbolic
            .solve_in_place_scratch::<Complex64>(1, par)
            .layout()
            .unwrap(),
    ]
}

#[test]
#[ignore = "manual release profile, see benchmarks/ac_layout.md"]
fn profile_ac_workspace() {
    println!(
        "n,hz,plan_slots,active_nnz,csc_bytes,numeric_bytes,numeric_align,solve_bytes,solve_align"
    );
    for n in [100, 512, 1024, 4096] {
        let mut circuit = ladder(n);
        // Add two off-diagonal slots that vanish at DC. Both diagonals
        // already have resistor entries, so they remain active.
        let first = circuit.get_or_create_node("n0");
        let last = circuit.get_or_create_node(&format!("n{}", n - 3));
        circuit.add_element(Box::new(Capacitor::new("Cbridge", first, last, 1e-12)));
        let plan = AcPlan::compile(&circuit).unwrap();
        let slots = plan.base.len();
        assert_eq!(slots, 3 * n - 1);
        for hz in [0, 1000] {
            let omega = TAU * f64::from(hz);
            // Use a clean workspace per point so the cache can only contain
            // columns from this factorization, never an earlier DC fallback.
            let mut workspace = SparseSolver::default();
            let solution = plan.solve(omega, &mut workspace).unwrap();
            let mut fresh = SparseSolver::default();
            let mut stamp = MNAMatrixComplex::stamp_ac(&circuit, omega);
            assert_eq!(solution, stamp.solve_ac_with_workspace(&mut fresh).unwrap());

            assert_eq!(workspace.cached_symbolic().is_some(), hz == 0);
            let active = workspace.cached_symbolic().unwrap_or(&plan.columns);
            let cold = fresh.cached_symbolic().unwrap();
            let pattern = active.profile_pattern();
            let reference = cold.profile_pattern();
            assert_eq!(pattern.shape(), reference.shape());
            assert!(pattern.col_nnz().is_none() && reference.col_nnz().is_none());
            assert_eq!(pattern.col_ptr(), reference.col_ptr());
            assert_eq!(pattern.row_idx(), reference.row_idx());
            let nnz = pattern.row_idx().len();
            assert_eq!(nnz, if hz == 0 { slots - 2 } else { slots });
            let bytes = size_of_val(pattern.col_ptr())
                + size_of_val(pattern.row_idx())
                + nnz * size_of::<Complex64>();
            let [numeric, solve] = scratch(active);
            assert_eq!([numeric, solve], scratch(cold));
            println!(
                "{n},{hz},{slots},{nnz},{bytes},{},{},{},{}",
                numeric.size(),
                numeric.align(),
                solve.size(),
                solve.align()
            );
        }
    }
}
