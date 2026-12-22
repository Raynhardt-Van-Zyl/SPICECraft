use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, ACSweepMode},
    circuit::Circuit,
    parser::parse_netlist,
    solver::MNAMatrixComplex,
};
use std::{f64::consts::TAU, fmt::Write};

fn ladder(unknowns: usize) -> Circuit {
    // Each section adds one node. The drive and load nodes and the two
    // voltage-source branch currents account for the other four unknowns.
    let sections = unknowns - 4;
    let mut deck = String::from("* Loaded RC ladder\nVdrive n0 0 AC 1 -30\n");
    for i in 1..=sections {
        writeln!(deck, "R{i} n{} n{i} 1k\nC{i} n{i} 0 1n", i - 1).unwrap();
    }
    // R1, Rtrim and both feedthrough capacitors contribute to the same
    // four entries. Cbridge adds a separate path only at positive frequencies.
    writeln!(
        deck,
        "Rtrim n1 n0 2k
Ctrim n0 n1 22p
Cfeed n1 n0 47p
Cbridge n2 n5 200p
Ibridge n3 n0 AC 20u 90
Vsense load n{sections} 0
Rload load 0 1k"
    )
    .unwrap();
    parse_netlist(&deck).unwrap()
}

fn close(actual: Complex64, expected: Complex64) {
    // The last section carries about 1 fA at 25 kHz. A fixed pA tolerance
    // would let a missing branch or reversed current pass unnoticed.
    assert!(
        (actual - expected).norm() <= 1e-22 + 1e-9 * expected.norm(),
        "{actual:?} vs {expected:?}"
    );
}

fn check_sweep(sweep: &ACAnalysis, circuit: &Circuit, r1: f64, ctrim: f64) -> Complex64 {
    let samples = sweep.run(circuit).unwrap();
    assert_eq!(samples.len(), 6);
    let index = |name| circuit.get_node_index(name).unwrap() - 1;
    for (i, sample) in samples.iter().enumerate() {
        let frequency = 5000. * i as f64;
        let omega = TAU * frequency;
        assert_eq!(sample.frequency, frequency);
        let mut cold = MNAMatrixComplex::stamp_ac(circuit, omega);
        let solution = cold.solve_ac().unwrap();
        let voltages = cold.node_solution(&solution);
        assert_eq!(sample.voltages.len(), voltages.len());
        for (&actual, &expected) in sample.voltages.iter().zip(&voltages) {
            close(actual, expected);
        }
        assert_eq!(sample.branch_currents.len(), 2);
        for (name, expected) in cold.branch_current_solution(&solution) {
            close(sample.branch_currents[&name], expected);
        }

        // Independently balance currents at both ports, including the 1 pS
        // shunts. Ibridge injects +20j µA into n0. Vsense faces the ladder.
        let input = sample.voltages[index("n0")];
        let drop = input - sample.voltages[index("n1")];
        let y = Complex64::new(r1.recip() + 1. / 2000., omega * (ctrim + 47e-12));
        close(input, Complex64::from_polar(1., -TAU / 12.));
        close(
            sample.branch_currents["vdrive"],
            Complex64::new(0., 20e-6) - y * drop - 1e-12 * input,
        );
        close(
            sample.branch_currents["vsense"],
            -(1e-3 + 1e-12) * sample.voltages[index("load")],
        );
    }
    let tail = samples.last().unwrap().voltages[index("load")];
    assert!((1e-13..1e-11).contains(&tail.norm()));
    tail
}

#[test]
fn overlapping_rc_stamps_match_cold_solves_across_the_sparse_threshold() {
    let sweep = ACAnalysis::new(0., 25_000., 6).with_sweep_mode(ACSweepMode::Linear);
    for unknowns in [99, 100, 101] {
        let circuit = ladder(unknowns);
        assert_eq!(circuit.node_count() - 1 + 2, unknowns);
        check_sweep(&sweep, &circuit, 1000., 22e-12);
    }
}

#[test]
fn rerunning_the_same_sweep_reads_changed_components_in_shared_entries() {
    let sweep = ACAnalysis::new(0., 25_000., 6).with_sweep_mode(ACSweepMode::Linear);
    let mut circuit = ladder(100);
    let before = check_sweep(&sweep, &circuit, 1000., 22e-12);
    for element in circuit.elements_mut() {
        match element.get_name() {
            "R1" => element.set_value(4700.),
            "Ctrim" => element.set_value(330e-12),
            _ => {}
        }
    }
    let after = check_sweep(&sweep, &circuit, 4700., 330e-12);
    assert!((before - after).norm() > 0.1 * before.norm());
}

#[test]
fn dc_floating_common_mode_uses_only_the_active_matrix_pattern() {
    // At zero hertz this network is referenced to ground only through
    // the simulator's 1 pS shunts. Retaining explicit capacitor zeros in
    // the LU changes the elimination order enough to move the common mode.
    let sections = 509;
    let c = 1e-6 / f64::from(sections * sections);
    let mut deck = String::from("* Floating RC ladder\nVin n0 ref AC 1 17\n");
    for i in 1..=sections {
        writeln!(
            deck,
            "R{i} n{} n{i} {}\nC{i} n{i} ref {c:.15e}",
            i - 1,
            1000 + i % 3
        )
        .unwrap();
    }
    let circuit = parse_netlist(&deck).unwrap();
    let results = ACAnalysis::new(0., 256., 3)
        .with_sweep_mode(ACSweepMode::Linear)
        .run(&circuit)
        .unwrap();
    for point in results {
        let mut cold = MNAMatrixComplex::stamp_ac(&circuit, point.omega);
        assert_eq!(cold.eq.num_nodes, 512);
        let response = cold.solve_ac().unwrap();
        assert_eq!(point.voltages, cold.node_solution(&response));
        assert_eq!(
            point.branch_currents,
            cold.branch_current_solution(&response)
        );
    }
}
