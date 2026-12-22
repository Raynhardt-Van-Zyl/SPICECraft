//! Bias-dependent storage in sparse JFET and MOS1 sweeps.
use super::*;
use crate::{
    analysis::{ACAnalysis, ACSweepMode, DCAnalysis, SweepExecutor},
    circuit::elements::{BJT, VDMOS},
    parser::parse_netlist,
    solver::sparse_solver::take_factorization_counts,
};
use std::{f64::consts::TAU, fmt::Write};

fn load(n: usize, device: &str) -> Circuit {
    let mut deck = format!("Vg g 0 DC 0 AC 1 19\n{device}\n");
    for i in 0..n - 2 {
        writeln!(deck, "R{i} g out{i} 1k").unwrap();
    }
    parse_netlist(&deck).unwrap()
}

fn bias(circuit: &Circuit) -> ElementState {
    DCAnalysis::new().operating_point_state(circuit).unwrap().1
}

fn bits(z: Complex64) -> (u64, u64) {
    (z.re.to_bits(), z.im.to_bits())
}

fn check_point(
    circuit: &Circuit,
    state: &ElementState,
    plan: &AcPlan,
    omega: f64,
    solution: &DVector<Complex64>,
) {
    let mut cold = MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state);
    let expected = cold.solve_ac().unwrap();
    #[cfg(feature = "experimental-ac-scalar")]
    let scalar = plan.scalar.is_some();
    #[cfg(not(feature = "experimental-ac-scalar"))]
    let scalar = false;
    if scalar {
        assert_eq!(solution.len(), expected.len());
        for (x, y) in solution.iter().zip(expected.iter()) {
            assert!((x - y).norm() < 1e-14);
        }
    } else {
        assert_eq!(solution.map(bits), expected.map(bits));
    }
    assert_eq!(plan.equations.rhs.map(bits), cold.eq.rhs.map(bits));
    let values = plan.coefficients(omega).unwrap();
    for (r, c, value) in plan.columns.ac_entries(&values) {
        if value != Complex64::ZERO {
            let stamped = cold.eq.matrix_entries.remove(&(r, c)).unwrap();
            assert_eq!(bits(value), bits(stamped), "row {r}, col {c}, ω={omega}");
        }
    }
    assert!(cold.eq.matrix_entries.is_empty());
}

#[test]
fn coincident_gate_capacitances_keep_separate_adds_and_share_one_pattern() {
    let sweep = ACAnalysis::new(0., 3.7e7, 5).with_sweep_mode(ACSweepMode::Linear);
    let pool = SweepExecutor::new(3).unwrap();
    for (device, branches) in [
        ("J1 0 g 0 JP\n.model JP PJF(CGS=11p CGD=7p)", 2),
        (
            "M1 0 g 0 0 MP W=3u L=2u M=4\n.model MP PMOS(CGSO=3u CGDO=7u CGBO=5u CBD=1p CBS=3p)",
            3,
        ),
    ] {
        for n in [99, 100, 101] {
            let circuit = load(n, device);
            let state = bias(&circuit);
            assert!(AcPlan::compile(&circuit).is_none());
            let plan = AcPlan::compile_with_bias(&circuit, Some(&state));
            assert_eq!(plan.is_some(), n >= 100);
            let rows = sweep.run_with_executor(&circuit, &pool).unwrap();
            // DC runs on the caller. No worker should repeat symbolic LU.
            assert_eq!(
                pool.take_factorization_counts(),
                (
                    0,
                    if n >= 100 && !cfg!(feature = "experimental-ac-scalar") {
                        5
                    } else {
                        0
                    }
                )
            );
            if let Some(plan) = plan {
                assert_eq!(plan.reactive_slots.len(), branches);
                let mut workspace = SparseSolver::default();
                for row in rows {
                    let solution = plan.solve(row.omega, &mut workspace).unwrap();
                    check_point(&circuit, &state, &plan, row.omega, &solution);
                    assert_eq!(row.voltages, plan.equations.node_solution(&solution));
                    assert_eq!(
                        row.branch_currents,
                        plan.equations.branch_current_solution(&solution)
                    );
                }
            }
        }
    }
}

#[test]
fn stored_junction_bias_and_physical_leads_match_mixed_cold_stamps() {
    // Both channels run in reverse. The independent body is driven and
    // has different source and drain bottom and sidewall capacitances.
    let mut deck = String::from(
        "Vd d 0 DC 0.3 AC 0.25 -15\nVs s 0 DC 1.1 AC 0.7 12\n\
         Vg g 0 DC 0.55 AC 0.3 70\nVb b 0 DC -0.2 AC 0.5 -20\n\
         J1 d g s JN\nCgd d g 120p\n\
         M1 d g s b MN W=10u L=2u AD=3p AS=7p PD=2u PS=5u M=3\n\
         L1 d out 1m\nRload out 0 1k\nD1 0 out DM\n\
         .model JN NJF(IS=1f CGD=4p CGS=13p)\n\
         .model MN NMOS(VTO=0.1 IS=1f CJ=2m CJSW=1n MJ=0.25 MJSW=0.55 CGSO=2u CGDO=3u CGBO=7u)\n\
         .model DM D(RS=15 CJO=8p TT=7n)\n",
    );
    for i in 0..90 {
        writeln!(deck, "R{i} n{i} 0 1k").unwrap();
    }
    let mut circuit = parse_netlist(&deck).unwrap();
    let id = |name| {
        circuit
            .elements()
            .iter()
            .position(|e| e.get_name().eq_ignore_ascii_case(name))
            .unwrap()
    };
    let (j, m) = (id("J1"), id("M1"));
    for t in [27., 68.] {
        circuit.set_temperature(t).unwrap();
        let mut state = bias(&circuit);
        for limited in [false, true] {
            if limited {
                // Exercise the stored tangents separately from differences
                // reconstructed from the external DC terminal voltages.
                state.fet_junction_biases.insert(j, [-0.3, 0.08]);
                state.fet_junction_biases.insert(m, [-0.9, -0.22]);
            }
            take_factorization_counts();
            let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
            let mut workspace = SparseSolver::default();
            let grid = [0., f64::from_bits(1), 2.3, TAU * 8e7];
            let solutions = grid.map(|omega| plan.solve(omega, &mut workspace).unwrap());
            // At DC and on underflow the GB slot and coil diagonal vanish.
            assert_eq!(take_factorization_counts(), (2, grid.len()));
            for (omega, x) in grid.into_iter().zip(solutions) {
                check_point(&circuit, &state, &plan, omega, &x);
            }
        }
    }
}

#[test]
fn absent_storage_missing_bias_and_unsupported_devices_do_not_compile() {
    // Nonzero storage between identical terminals is inactive.
    let mut circuit = load(
        100,
        "J1 0 g g JN\nM1 0 g 0 g MN\n.model JN NJF(CGS=4p)\n.model MN NMOS(CGBO=1u)",
    );
    let state = bias(&circuit);
    assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_none());
    circuit.add_element(Box::new(Capacitor::new("C", 1, 0, 1e-9)));
    assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_some());
    assert!(AcPlan::compile_with_bias(&circuit, Some(&ElementState::new())).is_none());
    let mut invalid = state.clone();
    invalid.fet_junction_biases.insert(1, [0., f64::INFINITY]);
    assert!(AcPlan::compile_with_bias(&circuit, Some(&invalid)).is_none());
    circuit.add_element(Box::new(VDMOS::new("M2", 1, 1, 0, 0)));
    assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_none());
    circuit.elements_mut().pop();
    circuit.add_element(Box::new(BJT::new("Q1", 1, 1, 0, 0)));
    assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_none());
}

#[test]
fn invalid_storage_declines_and_finite_storage_reports_first_overflow() {
    let sweep = ACAnalysis::new(0., 200., 3).with_sweep_mode(ACSweepMode::Linear);
    for capacitance in [f64::NAN, 1e306] {
        for jfet in [false, true] {
            let mut circuit = load(100, "C1 g 0 1p");
            let g = circuit.get_node_index("g").unwrap();
            if jfet {
                let mut j = JFET::new("J1", 0, g, 0);
                j.model.cgs = capacitance;
                circuit.add_element(Box::new(j));
            } else {
                let mut m = Mosfet::new("M1", 0, g, 0, 0);
                m.model.length = 1.;
                m.model.cgbo = capacitance;
                circuit.add_element(Box::new(m));
            }
            let state = bias(&circuit);
            let planned = AcPlan::compile_with_bias(&circuit, Some(&state));
            assert_eq!(planned.is_some(), capacitance.is_finite());
            let hz = if capacitance.is_finite() { 100. } else { 0. };
            let cold = MNAMatrixComplex::stamp_ac_operating_point(&circuit, TAU * hz, &state)
                .solve_ac()
                .unwrap_err();
            let error = sweep
                .run_with_executor(&circuit, &SweepExecutor::new(3).unwrap())
                .unwrap_err();
            assert!(
                error.to_string().contains(&format!("at {hz} Hz: {cold}")),
                "{error}"
            );
        }
    }
}
