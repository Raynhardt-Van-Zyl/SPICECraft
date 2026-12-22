//! Compiled affine stamps, branch ownership and ordinary-path guards.
use super::*;
use crate::{
    analysis::{ACAnalysis, ACSweepMode, SweepExecutor},
    circuit::Element,
    expression::{parse_behavioral_expr, Expr, MAX_EXPRESSION_DEPTH},
    parser::parse_netlist,
    solver::sparse_solver::take_factorization_counts,
};
use std::fmt::Write;

fn bank(n: usize) -> Circuit {
    // Five nodes and three named branches. The node TIME is not a time variable.
    let mut deck = String::from(
        ".PARAM GAIN=2\n\
         Fcopy copy 0 Bdrive -3\n\
         Bdrive out 0 V={GAIN*V(time)+10*I(Bdrive)+1u*I(Bconstant)+7}\n\
         Bload load copy I={2m*V(out,time)+I(Vin)+4}\n\
         Vin time 0 AC 1 30\nBconstant bias 0 V=2\nBoffset bias 0 I=4\n\
         Rin time bias 1k\nRload load 0 1k\nRcopy copy 0 1k\nRout out 0 1k\n\
         Cbridge load copy 1n\nBtied load load I={I(Vin)+5m*V(time)}\n",
    );
    for i in 0..n - 8 {
        writeln!(deck, "Rpad{i} p{i} 0 1k").unwrap();
    }
    parse_netlist(&deck).unwrap()
}

#[test]
fn live_and_scalar_voltage_branches_set_the_threshold_and_preserve_active_slots() {
    for n in [99, 100, 101] {
        let circuit = bank(n);
        let plan = AcPlan::compile(&circuit);
        assert_eq!(plan.is_some(), n >= 100);
        let Some(plan) = plan else { continue };
        assert_eq!(plan.equations.num_nodes, n);
        for (offset, name) in ["VIN", "bDrive", "Bconstant"].into_iter().enumerate() {
            assert_eq!(
                plan.equations.branch_current_index(name),
                Some(n - 3 + offset)
            );
        }
        for name in ["Boffset", "Bload", "Btied"] {
            assert_eq!(plan.equations.branch_current_index(name), None);
        }
        let mut workspace = SparseSolver::default();
        // Cbridge drops both off-diagonals at DC and when ωC underflows.
        for omega in [1e4, 0., f64::from_bits(1), 2.3e8] {
            let solution = plan.solve(omega, &mut workspace).unwrap();
            check_point(&circuit, &ElementState::default(), &plan, omega, &solution);
        }
    }
}

#[test]
fn full_pattern_sweep_does_one_symbolic_analysis_on_the_caller() {
    let pool = SweepExecutor::new(3).unwrap();
    let mut circuit = bank(100);
    take_factorization_counts();
    ACAnalysis::new(1., 1e6, 5)
        .with_sweep_mode(ACSweepMode::Linear)
        .run_with_executor(&circuit, &pool)
        .unwrap();
    assert_eq!(take_factorization_counts(), (1, 0));
    assert_eq!(pool.take_factorization_counts(), (0, 5));
    circuit
        .elements_mut()
        .retain(|e| !e.get_name().eq_ignore_ascii_case("Cbridge"));
    assert!(AcPlan::compile(&circuit).is_none());
}

#[test]
fn invalid_live_references_and_malformed_branches_keep_ordinary_diagnostics() {
    let check = |device: Box<dyn Element>, reason: &str| {
        let mut circuit = bank(100);
        circuit.add_element(device);
        assert!(AcPlan::compile(&circuit).is_none());
        let error = MNAMatrixComplex::stamp_ac(&circuit, 1.)
            .solve_ac()
            .unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    };
    for (expression, reason) in [
        ("V(absent)-V(absent)", "unknown node"),
        ("I(Bload)", "supported AC branch current"),
        ("V(time)*TIME", "TIME-dependent"),
        ("V(time)^2", "non-affine"),
        ("V(time)*1e308*1e308", "non-finite"),
    ] {
        let expr = parse_behavioral_expr(expression).unwrap();
        check(
            Box::new(BehavioralCurrentSource::new("Bbad", 1, 0, expr)),
            reason,
        );
    }
    let mut expr = Expr::Number(1.);
    for _ in 0..=MAX_EXPRESSION_DEPTH {
        expr = Expr::Neg(Box::new(expr));
    }
    check(
        Box::new(BehavioralVoltageSource::new("Bbad", 1, 0, expr)),
        "maximum depth",
    );
    for (name, p, reason) in [
        ("bDRIVE", 1, "ambiguous"),
        ("Bbad", 200, "outside the circuit"),
    ] {
        check(
            Box::new(BehavioralVoltageSource::new(name, p, 0, Expr::Number(1.))),
            reason,
        );
    }
}

#[test]
fn time_only_sources_retain_the_passive_stamp_without_a_named_branch() {
    let expr = parse_behavioral_expr("SIN(TIME)").unwrap();
    for source in [
        Box::new(BehavioralCurrentSource::new("Btime", 1, 0, expr.clone())) as Box<dyn Element>,
        Box::new(BehavioralVoltageSource::new("Btime", 1, 0, expr)),
    ] {
        let mut circuit = bank(100);
        circuit.add_element(source);
        assert!(AcPlan::compile(&circuit).is_none());
        let mut mna = MNAMatrixComplex::stamp_ac(&circuit, 1.);
        assert_eq!(mna.eq.branch_current_index("Btime"), None);
        mna.solve_ac().unwrap();
    }
}
