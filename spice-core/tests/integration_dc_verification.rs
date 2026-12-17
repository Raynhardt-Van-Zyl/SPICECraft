use nalgebra::DVector;
use spice_core::{
    analysis::{DCAnalysis, DCSweepAnalysis, ParamSweepAnalysis},
    circuit::{elements::VT, Circuit, ElementState},
    parser::parse_netlist,
    solver::{MNAMatrix, SolverConfig},
    stamping::EquationSystem,
    SpicError,
};

const WIDE_VCCS: &str = ".TITLE Ordinary VCCS equations with wide coefficients\n\
    G1 x 0 x 0 1e308\n\
    G2 x 0 y 0 1e308\n\
    G3 y 0 x 0 1e308\n\
    G4 y 0 y 0 -1e308\n\
    I1 0 x 1e308\n";

fn check_wide_vccs(circuit: &Circuit, backend: &str, solution: &DVector<f64>, rhs: f64) {
    let x = solution[circuit.get_node_index("x").unwrap() - 1];
    let y = solution[circuit.get_node_index("y").unwrap() - 1];

    // Dividing each stamped equation by the common 1e308 coefficient gives
    // x + y = rhs and x - y = 0. Both node voltages must equal rhs / 2.
    let expected = rhs / 2.0;
    assert!(
        (x - expected).abs() < 1e-12 && (y - expected).abs() < 1e-12,
        "{backend}: expected x = y = {expected}, got x = {x}, y = {y}"
    );
}

fn source_value(circuit: &Circuit, name: &str) -> f64 {
    circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap()
        .get_value()
}

#[test]
fn ordinary_dense_and_sparse_factorizations_solve_the_wide_vccs_equations() {
    let circuit = parse_netlist(WIDE_VCCS).unwrap();
    let mut dense = MNAMatrix::stamp_dc(&circuit);
    dense.config = SolverConfig::new(0).with_sparse_disabled();
    let mut sparse = MNAMatrix::stamp_dc(&circuit);
    sparse.config = SolverConfig::new(0);
    let stamped_entries = dense.eq.matrix_entries.clone();
    let stamped_rhs = dense.eq.rhs.clone();

    for (backend, result) in [
        ("dense", dense.solve_dc()),
        ("configured sparse", sparse.solve_dc()),
        ("explicit sparse", sparse.solve_dc_sparse()),
    ] {
        let solution = result.unwrap_or_else(|error| panic!("{backend}: {error}"));
        check_wide_vccs(&circuit, backend, &solution, 1.0);
    }
    for matrix in [&dense, &sparse] {
        assert_eq!(matrix.eq.matrix_entries, stamped_entries);
        assert_eq!(matrix.eq.rhs, stamped_rhs);
    }
}

#[test]
fn ordinary_dc_operating_points_solve_the_wide_vccs_equations() {
    let circuit = parse_netlist(WIDE_VCCS).unwrap();
    let analysis = DCAnalysis::new();
    let solution = analysis.operating_point(&circuit).unwrap();
    check_wide_vccs(&circuit, "operating point", &solution, 1.0);

    let (solution, _) = analysis.operating_point_state(&circuit).unwrap();
    check_wide_vccs(&circuit, "operating point with state", &solution, 1.0);
}

#[test]
fn unloaded_zero_volt_control_keeps_exact_zero_current_after_pivoting() {
    let circuit = parse_netlist(
        "V1 in 0 DC 0\nBbias 0 x I={1m+V(in)}\n\
         D1 x 0 DM\n.MODEL DM D IS=1e-14 N=1\nBout out 0 V={-2*V(x)+3}\n",
    )
    .unwrap();
    let input = circuit.get_node_index("in").unwrap() - 1;
    let out = circuit.get_node_index("out").unwrap() - 1;
    // A unit transconductance can pivot ahead of the 0 V constraint. The
    // control node drives only an ideal input and its own gmin shunt.
    let mut initial = MNAMatrix::stamp_operating_point(&circuit, &ElementState::new());
    for result in [initial.solve_dc(), initial.solve_dc_sparse()] {
        let values = result.unwrap();
        assert_eq!(values[input], 0.0);
        assert_eq!(initial.branch_current_solution(&values)["v1"], 0.0);
    }
    let (values, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    assert_eq!(state.branch_currents["v1"], 0.0);
    let diode_voltage = VT * (1.0 + 1e-3_f64 / 1e-14).ln();
    assert!((values[out] - (3.0 - 2.0 * diode_voltage)).abs() < 1e-8);
}

#[test]
fn source_sweeps_check_each_solution_and_restore_the_source() {
    let mut circuit = parse_netlist(WIDE_VCCS).unwrap();
    let expected_trials = [5e307, 7.5e307, 1e308];

    let sweep = DCSweepAnalysis::new()
        .sweep_1d(&mut circuit, "I1", 5e307, 1e308, 3)
        .unwrap();
    assert_eq!(sweep.source_values, expected_trials);
    assert_eq!(sweep.node_voltages.len(), expected_trials.len());
    for (solution, current) in sweep.node_voltages.iter().zip(expected_trials) {
        check_wide_vccs(&circuit, "DC sweep", solution, current / 1e308);
    }
    assert_eq!(source_value(&circuit, "I1"), 1e308);

    let sweep = ParamSweepAnalysis::new()
        .sweep_source(&mut circuit, "I1", 5e307, 1e308, 3)
        .unwrap();
    assert_eq!(sweep.step_values, expected_trials);
    assert_eq!(sweep.node_voltages.len(), expected_trials.len());
    for (solution, current) in sweep.node_voltages.iter().zip(expected_trials) {
        check_wide_vccs(
            &circuit,
            "source parameter sweep",
            solution,
            current / 1e308,
        );
    }
    assert_eq!(source_value(&circuit, "I1"), 1e308);
}

#[test]
fn source_sweeps_restore_the_source_when_a_later_stamp_overflows() {
    let netlist = WIDE_VCCS.replace("I1 0 x 1e308", "I1 0 x 4e307\nI2 0 x 9e307");
    let mut circuit = parse_netlist(&netlist).unwrap();

    // The original currents add to a finite 1.3e308, while the second trial
    // stamps 9e307 + 9e307 into the same RHS row.
    let nominal = DCAnalysis::new().run(&circuit).unwrap();
    check_wide_vccs(&circuit, "nominal", &nominal, 1.3);
    let error = DCSweepAnalysis::new()
        .sweep_1d(&mut circuit, "I1", 4e307, 9e307, 2)
        .unwrap_err();
    assert!(matches!(error, SpicError::Solver(message) if message.contains("non-finite")));
    assert_eq!(source_value(&circuit, "I1"), 4e307);

    let error = ParamSweepAnalysis::new()
        .sweep_source(&mut circuit, "I1", 4e307, 9e307, 2)
        .unwrap_err();
    assert!(matches!(error, SpicError::Solver(message) if message.contains("non-finite")));
    assert_eq!(source_value(&circuit, "I1"), 4e307);
}

#[test]
fn real_solvers_preserve_ordinary_and_wide_finite_node_voltages() {
    let cases = [
        (
            ".TITLE Divider\nV1 in 0 10\nR1 in out 1k\nR2 out 0 1k\n",
            5.0,
        ),
        (
            ".TITLE Wide finite voltage\nV1 out 0 1e308\nR1 out 0 1k\n",
            1e308,
        ),
    ];
    for (netlist, expected) in cases {
        let circuit = parse_netlist(netlist).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        for result in [
            MNAMatrix::stamp_dc(&circuit).solve_dc(),
            MNAMatrix::stamp_dc(&circuit).solve_dc_sparse(),
            DCAnalysis::new().run(&circuit),
        ] {
            let measured = result.unwrap()[out];
            assert!(
                (measured / expected - 1.0).abs() < 1e-8,
                "expected {expected}, got {measured}"
            );
        }
    }
}

#[test]
fn real_solvers_preserve_the_singular_matrix_error() {
    let circuit = parse_netlist(".TITLE Singular sources\nV1 out 0 6\nV2 out 0 2\n").unwrap();
    for result in [
        MNAMatrix::stamp_dc(&circuit).solve_dc(),
        MNAMatrix::stamp_dc(&circuit).solve_dc_sparse(),
        DCAnalysis::new().run(&circuit),
    ] {
        assert!(
            matches!(result, Err(SpicError::SingularMatrix)),
            "{result:?}"
        );
    }
}

#[test]
fn scaling_does_not_rescue_an_inconsistent_singular_system() {
    let mut matrix = MNAMatrix::new(3);
    let coefficients = [
        [-10_112.0, -128.0, 7_808.0],
        [-1_440.0, 1_120.0, -1_008.0],
        [-4_144.0, 2_224.0, -1_040.0],
    ];
    for (row, (entries, rhs)) in coefficients
        .into_iter()
        .zip([512.0, -32.0, 16.0])
        .enumerate()
    {
        for (column, coefficient) in entries.into_iter().enumerate() {
            matrix.eq.add_matrix(row, column, coefficient);
        }
        matrix.eq.add_rhs(row, rhs);
    }

    // Row 1 / 8 + 2 * row 2 equals row 3, while their right-hand sides
    // combine to zero. Any apparent finite solution is spurious.
    assert!(matches!(matrix.solve_dc(), Err(SpicError::SingularMatrix)));
    let sparse = matrix.solve_dc_sparse();
    assert!(
        matches!(sparse, Err(SpicError::SingularMatrix))
            || matches!(&sparse, Err(SpicError::Solver(message)) if message.contains("non-finite")),
        "{sparse:?}"
    );
}

#[test]
fn nonempty_zero_sparse_equations_are_singular() {
    let mut matrix = MNAMatrix::with_config(2, SolverConfig::new(0));
    assert!(matches!(matrix.solve_dc(), Err(SpicError::SingularMatrix)));
    assert!(matches!(
        matrix.solve_dc_sparse(),
        Err(SpicError::SingularMatrix)
    ));

    // A populated cache must not affect classification of a subsequent zero matrix.
    for row in 0..2 {
        matrix.eq.add_matrix(row, row, 1.0);
    }
    assert!(matrix.solve_dc_sparse().is_ok());
    matrix.eq.matrix_entries.clear();
    assert!(matches!(
        matrix.solve_dc_sparse(),
        Err(SpicError::SingularMatrix)
    ));
}

#[test]
fn real_solvers_refuse_malformed_equations() {
    let mut bad_rhs = MNAMatrix::new(1);
    bad_rhs.eq.rhs = DVector::zeros(0);
    let mut bad_coordinate = MNAMatrix::new(1);
    bad_coordinate.eq.matrix_entries.insert((0, 1), 1.0);

    for result in [
        bad_rhs.solve_dc(),
        bad_rhs.solve_dc_sparse(),
        bad_coordinate.solve_dc(),
        bad_coordinate.solve_dc_sparse(),
    ] {
        assert!(matches!(result, Err(SpicError::Solver(_))), "{result:?}");
    }
}

#[test]
fn sparse_cache_is_rebuilt_when_the_equation_count_changes() {
    let mut matrix = MNAMatrix::new(1);
    matrix.eq.add_matrix(0, 0, 1.0);
    matrix.eq.add_rhs(0, 2.0);
    assert_eq!(matrix.solve_dc_sparse().unwrap()[0], 2.0);

    // The only nonzero is still (0, 0), but the symbolic matrix is now 2 × 2.
    matrix.eq = EquationSystem::new(2);
    matrix.eq.add_matrix(0, 0, 1.0);
    matrix.eq.add_rhs(0, 2.0);
    assert!(matches!(
        matrix.solve_dc_sparse(),
        Err(SpicError::SingularMatrix)
    ));

    matrix.eq.add_matrix(1, 1, 4.0);
    matrix.eq.add_rhs(1, 12.0);
    assert_eq!(matrix.solve_dc_sparse().unwrap().as_slice(), &[2.0, 3.0]);
}

#[test]
fn ground_only_operating_points_check_populated_equations() {
    let empty = Circuit::new("only ground");
    let passive = parse_netlist(".TITLE Only a grounded passive\nR1 0 0 1k\n").unwrap();
    for circuit in [&empty, &passive] {
        assert_eq!(DCAnalysis::new().run(circuit).unwrap().as_slice(), &[0.0]);
        let mut matrix = MNAMatrix::stamp_dc(circuit);
        matrix.config = SolverConfig::new(0);
        assert!(matrix.solve_dc().unwrap().is_empty());
        assert!(matrix.solve_dc_sparse().unwrap().is_empty());
    }

    let source = parse_netlist(".TITLE Grounded ideal source\nV1 0 0 5\n").unwrap();
    assert!(matches!(
        DCAnalysis::new().run(&source),
        Err(SpicError::SingularMatrix)
    ));
    let mut matrix = MNAMatrix::stamp_dc(&source);
    matrix.config = SolverConfig::new(0);
    assert!(matches!(matrix.solve_dc(), Err(SpicError::SingularMatrix)));
}

#[test]
fn pivoting_preserves_the_imposed_voltage_near_a_sine_zero_crossing() {
    // KCL contains a large conductance and an order-one branch current.
    // Recovering the prescribed voltage solely from that row loses precision.
    for sign in [-1., 1.] {
        let imposed = sign * 2. * std::f64::consts::PI.sin();
        let circuit = parse_netlist(&format!("V1 d 0 {imposed:e}\nR1 d 0 1m\nI1 0 d 1\n")).unwrap();
        let mut matrix = MNAMatrix::stamp_dc(&circuit);
        matrix.config = SolverConfig::new(0).with_sparse_disabled();
        for solution in [
            matrix.solve_dc().unwrap(),
            matrix.solve_dc_sparse().unwrap(),
        ] {
            assert!((solution[0] / imposed - 1.).abs() < 1e-8);
            assert!((solution[1] - (1. - imposed * 1e3)).abs() < 1e-14);
        }
    }
}
