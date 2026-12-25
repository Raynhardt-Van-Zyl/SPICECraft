use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, SweepExecutor},
    parser::parse_netlist,
    solver::{MNAMatrixComplex, SolverConfig},
    SpicError,
};
use std::f64::consts::TAU;

const FLOATING_DRIVE: &str = "Rref ref 0 100\nCref ref 0 1u\n\
    Vg a ref AC .4 33\nVx b ref AC .2 -34\nIsig 0 a AC .1p 59\nC1 a ref 1f\n";

fn check_phasors(omega: f64, measured: [Complex64; 5]) {
    let [g, x, drive] = [(0.4, 33_f64), (0.2, -34.), (1e-13, 59.)]
        .map(|(magnitude, phase)| Complex64::from_polar(magnitude, phase.to_radians()));
    // Supernode KCL includes the three node shunts. C1 circulates current
    // through Vg without changing the common reference voltage.
    let gmin = 1e-12;
    let reference = (drive - gmin * (g + x)) / Complex64::new(0.01 + 3. * gmin, omega * 1e-6);
    let a = reference + g;
    let b = reference + x;
    let ig = drive - gmin * a - Complex64::new(0., omega * 1e-15) * g;
    let ix = -gmin * b;
    for (actual, expected) in measured.into_iter().zip([reference, a, b, ig, ix]) {
        assert!(
            (actual - expected).norm() < 3e-8 * expected.norm(),
            "at {omega} rad/s expected {expected}, got {actual}"
        );
    }
}

fn check_floating_drive(sparse: bool) {
    let circuit = parse_netlist(FLOATING_DRIVE).unwrap();
    let [reference, a, b] = ["ref", "a", "b"].map(|node| circuit.get_node_index(node).unwrap() - 1);
    let omega = TAU * 1e3;
    let mut matrix = MNAMatrixComplex::stamp_ac(&circuit, omega);
    matrix.config = if sparse {
        SolverConfig::new(0)
    } else {
        SolverConfig::new(0).with_sparse_disabled()
    };
    let [ig, ix] = ["vg", "vx"].map(|name| matrix.eq.branch_current_index(name).unwrap());
    let entries = matrix.eq.matrix_entries.clone();
    let rhs = matrix.eq.rhs.clone();
    let solution = matrix.solve_ac().unwrap();
    check_phasors(omega, [reference, a, b, ig, ix].map(|i| solution[i]));
    assert_eq!(matrix.eq.matrix_entries, entries);
    assert_eq!(matrix.eq.rhs, rhs);

    // Reusing the same stamps for a quadrature excitation must rotate
    // every solution component and preserve all original equations.
    matrix.eq.rhs *= Complex64::i();
    let rotated = if sparse {
        matrix.solve_ac_sparse()
    } else {
        matrix.solve_ac()
    }
    .unwrap();
    check_phasors(
        omega,
        [reference, a, b, ig, ix].map(|i| -Complex64::i() * rotated[i]),
    );
}

#[test]
fn dense_ac_resolves_tiny_floating_reference_and_both_branch_currents() {
    check_floating_drive(false);
}

#[test]
fn sparse_ac_resolves_tiny_floating_reference_and_both_branch_currents() {
    check_floating_drive(true);
}

#[test]
fn frequency_sweep_preserves_the_complex_reference_and_capacitor_current() {
    check_sweep(FLOATING_DRIVE);
}

#[test]
fn compiled_sparse_sweep_resolves_tiny_floating_reference_and_branch_currents() {
    let mut deck = FLOATING_DRIVE.to_owned();
    for i in 0..95 {
        deck.push_str(&format!("Rpad{i} p{i} 0 1k\n"));
    }
    check_sweep(&deck);
}

fn check_sweep(deck: &str) {
    let circuit = parse_netlist(deck).unwrap();
    let [reference, a, b] = ["ref", "a", "b"].map(|node| circuit.get_node_index(node).unwrap() - 1);
    let samples = ACAnalysis::new(100., 1e4, 3).run(&circuit).unwrap();
    assert_eq!(samples.len(), 3);
    for sample in samples {
        check_phasors(
            sample.omega,
            [
                sample.voltages[reference],
                sample.voltages[a],
                sample.voltages[b],
                sample.branch_currents["vg"],
                sample.branch_currents["vx"],
            ],
        );
    }
}

#[test]
fn an_unrepresentable_ac_voltage_still_fails_every_backend() {
    for (resistance, current, reason) in [
        ("1e-30", "1e-300", "residual is too large"),
        ("1meg", "1e305", "non-finite"),
    ] {
        let circuit = parse_netlist(&format!(
            "{FLOATING_DRIVE}Ibad 0 x AC {current} 73\nRbad x 0 {resistance}\n"
        ))
        .unwrap();
        let mut matrix = MNAMatrixComplex::stamp_ac(&circuit, TAU * 1e3);
        matrix.config.use_sparse = false;
        for result in [matrix.solve_ac(), matrix.solve_ac_sparse()] {
            assert!(
                matches!(&result, Err(SpicError::Solver(message)) if message.contains(reason)),
                "{result:?}"
            );
        }
    }
}

#[test]
fn incompatible_ac_constraints_remain_singular() {
    let circuit = parse_netlist("V1 x 0 AC 1 0\nV2 x 0 AC 1 90\n").unwrap();
    let mut matrix = MNAMatrixComplex::stamp_ac(&circuit, TAU * 1e3);
    matrix.config.use_sparse = false;
    for result in [matrix.solve_ac(), matrix.solve_ac_sparse()] {
        assert!(
            matches!(result, Err(SpicError::SingularMatrix)),
            "{result:?}"
        );
    }
}

#[test]
fn reverse_biased_clamps_do_not_block_an_amplifier_sweep() {
    // Two clamp diodes of the macromodel carry less than 1e-190 A.
    let deck =
        include_str!("common/jfet_input_amplifier.cir").replace("VI in 0 1", "VI in 0 1 AC 1");
    let circuit = parse_netlist(&deck).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let analysis = ACAnalysis::new(1., 1e8, 81);
    let serial = analysis.run(&circuit).unwrap();
    assert_eq!(serial.len(), 81);
    // The follower has unity gain far below its 4 MHz bandwidth.
    for point in serial.iter().take_while(|point| point.frequency < 1e3) {
        assert!((point.voltages[out] - 1.).norm() < 1e-3, "{point:?}");
    }
    assert!(serial[80].voltages[out].norm() < 0.01);
    let workers = SweepExecutor::new(4).unwrap();
    let parallel = analysis.run_with_executor(&circuit, &workers).unwrap();
    for (a, b) in serial.iter().zip(&parallel) {
        assert_eq!(a.voltages, b.voltages);
        assert_eq!(a.branch_currents, b.branch_currents);
    }
}

#[test]
fn a_starved_clamp_does_not_block_an_amplifier_near_its_supply() {
    // The clamp at the other supply has 18 V of reverse bias. The residual of
    // its equation is a subnormal number. The expected voltages come from ngspice 44.2.
    let amplifier = include_str!("common/bipolar_input_amplifier.cir");
    for (input, frequency, re, im) in [
        (-8., 1e6, 0.922841700, -0.334252482),
        (-8., 3e6, 0.422732222, -0.708436421),
        (-8., 3e7, -0.0250566795, -0.00707887896),
        (8., 1e6, 0.934070369, -0.316071081),
        (8., 3e6, 0.471863467, -0.713333474),
        (8., 3e7, -0.0267879236, -0.00758191223),
    ] {
        let deck = amplifier.replace("VI in 0 1", &format!("VI in 0 {input} AC 1"));
        let circuit = parse_netlist(&deck).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let points = ACAnalysis::new(frequency, frequency, 1).run(&circuit);
        let error = points.unwrap()[0].voltages[out] - Complex64::new(re, im);
        assert!(error.norm() < 2e-6, "{input} V, {frequency} Hz: {error}");
    }
}

#[test]
fn a_tiny_residual_in_front_of_a_large_gain_is_no_rounding() {
    // A current near 1e-18 A decides V(n3) = 1.11 V through a gain of 1e7.
    let gains = "V1 n1 0 AC 1\nC2 n2 n1 1e-15\nRL n2 0 1e4\nE3 n3 n1 n6 n2 1e6\n\
                 E4 n4 0 n3 n5 1.4e7\nVm6 n6 n4 0\nRx1 n4 n6 17\nF3 n5 n4 Vm6 1e7\n\
                 R5 n5 0 1e12\nR6 n6 0 1e12\n";
    // R2 connects node n2 to 1 V, but elimination returns 1e12 V.
    let wild = "V1 n1 0 AC 1\nR2 n2 n1 1.639219962411015e-2\nR4 n4 n2 1e10\n\
                R5 n5 n3 1e13\nR7 n7 n4 1e-6\nE10 n10 n2 n5 n3 1e1\n";
    for deck in [gains, wild] {
        let circuit = parse_netlist(deck).unwrap();
        let error = ACAnalysis::new(1., 1., 1).run(&circuit).unwrap_err();
        assert!(error.to_string().contains("residual"), "{error}");
    }
}
