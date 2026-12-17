use spice_core::{
    analysis::DCAnalysis,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::{MNAMatrix, SolverConfig},
    SpicError,
};
use std::fmt::Write;

const GMIN: f64 = 1e-12;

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
fn fixing_one_reference_cannot_hide_an_unrepresentable_voltage_elsewhere() {
    for (drive, error) in [
        // X would need to be roughly 1e-330 V. The zero obtained on
        // underflow cannot balance the current at that node.
        ("I1 0 x 1e-300\nR1 x 0 1e-30", "residual is too large"),
        // X would need to be roughly 1e311 V.
        ("I1 0 x 1e305\nR1 x 0 1meg", "non-finite"),
    ] {
        let circuit = parse_netlist(&format!(
            "Vg g ref .4\nRref ref 0 100\nVx a ref .2\n{drive}\n.op\n"
        ))
        .unwrap();
        let mut matrix = MNAMatrix::stamp_dc(&circuit);
        matrix.config = SolverConfig::new(0).with_sparse_disabled();
        for result in [
            matrix.solve_dc(),
            matrix.solve_dc_sparse(),
            DCAnalysis::new().run(&circuit),
        ] {
            assert!(
                matches!(&result, Err(SpicError::Solver(message)) if message.contains(error)),
                "{drive}: {result:?}"
            );
        }
    }
}
