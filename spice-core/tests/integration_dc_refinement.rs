use spice_core::{
    analysis::{DCAnalysis, TransientAnalysis},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::{MNAMatrix, SolverConfig},
    SpicError,
};
use std::fmt::Write;

const GMIN: f64 = 1e-12;
const POWER_MOSFET: &str = include_str!("common/power_mosfet.cir");

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 2e-8,
        "expected {expected:e}, got {actual:e}"
    );
}

#[test]
fn floating_sources_preserve_the_shared_reference_and_both_branch_currents() {
    let circuit = parse_netlist("Vg g ref .4\nRref ref 0 100\nVx a ref .2\n.op\n").unwrap();
    let [g, a, reference] = ["g", "a", "ref"].map(|name| circuit.get_node_index(name).unwrap() - 1);
    // KCL for the supernode includes one shunt per node. Reconstructing
    // the tiny common offset by subtracting voltages near 0.4 loses digits.
    let offset = -0.6 * GMIN / (0.01 + 3. * GMIN);
    let mut matrix = MNAMatrix::stamp_dc(&circuit);
    matrix.config = SolverConfig::new(0).with_sparse_disabled();
    let entries = matrix.eq.matrix_entries.clone();
    let rhs = matrix.eq.rhs.clone();
    for result in [matrix.solve_dc(), matrix.solve_dc_sparse()] {
        let values = result.unwrap();
        close(values[reference], offset);
        close(values[g] - values[reference], 0.4);
        close(values[a] - values[reference], 0.2);
        let currents = matrix.branch_current_solution(&values);
        close(currents["vg"], -GMIN * (0.4 + offset));
        close(currents["vx"], -GMIN * (0.2 + offset));
    }
    assert_eq!(matrix.eq.matrix_entries, entries);
    assert_eq!(matrix.eq.rhs, rhs);
    let voltages = DCAnalysis::new().run(&circuit).unwrap();
    close(voltages[reference], offset);
}

#[test]
fn graded_drain_startup_resolves_the_tiny_common_mode_of_a_floating_drive() {
    // Two identical dividers. With x = V(drain,ref), zero initial charge
    // means x - 0.4 + 2 PB (sqrt(1 + x/PB) - 1) = 0 on either drain.
    let pb = 0.8_f64;
    let x = pb * (((4. + 0.4 / pb).sqrt() - 1.).powi(2) - 1.);
    let offset = -GMIN * (0.4 + 2. * x) / (0.001 + 4. * GMIN);
    for extra in [0, 110] {
        let mut deck = String::from(
            "Vg g ref .4\nRref ref 0 1k\nM1 a g ref ref N W=10u L=1u\n\
             M2 b g ref ref N W=10u L=1u\n.model N NMOS(CGDO=.1u CBD=1p MJ=.5 PB=.8)\n",
        );
        // Cross the sparse threshold with independent grounded loads.
        for i in 0..extra {
            writeln!(deck, "R{i} pad{i} 0 1k").unwrap();
        }
        deck.push_str(".tran 1p 1p UIC\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let [reference, g, a, b] =
            ["ref", "g", "a", "b"].map(|name| session.circuit().get_node_index(name).unwrap() - 1);
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient response");
        };
        assert_eq!(result.time_points[0], 0.);
        let initial = &result.voltages[0];
        close(initial[reference], offset);
        close(initial[g] - initial[reference], 0.4);
        close(initial[a] - initial[reference], x);
        close(initial[b] - initial[reference], x);
    }
}

#[test]
fn a_voltage_below_the_number_range_is_zero_and_one_above_it_is_an_error() {
    let solve = |drive: &str| {
        let circuit = parse_netlist(&format!(
            "Vg g ref .4\nRref ref 0 100\nVx a ref .2\n{drive}\n.op\n"
        ))
        .unwrap();
        let mut matrix = MNAMatrix::stamp_dc(&circuit);
        matrix.config = SolverConfig::new(0).with_sparse_disabled();
        let results = [
            matrix.solve_dc(),
            matrix.solve_dc_sparse(),
            DCAnalysis::new().run(&circuit),
        ];
        (circuit, results)
    };
    // The exact voltage of X is 1e-330 V.
    let (circuit, results) = solve("I1 0 x 1e-300\nR1 x 0 1e-30");
    let [g, a, reference, x] =
        ["g", "a", "ref", "x"].map(|name| circuit.get_node_index(name).unwrap() - 1);
    for result in results {
        let values = result.unwrap();
        assert_eq!(values[x], 0.);
        close(values[reference], -0.6 * GMIN / (0.01 + 3. * GMIN));
        close(values[g] - values[reference], 0.4);
        close(values[a] - values[reference], 0.2);
    }
    // X would need to be roughly 1e311 V.
    for result in solve("I1 0 x 1e305\nR1 x 0 1meg").1 {
        assert!(
            matches!(&result, Err(SpicError::Solver(message)) if message.contains("non-finite")),
            "{result:?}"
        );
    }
}

#[test]
fn noise_that_outlives_every_source_does_not_stop_a_transient() {
    // The sources end at 0 V, but the capacitors keep about 1e-55 V.
    let circuit = parse_netlist(
        "V1 1 0 0\nV2 2 0 12 PULSE(12 0 1u 10n 10n 3u 10u)\nE3 3 0 4 3 544.247\n\
         E4 4 1 0 5 -114.345\nR5 5 0 1.11095e+06\nR6 6 5 6.02569e+06\nR8 8 5 14849\n\
         I9 4 2 1.34458e-14\nC11 8 4 4.80545e-15\nR12 6 5 934.867\nC13 4 8 1.04881e-13\n\
         R14 3 1 3.89214e+08\nC90 1 0 1n\n",
    )
    .unwrap();
    let analysis = TransientAnalysis::new(5e-6, 1e-7);
    let result = analysis.run_window(&circuit, 0., Some(1e-7)).unwrap();
    assert!((result.time_points.last().unwrap() - 5e-6).abs() < 1e-15);
    for name in ["1", "3", "4", "5", "6", "8"] {
        let node = circuit.get_node_index(name).unwrap() - 1;
        let voltage = result.voltages.last().unwrap()[node];
        assert!(voltage.abs() < 1e-30, "{name}: {voltage:e}");
    }
}

#[test]
fn an_idle_diode_does_not_block_the_bias_of_a_power_mosfet() {
    // A clamp in the macromodel carries about 1e-32 A at every gate drive.
    // The expected drain voltages come from ngspice 44.2.
    for (gate, expected) in [
        (0., 11.99998),
        (4., 0.1275943),
        (5., 0.06301732),
        (10., 0.04203177),
    ] {
        let deck = POWER_MOSFET.replace("VG in 0 0", &format!("VG in 0 {gate}"));
        let circuit = parse_netlist(&deck).unwrap();
        let drain = circuit.get_node_index("d").unwrap() - 1;
        let voltage = DCAnalysis::new().run(&circuit).unwrap()[drain];
        assert!((voltage - expected).abs() < 1e-5, "{gate} V: {voltage}");
    }
}

/// The MOSFET at 5 V gate drive with more cards.
fn beside_the_power_mosfet(cards: &str) -> String {
    let deck = POWER_MOSFET.replace("VG in 0 0", "VG in 0 5");
    format!("{deck}{cards}\n")
}

#[test]
fn a_node_above_one_megohm_has_a_transfer_function() {
    // .TF drives 1 A into the output, so v(x) reaches 5 MV.
    let deck = beside_the_power_mosfet("Rx d x 10meg\nRy x 0 10meg\n.tf v(x) VG");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::TransferFunction { result } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a transfer function");
    };
    // ngspice 44.2 gives -9.33865e-03 and 5.000000e+06.
    assert!((result.gain + 9.33865e-3).abs() < 1e-7, "{}", result.gain);
    assert!((result.output_impedance - 5e6).abs() < 100.);
}

#[test]
fn a_huge_current_that_is_no_unknown_prevents_the_rounding_allowance() {
    // G1 drives its current through R1. At 8e11 A, rounding hides the load of
    // node 3, and the idle diodes of the MOSFET must not excuse that.
    let bias = |amperes: f64| {
        let cards = format!(
            "V1 1 0 1\nR9 1 0 1k\nG1 3 2 1 0 {amperes:e}\nR1 2 3 {:e}\n\
             R2 2 1 114.358meg\nR3 3 0 184.063",
            42487. / amperes
        );
        DCAnalysis::new().run(&parse_netlist(&beside_the_power_mosfet(&cards)).unwrap())
    };
    let error = bias(8.19728e11).unwrap_err().to_string();
    assert!(error.contains("residual is too large"), "{error}");
    // The same voltages at 1 A.
    assert!(bias(1.).is_ok());
}

#[test]
fn a_diode_can_decay_to_zero_volts() {
    // The last voltages before zero are below the normal range.
    let circuit = parse_netlist(
        "V1 a 0 PULSE(0.7 0 0 1p 1p 1 2)\nR1 a d 1k\nD1 d 0 D\n\
         .model D D(IS=1f TT=1n CJO=50p)\n",
    )
    .unwrap();
    let node = circuit.get_node_index("d").unwrap() - 1;
    let result = TransientAnalysis::new(1e-5, 1e-7).run(&circuit).unwrap();
    assert!((result.time_points.last().unwrap() - 1e-5).abs() < 1e-12);
    for (time, voltages) in result.time_points.iter().zip(&result.voltages) {
        // Within 10 maximum steps the diode has discharged by 0.7 V.
        assert!(*time < 1e-6 || voltages[node].abs() < 1e-3, "{time}");
    }
}
