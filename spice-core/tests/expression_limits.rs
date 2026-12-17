use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, TransientAnalysis},
    circuit::{
        elements::{BehavioralCurrentSource, BehavioralVoltageSource},
        Circuit,
    },
    engine::SimulationSession,
    expression::{
        parse_behavioral_expr, EvalContext, Expr, ExpressionLimit, ExpressionParser,
        MAX_EXPRESSION_DEPTH, MAX_EXPRESSION_NODES,
    },
    parser::{JitCompiledExpr, JitExpressionCache, JitOptimizer},
    solver::MNAMatrix,
    SpicError,
};

fn deck(expression: &str) -> String {
    format!(".TITLE Bounds\nBGAIN out 0 V={{{expression}}}\nR1 out 0 1k\n")
}

fn assert_parse_error(expression: &str, reason: &str) {
    assert!(parse_behavioral_expr(expression).is_none());
    match SimulationSession::from_netlist(&deck(expression)) {
        Err(SpicError::Parse(message)) => {
            assert!(
                message.contains("BGAIN") && message.contains(reason),
                "{message}"
            )
        }
        _ => panic!("expected {reason} error"),
    }
}

#[test]
fn bounds_recursive_syntax_before_descending() {
    for (open, close) in [
        ("(", ")"),
        ("{", "}"),
        ("ABS(", ")"),
        ("MAX(1,", ")"),
        ("IF(1,2,", ")"),
        ("+", ""),
        ("-", ""),
        ("1^", ""),
    ] {
        let expression = format!("{}1{}", open.repeat(10_000), close.repeat(10_000));
        assert!(ExpressionParser::new(&expression).parse().is_none());
        assert_parse_error(&expression, "depth");
    }
}

#[test]
fn allows_the_last_supported_level_and_rejects_the_next() {
    // A voltage reference and 63 additions have 64 levels.
    let expression = format!("V(0){}", "+1".repeat(MAX_EXPRESSION_DEPTH - 1));
    let session = SimulationSession::from_netlist(&deck(&expression)).unwrap();
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    assert!((voltages[0] - (MAX_EXPRESSION_DEPTH - 1) as f64).abs() < 1e-10);
    assert_parse_error(&format!("{expression}+1"), "depth");

    // Deeply nested function calls take a different lowering path.
    let levels = MAX_EXPRESSION_DEPTH - 1;
    let expression = format!("{}V(0){}", "ABS(".repeat(levels), ")".repeat(levels));
    let session = SimulationSession::from_netlist(&deck(&expression)).unwrap();
    assert_eq!(DCAnalysis::new().run(session.circuit()).unwrap()[0], 0.0);
    assert_parse_error(&format!("ABS({expression})"), "depth");
}

#[test]
fn bounds_size_independently_of_depth() {
    let mut sum = String::from("1");
    for _ in 0..11 {
        sum = format!("({sum}+{sum})");
    }
    // 2048 leaves + 2047 additions + a negation.
    assert_eq!(MAX_EXPRESSION_NODES, 4096);
    let value = parse_behavioral_expr(&format!("-{sum}")).unwrap();
    assert_eq!(value.evaluate(&EvalContext::default()), Some(-2048.0));
    assert_parse_error(&format!("--{sum}"), "size");
    let oversized = Expr::Neg(Box::new(value));
    assert!(matches!(
        oversized.check_limits(),
        Err(ExpressionLimit::Size)
    ));
    assert!(oversized.evaluate(&EvalContext::default()).is_none());
}

fn chain(start: Expr, n: usize) -> Expr {
    (0..n).fold(start, |left, _| {
        Expr::Add(Box::new(left), Box::new(Expr::Number(1.0)))
    })
}

#[test]
fn typed_sources_report_analysis_errors_even_without_live_references() {
    for voltage in [true, false] {
        let mut circuit = Circuit::new("oversized source");
        let node = circuit.get_or_create_node("out");
        if voltage {
            let expression = chain(Expr::VoltageAt("0".into()), 1024);
            circuit.add_element(Box::new(BehavioralVoltageSource::new(
                "Btest", node, 0, expression,
            )));
        } else {
            let expression = chain(Expr::Number(0.0), 1024);
            circuit.add_element(Box::new(BehavioralCurrentSource::new(
                "Btest", node, 0, expression,
            )));
        }
        for error in [
            MNAMatrix::stamp_dc(&circuit).solve_dc().unwrap_err(),
            DCAnalysis::new().run(&circuit).unwrap_err(),
            ACAnalysis::new(10.0, 100.0, 2).run(&circuit).err().unwrap(),
            TransientAnalysis::new(1e-3, 1e-5)
                .run(&circuit)
                .err()
                .unwrap(),
        ] {
            assert!(
                matches!(&error, SpicError::Analysis(message) if message.contains("Btest") && message.contains("depth")),
                "{error}"
            );
        }
    }
}

#[test]
fn oversized_trees_can_be_rejected_copied_and_dropped_on_the_test_thread() {
    let expr = chain(Expr::VoltageAt("out".into()), 50_000);
    assert!(matches!(expr.check_limits(), Err(ExpressionLimit::Depth)));
    assert!(expr.evaluate(&EvalContext::default()).is_none());
    assert_eq!(JitCompiledExpr::compile(&expr).num_ops(), 0);
    assert!(JitExpressionCache::new()
        .compile_and_evaluate(&expr, &EvalContext::default())
        .is_none());
    assert!(JitOptimizer::new().optimize(&expr).check_limits().is_err());
}

#[test]
fn cloning_preserves_argument_order() {
    let expr = parse_behavioral_expr("IF(1, MAX(11,2) - 3, 2^4)").unwrap();
    assert_eq!(expr.clone().evaluate(&EvalContext::default()), Some(8.0));
}
