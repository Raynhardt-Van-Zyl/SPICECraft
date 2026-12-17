use spice_core::{
    analysis::DCAnalysis,
    expression::{parse_behavioral_expr, EvalContext, Expr},
    parser::{parse_netlist, parse_netlist_document},
};

#[test]
fn scalar_and_parameter_division_use_the_full_finite_range() {
    for (source, expected) in [
        ("1e-40/1e-40", 1.0),
        ("-1e-300/1e-300", -1.0),
        ("5e-324/5e-324", 1.0),
        ("5e-324/-5e-324", -1.0),
        ("0/5e-324", 0.0),
    ] {
        let expression = parse_behavioral_expr(source).unwrap();
        assert_eq!(
            expression.evaluate(&EvalContext::default()),
            Some(expected),
            "{source}"
        );
        let deck = format!(".PARAM VALUE={{{source}}}\nV1 in 0 {{VALUE}}\n");
        let document = parse_netlist_document(&deck).unwrap();
        assert_eq!(document.parameters.scalars["VALUE"], expected, "{source}");
    }
}

#[test]
fn invalid_division_cannot_supply_a_parameter_value() {
    for source in ["1/0", "1/-0", "1/1e-310", "1/(1e308*1e308)", "1/SQRT(-1)"] {
        let expression = parse_behavioral_expr(source).unwrap();
        assert_eq!(
            expression.evaluate(&EvalContext::default()),
            None,
            "{source}"
        );
        let deck = format!(".PARAM VALUE={{{source}}}\nV1 in 0 {{VALUE}}\n");
        let error = parse_netlist_document(&deck).unwrap_err().to_string();
        assert!(error.contains(".PARAM VALUE"), "{source}: {error}");
    }
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let expression = Expr::Div(Box::new(Expr::Number(value)), Box::new(Expr::Number(1.0)));
        assert_eq!(expression.evaluate(&EvalContext::default()), None);
    }
}

#[test]
fn affine_division_does_not_form_an_overflowing_reciprocal() {
    for (source, expected) in [
        ("1e-40*V(in)/1e-40", 2.0),
        ("5e-324*V(in)/5e-324", 2.0),
        ("(1e-307*V(in)+2e-307)/-1e-310", -4000.0),
        ("(5e-324/5e-324)*V(in)", 2.0),
        ("(V(in)-V(in))/5e-324", 0.0),
    ] {
        let deck = format!("V1 in 0 2\nB1 out 0 V={{{source}}}\n");
        let circuit = parse_netlist(&deck).unwrap();
        let result = DCAnalysis::new().run(&circuit).unwrap();
        let out = result[circuit.get_node_index("out").unwrap() - 1];
        assert!((out - expected).abs() < 1e-9, "{source}: {out}");
    }
}

#[test]
fn affine_division_reports_zero_overflow_and_lost_coefficients() {
    for (source, reason) in [
        ("V(in)/0", "division by zero"),
        ("V(in)/-0", "division by zero"),
        ("V(in)/5e-324", "non-finite"),
        ("V(in)/1e308", "underflow"),
        ("1e-200*V(in)/1e200", "underflow"),
    ] {
        let deck = format!("V1 in 0 1\nB1 out 0 V={{{source}}}\n");
        let circuit = parse_netlist(&deck).unwrap();
        let error = DCAnalysis::new().run(&circuit).unwrap_err().to_string();
        assert!(
            error.contains("B1") && error.contains(reason),
            "{source}: {error}"
        );
    }
}
