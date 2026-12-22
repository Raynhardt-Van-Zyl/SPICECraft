//! A host application must still be able to configure Rayon after a solve.
//! The explicit parallel-faer feature allows faer to use the global pool.
#![cfg(not(feature = "parallel-faer"))]

use num_complex::Complex64;
use rayon::ThreadPoolBuilder;
use spice_core::{
    analysis::{ACAnalysis, ACSweepMode, DCAnalysis, SweepExecutor},
    parser::parse_netlist,
    solver::SolverConfig,
};
use std::{env, fmt::Write, process::Command};

fn exercise(case: &str) {
    // The bridge requires a coupled solve without changing the transfer
    // function of either identical arm. Include the 1 pS node shunt.
    let mut deck = String::from("Vin in 0 DC 0.25 AC 1\nRtie n0 n1 1k\n");
    for i in 0..98 {
        writeln!(deck, "R{i} in n{i} 1k\nC{i} n{i} 0 1n").unwrap();
    }
    if case == "biased" {
        // The caller computes the nonlinear operating point before
        // dispatching frequencies to the private sweep pool.
        deck.push_str("D1 in 0 DM\n.model DM D(IS=1n CJO=1p)\n");
    }
    let circuit = parse_netlist(&deck).unwrap();
    let voltages = circuit.node_count() - 1;
    assert!(SolverConfig::default().should_use_sparse(voltages + 1)); // Vin current
    let out = circuit.get_node_index("n0").unwrap() - 1;
    if case == "dc" {
        let solution = DCAnalysis::new().operating_point(&circuit).unwrap();
        assert!((solution[out] - 0.25 / (1. + 1e-9)).abs() < 1e-12);
    } else {
        let workers = if case == "biased" { 4 } else { 1 };
        let pool = SweepExecutor::new(workers).unwrap();
        let points = ACAnalysis::new(0., 1e6, 5)
            .with_sweep_mode(ACSweepMode::Linear)
            .run_with_executor(&circuit, &pool)
            .unwrap();
        assert_eq!(points.len(), 5);
        for point in points {
            let expected = 1. / Complex64::new(1. + 1e-9, 1e-6 * point.omega);
            assert!((point.voltages[out] - expected).norm() < 1e-12);
        }
    }
}

#[test]
fn sparse_solves_leave_global_rayon_available() {
    const CHILD: &str = "SPICECRAFT_TEST_SPARSE_WORKER_SCOPE";
    const MARKER: &str = "global registry was free";
    if let Ok(case) = env::var(CHILD) {
        exercise(&case);
        // This succeeds exactly once per process. Never mutate the parent
        // registry, which could be in use by the test runner or another test.
        ThreadPoolBuilder::new()
            .num_threads(1)
            .build_global()
            .expect("solver already initialized the global Rayon pool");
        println!("{MARKER}");
        return;
    }

    for case in ["dc", "ac", "biased"] {
        let child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "sparse_solves_leave_global_rayon_available",
                "--nocapture",
            ])
            .env(CHILD, case)
            .env("RAYON_NUM_THREADS", "2")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains(MARKER),
            "{case} child failed\n{stdout}\n{stderr}"
        );
    }
}
