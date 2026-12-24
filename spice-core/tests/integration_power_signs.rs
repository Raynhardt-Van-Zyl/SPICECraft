//! Signs and chains around `^`. Expected values come from ordinary algebra.
//! ngspice 44.2 loses the sign of `(-2)^3`. Its behavioral sources agree in the
//! other cases. Its parameters refuse or misread some signs after an operator.
use spice_core::{
    engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession},
    Result,
};

fn value(session: Result<SimulationSession>) -> f64 {
    let mut session = session.unwrap();
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point");
    };
    real_node_value(session.circuit(), &voltages, "a").unwrap()
}

fn parameter(expression: &str) -> String {
    format!("* t\n.param x=3 y=2 k={expression}\nV1 a 0 {{k}}\nR1 a 0 1k\n.op\n.end\n")
}

fn source(expression: &str) -> String {
    format!("* t\nB1 a 0 V={expression}\nR1 a 0 1k\n.op\n.end\n")
}

#[test]
fn a_leading_minus_applies_to_the_whole_power() {
    for (expression, exact) in [
        ("-2^2", -4.),
        ("- 2 ^ 2", -4.),
        ("-2^2*3", -12.),
        ("2*(-3^2)", -18.),
        ("max(-20,-3^2)", -9.),
        ("-2^-2", -0.25),
        ("(-2)^2", 4.),
        ("(-2)^3", -8.),
        ("2^-2", 0.25),
        ("1-2^2", -3.),
        ("2*3^2", 18.),
        ("-3^2+1", -8.),
        ("+2^2", 4.),
        ("1e-1^2", 0.01),
    ] {
        for deck in [parameter(&format!("{{{expression}}}")), source(expression)] {
            for session in [
                SimulationSession::from_netlist_strict(&deck, "t"),
                SimulationSession::from_netlist(&deck),
            ] {
                let actual = value(session);
                assert!(
                    (actual - exact).abs() < 1e-7,
                    "{expression}: {actual}, expected {exact}"
                );
            }
        }
    }
    // Names of parameters behave like numbers.
    let actual = value(SimulationSession::from_netlist_strict(
        &parameter("{-x^y}"),
        "t",
    ));
    assert!((actual + 9.).abs() < 1e-7, "{actual}");
}

#[test]
fn a_sign_after_an_operator_follows_ngspice() {
    // ngspice reads the same text in two ways.
    for (expression, constant, behavioral) in [
        ("2*-3^2", 18., -18.),
        ("1+-2^2", 5., -3.),
        ("1--2^2", -3., 5.),
        ("18/-3^2", 2., -2.),
        ("--2^2", 4., 4.),
    ] {
        let deck = parameter(&format!("{{{expression}}}"));
        let actual = value(SimulationSession::from_netlist(&deck));
        assert!((actual - constant).abs() < 1e-7, "{expression}: {actual}");
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir")
            .err()
            .unwrap();
        let error = error.to_string();
        assert!(
            error.contains("t.cir:2") && error.contains("unclear power '-"),
            "{error}"
        );
        for session in [
            SimulationSession::from_netlist_strict(&source(expression), "t"),
            SimulationSession::from_netlist(&source(expression)),
        ] {
            let actual = value(session);
            assert!((actual - behavioral).abs() < 1e-7, "{expression}: {actual}");
        }
    }
}

#[test]
fn strict_import_checks_the_signs_on_device_cards() {
    // ngspice gives 5/9 V for the first card.
    for card in ["V1 a 0 {5*-x^2}", "V1 a 0 DC '1+-x^2'", "I1 0 a {5*-x^2}"] {
        let deck = format!("* t\n.param x=3\n{card}\nR1 a 0 1k\n.op\n");
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.expect(card).to_string();
        assert!(error.contains("t.cir:3: unclear power '-x^2'"), "{error}");
    }
}

#[test]
fn strict_import_finds_every_unclear_sign_in_a_constant() {
    for (expression, power) in [
        ("2*-3^2", "-3^2"),
        ("2*-x ^2", "-x ^2"),
        ("2/-3^2", "-3^2"),
        ("2*- 3 ^ 2", "- 3 ^ 2"),
        ("(x)--2^2", "-2^2"),
        ("x-+-2^2", "+-2^2"),
        ("--2^2", "--2^2"),
        ("max(1,--2^2)", "--2^2"),
        ("2*-1e-1^2", "-1e-1^2"),
        ("2*-1.5E+1^2", "-1.5E+1^2"),
        ("2*-max (1,3)^2", "-max (1,3)^2"),
        ("2*-(x)^(1+y)", "-(x)^(1+y)"),
        ("2*-é^2", "-é^2"),
        ("(2*3)*-(x+1)^y", "-(x+1)^y"),
        ("2*-{x}^2", "-{x}^2"),
    ] {
        let deck = parameter(&format!("{{{expression}}}")).replace("x=3", "x=3 é=3");
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.expect(expression).to_string();
        assert!(
            error.contains(&format!("t.cir:2: unclear power '{power}'")),
            "{expression}: {error}"
        );
    }
    // These forms have one reading.
    for (expression, exact) in [
        ("2*+3^2", 18.),
        ("2*3-x^2", -3.),
        ("1e-1-2^2", -3.9),
        ("2*(-3^2)", -18.),
        ("max(2,-x^2)", 2.),
        ("(x)-2^2", -1.),
        ("2*(-(3^2))", -18.),
        ("2*(-x)+2^2", -2.),
        ("-x*2^2", -12.),
        // Names that look like the start of `2^1e-1`.
        ("2^e-1^2", 7.),
        ("2^x1e-1^2", 7.),
    ] {
        let deck = parameter(&format!("{{{expression}}}")).replace("x=3", "x=3 e=3 x1e=3");
        let actual = value(SimulationSession::from_netlist_strict(&deck, "t"));
        assert!((actual - exact).abs() < 1e-7, "{expression}: {actual}");
    }
}

#[test]
fn strict_import_asks_for_brackets_around_a_negative_name() {
    // ngspice 44.2 gives another value, or refuses the parameter (`None`).
    // Its B sources and compatibility import give the second value.
    for (expression, part, ngspice, exact) in [
        ("2^-x+1", "-x", Some(7.), 1.125),
        ("3*-x+1", "-x", Some(8.), -8.),
        ("3 / - x - 1", "- x", Some(2.), -2.),
        ("3--x+1", "-x", Some(-1.), 7.),
        ("3*-(x+1)+1", "-(x+1)", Some(11.), -11.),
        ("3*-sqrt(4)+1", "-sqrt(4)", Some(5.), -5.),
        ("(1+2*-x+1)*3", "-x", Some(18.), -12.),
        ("2^-x", "-x", None, 0.125),
        ("1+3*+-x", "+-x", None, -8.),
        ("2*-{x}+1", "-{x}", None, -5.),
        // Two signs before an operand.
        ("--x+1", "--x", Some(-4.), 4.),
        ("+-x+1", "+-x", Some(2.), -2.),
        ("min(--x+1,9)", "--x", Some(-4.), 4.),
        ("2*--1", "--1", Some(-2.), 2.),
        ("2---1", "--1", Some(3.), 1.),
    ] {
        assert_ne!(ngspice, Some(exact));
        let deck = parameter(&format!("{{{expression}}}"));
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.expect(expression).to_string();
        let message = format!("t.cir:2: unclear sign '{part}', add parentheses");
        assert!(error.contains(&message), "{expression}: {error}");
        for session in [
            SimulationSession::from_netlist(&deck),
            SimulationSession::from_netlist_strict(&source(&expression.replace('x', "3")), "t"),
        ] {
            let actual = value(session);
            assert!((actual - exact).abs() < 1e-7, "{expression}: {actual}");
        }
    }
    // A sign before a number or at the start of an expression is clear.
    for (expression, exact) in [
        ("3*-2+x", -3.),
        ("x*-1", -3.),
        ("x--1+1", 5.),
        ("3*-.5*x", -4.5),
        ("-x+1", -2.),
        ("max(-x+1,-9)", -2.),
        ("1-(-x+1)", 3.),
        ("3*(-x)+1", -8.),
        ("2^(-x)+1", 1.125),
        ("3*+x", 9.),
        ("1--1", 2.),
        ("-(-x)", 3.),
    ] {
        let deck = parameter(&format!("{{{expression}}}"));
        let actual = value(SimulationSession::from_netlist_strict(&deck, "t"));
        assert!((actual - exact).abs() < 1e-7, "{expression}: {actual}");
    }
}

#[test]
fn strict_import_asks_for_brackets_in_a_chain_of_powers() {
    for expression in [
        "2^3^2",
        "2 ^ 3 ^ 2",
        "2^-1^2",
        "(1+1)^sqrt(9)^2",
        "2^(1+2)^2",
        "2^1e-1^2",
        "2^max (1,2)^2",
        "2^3^(1+1)",
        "2^3^max (1,2)",
        "2^{1+2}^2",
    ] {
        for deck in [parameter(&format!("{{{expression}}}")), source(expression)] {
            let error = SimulationSession::from_netlist_strict(&deck, "t.cir")
                .err()
                .unwrap();
            let error = error.to_string();
            let message = format!("unclear power '{expression}', add parentheses");
            assert!(
                error.contains("t.cir:2") && error.contains(&message),
                "{error}"
            );
        }
    }
    for (expression, exact) in [("(2^3)^2", 64.), ("2^(3^2)", 512.)] {
        for deck in [parameter(&format!("{{{expression}}}")), source(expression)] {
            let actual = value(SimulationSession::from_netlist_strict(&deck, "t"));
            assert!((actual - exact).abs() < 1e-5, "{expression}: {actual}");
        }
    }
    // Compatibility import keeps the value of earlier versions.
    for (expression, exact) in [("{2^3^2}", 512.), ("{2^-1^2}", 2.)] {
        let actual = value(SimulationSession::from_netlist(&parameter(expression)));
        assert!((actual - exact).abs() < 1e-5, "{expression}: {actual}");
    }
}

#[test]
fn separate_values_and_behavioral_cards_are_told_apart() {
    for deck in [
        "* t\nV1 a 0 PWL(0 2^2 1 3^2)\nR1 a 0 1k\n.op\n",
        "* t\nb1 a 0 V=1+-2^2+7\nR1 a 0 1k\n.op\n",
        "* t\n  B1 a 0 V=1+-2^2+7\nR1 a 0 1k\n.op\n",
        "* t\nB1 a 0 V=+-2^2+8\nR1 a 0 1k\n.op\n",
        "* t\nB1 a 0 V=-1-+-2^2+1\nR1 a 0 1k\n.op\n",
    ] {
        let actual = value(SimulationSession::from_netlist_strict(deck, "t"));
        assert!((actual - 4.).abs() < 1e-7, "{deck}: {actual}");
    }
}

#[test]
fn names_are_no_powers() {
    let device = "V1 n^1^2 0 4\nR1 n^1^2 a^ 1\nR2 a^ 0 1meg\n";
    let model = ".model D^2^3 D\nD1 0 n^1^2 D^2^3\n";
    let nested = "Xd (n^1^2) cell^2^3\n.subckt cell^2^3 (p^1^2)\nR1 p^1^2 0 1k\n.ends\n";
    let source = "E1 a 0 n^1^2 0 1\nR9 a 0 1k\n.ic V(n^1^2)=4\n";
    let deck = format!("* t\n{device}{model}{nested}{source}.op\n");
    let actual = value(SimulationSession::from_netlist_strict(&deck, "t"));
    assert!((actual - 4.).abs() < 1e-7, "{actual}");
    // The value behind such a name is checked.
    for card in [
        "R3 n^ 0 {2^3^2}",
        "B2 b 0 V=V(n^1^2)^3^2",
        ".ic V(n^1)={2^3^2}",
    ] {
        let deck = format!("* t\nV1 a 0 1\n{card}\n.op\n");
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.expect(card).to_string();
        assert!(error.contains("t.cir:3: unclear power"), "{error}");
        assert!(error.contains("^3^2'"), "{error}");
    }
}

#[test]
fn titles_may_contain_any_text() {
    for deck in [
        "* 2^3^2\nV1 a 0 1\nR1 a 0 1k\n.op\n",
        ".title 2^3^2\nV1 a 0 1\nR1 a 0 1k\n.op\n",
    ] {
        value(SimulationSession::from_netlist_strict(deck, "t"));
    }
}

#[test]
fn a_hostile_expression_is_refused_without_a_long_search() {
    let depth = 50_000;
    for expression in [
        format!("{}1{}", "1*-(".repeat(depth), ")^2".repeat(depth)),
        format!("{}2^2", "-".repeat(200_000)),
        format!("1*{}(2)^2", "- ".repeat(200_000)),
    ] {
        let deck = format!("* t\nV1 a 0 {{{expression}}}\nR1 a 0 1\n");
        let start = std::time::Instant::now();
        assert!(SimulationSession::from_netlist_strict(&deck, "t").is_err());
        // A search from each bracket or sign took more than 20 s.
        assert!(start.elapsed().as_secs() < 10);
    }
    // The deepest expression that the parser reads is still searched.
    let nested = format!("{}2*-x{}", "(".repeat(60), ")".repeat(60));
    let error = SimulationSession::from_netlist_strict(&parameter(&format!("{{{nested}}}")), "t");
    let error = error.err().unwrap().to_string();
    assert!(error.contains("unclear sign '-x'"), "{error}");
}
