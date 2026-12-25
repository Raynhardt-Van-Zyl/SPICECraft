//! Ordered C/B/E charge terms in sparse bipolar AC sweeps.
use super::*;
use crate::{
    analysis::{ACAnalysis, ACSweepMode, DCAnalysis, SweepExecutor},
    circuit::elements::BJTState,
    parser::parse_netlist,
};
use std::{f64::consts::TAU, fmt::Write};

use super::super::real_residual::ac_residual_is_rounding;

fn load(deck: &str, padding: usize) -> Circuit {
    let mut deck = deck.to_owned();
    for i in 0..padding {
        writeln!(deck, "R{i} n{i} 0 1k").unwrap();
    }
    parse_netlist(&deck).unwrap()
}

fn bias(circuit: &Circuit) -> ElementState {
    DCAnalysis::new().operating_point_state(circuit).unwrap().1
}

#[test]
fn transistor_storage_alone_shares_the_sparse_plan_at_the_threshold() {
    let sweep = ACAnalysis::new(0., 8e7, 5).with_sweep_mode(ACSweepMode::Linear);
    let pool = SweepExecutor::new(3).unwrap();
    for n in [99, 100, 101] {
        let circuit = load(
            "Vb b 0 DC .51 AC 1 28\nQ1 0 b 0 N\n.model N NPN(TF=7n TR=1n VAF=31 VAR=50)\n",
            n - 2,
        );
        let state = bias(&circuit);
        assert!(AcPlan::compile(&circuit).is_none());
        let plan = AcPlan::compile_with_bias(&circuit, Some(&state));
        assert_eq!(plan.is_some(), n >= 100);
        let rows = sweep.run_with_executor(&circuit, &pool).unwrap();
        // This single dynamic entry already has a DC shunt. Neither the
        // zero-frequency point nor a new worker should repeat symbolic LU.
        let factors = if n >= 100 && !cfg!(feature = "experimental-ac-scalar") {
            5
        } else {
            0
        };
        assert_eq!(pool.take_factorization_counts(), (0, factors));
        if let Some(plan) = plan {
            assert!(plan.reactive_slots.is_empty());
            assert_eq!(plan.bjts.len(), 1);
            assert!(plan.bjts[0].slopes[2] < 0.);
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

#[test]
fn tied_terminals_and_interleaved_devices_keep_their_original_addition_order() {
    let mut circuit = load(
        "Vb b 0 DC .58 AC 1 30\nVc c 0 DC .14 AC .2 -20\nVe e 0 DC .03 AC .1 28\n\
         Ca b e 1.1p\nQactive c b e N\nCm c b 57p\nQdiode b b e N\nQmirror b e b P\n\
         D1 0 b DD\nQshort b b b N\nCz e b 7.1p\nL1 c out 8u\nRload out 0 1k\n\
         .model N NPN(CJE=15p CJC=6p TF=7n TR=11n VAF=23 VAR=19)\n\
         .model P PNP(CJE=12p CJC=7p TF=4n TR=1n VAF=-31 VAR=50)\n\
         .model DD D(CJO=47p RS=17)\n",
        93,
    );
    let active = circuit
        .elements()
        .iter()
        .position(|e| e.get_name().eq_ignore_ascii_case("Qactive"))
        .unwrap();
    for temp in [27., 68.] {
        circuit.set_temperature(temp).unwrap();
        let mut state = bias(&circuit);
        for limited in [false, true] {
            if limited {
                // Use the stored junction tangent, independently of the
                // terminal voltage differences that produced the DC bias.
                let mut q = state.bjt_state(active).unwrap().clone();
                q.vbe = -0.17;
                q.vbc = 0.36;
                state.set_bjt_state(active, q);
            }
            let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
            assert_eq!(plan.bjts.len(), 4);
            assert_eq!(plan.bjts[0].slopes[2] == 0., limited);
            assert!(plan.bjts[2].slopes[2] > 0.);
            let mut workspace = SparseSolver::default();
            for omega in [0., f64::from_bits(1), 2.3, TAU * 12_345_678., TAU * 37e6] {
                let x = plan.solve(omega, &mut workspace).unwrap();
                check_point(&circuit, &state, &plan, omega, &x);
            }
        }
    }
}

#[test]
fn series_resistances_put_the_charges_on_private_nodes() {
    // Six private nodes and two source branches complete 100 unknowns.
    let circuit = load(
        "Vb b 0 DC .68 AC 1 30\nVc c 0 DC .5 AC .2 -20\nQactive c b 0 R\nQtied b b 0 R\n\
         .model R NPN(RB=90 RC=12 RE=3 CJE=15p CJC=6p TF=7n TR=11n VAF=23 VAR=19)\n",
        90,
    );
    let state = bias(&circuit);
    let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
    assert_eq!((plan.equations.num_nodes, plan.bjts.len()), (100, 2));
    let mut workspace = SparseSolver::default();
    for omega in [0., 2.3, TAU * 12_345_678., TAU * 37e9] {
        let x = plan.solve(omega, &mut workspace).unwrap();
        check_point(&circuit, &state, &plan, omega, &x);
        assert_eq!(plan.equations.node_solution(&x).len(), 92);
    }
    let id = |name| {
        let mut names = circuit.elements().iter().map(|e| e.get_name());
        names.position(|n: &str| n.eq_ignore_ascii_case(name))
    };
    // The terminals of the second device are joined, its junctions are not.
    let [c, b, _] = plan
        .equations
        .intrinsic_nodes(id("Qtied").unwrap())
        .unwrap();
    assert_ne!(c, b);

    let small = load(
        "Vb b 0 DC .68 AC 1\nQ1 b b 0 R\n.model R NPN(RB=90 RC=12 RE=3 TF=7n)\n",
        94,
    );
    // One unknown fewer keeps the dense path.
    let state = bias(&small);
    assert!(AcPlan::compile_with_bias(&small, Some(&state)).is_none());
}

#[test]
fn compiled_residuals_do_not_take_private_voltages_for_currents() {
    // The base behind RB is at 1 V, and no current exceeds 1.1 mA. The idle
    // source keeps its node at 0 V and has no current.
    let circuit = load(
        "Vb b 0 AC 1\nQ1 0 b 0 R\nVidle z 0 0\n.model R NPN(RB=90 CJE=15p)\n\
         Rb b 0 1k\nCb b 0 1p\n",
        96,
    );
    let state = bias(&circuit);
    let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
    let settled = DVector::zeros(plan.equations.num_nodes);
    let exact = plan.solve(1e6, &mut SparseSolver::default()).unwrap();
    let values = plan.coefficients(1e6).unwrap();
    let point = Point {
        plan: &plan,
        values: &values,
    };
    let idle = plan.equations.branch_current_index("vidle").unwrap();
    // 101 ε of 1 mA is 2.2e-17 A.
    for (current, expected) in [(1e-17, true), (1e-16, false), (1e-14, false)] {
        let mut x = exact.clone();
        x[idle] = current.into();
        let accepted = ac_residual_is_rounding(&point, &x, &settled);
        assert_eq!(accepted, expected, "{current}");
    }
}

#[test]
fn an_early_term_can_hide_the_base_diagonal_at_unit_frequency() {
    let mut circuit = load("Vb b 0 AC 1 15\nVc c 0 AC .4 39\n", 96);
    let b = circuit.get_node_index("b").unwrap();
    let c = circuit.get_node_index("c").unwrap();
    let mut q = BJT::new("Q", c, b, 0, 0);
    // At Vbc=VAF the direct transport slope vanishes, while the
    // cross derivative is negative. Cancel it with two fixed capacitors.
    q.model.vaf = 0.25;
    q.model.tf = 1e-9;
    q.model.mje = 0.;
    q.model.mjc = 0.;
    let total = -Bipolar::from(&q).ac_charge_slopes(0.5, 0.25)[2];
    q.model.cje = total * 0.625;
    q.model.cjc = total - q.model.cje;
    let [be, bc, cross] = Bipolar::from(&q).ac_charge_slopes(0.5, 0.25);
    assert!(cross < 0.);
    assert_eq!(cross + (be + bc), 0.);
    let omega = (1..100)
        .map(|k| TAU * f64::from(k))
        .find(|w| w * cross + (w * be + w * bc) != 0.)
        .unwrap();
    let mut state = ElementState::new();
    let mut junctions = BJTState::default_with_vbe(0.5);
    junctions.vbc = 0.25;
    state.set_bjt_state(circuit.elements().len(), junctions);
    circuit.add_element(Box::new(q));
    let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
    for w in [1., omega] {
        let x = plan.solve(w, &mut SparseSolver::default()).unwrap();
        check_point(&circuit, &state, &plan, w, &x);
        let bb = plan.bjts[0].slots[1][1];
        assert_eq!(
            plan.coefficients(w).unwrap()[bb].im,
            w * cross + (w * be + w * bc)
        );
    }
}

#[test]
fn static_missing_or_malformed_storage_stays_on_the_ordinary_path() {
    let mut circuit = load("Vb b 0 AC 1\nQstatic 0 b 0 N\n.model N NPN\n", 98);
    let mut state = bias(&circuit);
    assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_none());
    let b = circuit.get_node_index("b").unwrap();
    circuit.add_element(Box::new(Capacitor::new("C", b, 0, 5e-12)));
    assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_some());
    let id = circuit.elements().len();
    for case in 0..6 {
        let mut q = BJT::new("Qbad", 0, b, 0, 0);
        q.model.tf = 1e-9;
        let mut junctions = BJTState::default_with_vbe(0.85);
        match case {
            0 => (), // no saved bias
            1 => junctions.vbc = f64::INFINITY,
            2 => q.model.vaf = f64::from_bits(1),
            3 => q.model.tr = -1.,
            4 => q.model.tf = f64::MAX, // finite time, overflowing slope
            _ => q.node_e = circuit.node_count(),
        }
        if case != 0 {
            state.set_bjt_state(id, junctions);
        }
        circuit.add_element(Box::new(q));
        assert!(
            AcPlan::compile_with_bias(&circuit, Some(&state)).is_none(),
            "case {case}"
        );
        circuit.elements_mut().pop();
    }
}

#[test]
fn invalid_and_overflowing_charges_report_the_first_failing_frequency() {
    let sweep = ACAnalysis::new(0., 200., 3).with_sweep_mode(ACSweepMode::Linear);
    for c in [f64::NAN, 1e306] {
        let mut circuit = load("Vb b 0 AC 1\n", 98);
        let mut q = BJT::new("Q", 0, circuit.get_node_index("b").unwrap(), 0, 0);
        q.model.cje = c;
        q.model.mje = 0.;
        circuit.add_element(Box::new(q));
        let state = bias(&circuit);
        let planned = AcPlan::compile_with_bias(&circuit, Some(&state));
        assert_eq!(planned.is_some(), c.is_finite());
        let hz = if c.is_finite() { 100. } else { 0. };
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
