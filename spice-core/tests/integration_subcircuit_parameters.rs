//! Parameters on `.SUBCKT` and X cards and local `.PARAM` cards. The scope
//! rules match ngspice 44.2, which gives the same voltages.
use spice_core::{analysis::DCAnalysis, engine::SimulationSession};

fn sessions(deck: &str) -> [spice_core::Result<SimulationSession>; 2] {
    [
        SimulationSession::from_netlist_strict(deck, "cell.cir"),
        SimulationSession::from_netlist(deck),
    ]
}

fn deck(cards: &str) -> String {
    format!("* cells\nV1 a 0 2\nRo o 0 1k\n{cards}\n.op\n.end\n")
}

fn output(session: &SimulationSession) -> f64 {
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    voltages[session.circuit().get_node_index("o").unwrap() - 1]
}

/// Each cell is a resistor from 2 V to a load of 1 kohm.
#[test]
fn values_follow_the_call_the_defaults_and_the_caller() {
    for (cards, kilohms) in [
        (
            "X1 a o s\n.subckt s p n PARAMS: r=2k\nR1 p n {r}\n.ends",
            2.,
        ),
        (
            "X1 a o s PARAMS: r=3k\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            3.,
        ),
        (
            "X1 a o s params:r=3k\n.subckt s p n params:r=1k\nR1 p n {r}\n.ends",
            3.,
        ),
        (
            "X1 a o s R = 3k\n.subckt s p n\n+ r = 1k\nR1 p n r\n.ends",
            3.,
        ),
        (
            "X1 a o s r='1k + 2k'\n.subckt s p n r=1k\nR1 p n 'r'\n.ends",
            3.,
        ),
        (
            "X1 a o s r={max(3k, 1k)} q=5\n.subckt s p n r=1k q=2\nR1 p n {r}\n.ends",
            3.,
        ),
        // Defaults follow the values of the call.
        (
            "X1 a o s r=3k\n.subckt s p n r=1k q={2*r}\nR1 p n {q}\n.ends",
            6.,
        ),
        // A call evaluates its values outside the definition.
        (
            ".param r=3k\nX1 a o s r={r}\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            3.,
        ),
        (
            ".param r=1k q=3k\nX1 a o s r={q} q={r}\n.subckt s p n r=5 q=5\nR1 p n {r}\n.ends",
            3.,
        ),
        // Local parameters, before and after their use.
        (
            "X1 a o s r=3k\n.subckt s p n r=1k\n.param q={r+1k}\nR1 p n {q}\n.ends",
            4.,
        ),
        (
            "X1 a o s r=3k\n.subckt s p n r=1k\nR1 p n {q}\n.param q={r+1k}\n.ends",
            4.,
        ),
        (
            ".param q=9k\nX1 a o s\n.subckt s p n\n.param q=3k\nR1 p n {q}\n.ends",
            3.,
        ),
        // A global keeps its value when a cell hides a name that it used.
        (
            ".param q=9k g={q}\nX1 a o s q=1k\n.subckt s p n q=1\nR1 p n {g}\n.ends",
            9.,
        ),
        // Names of the caller reach a nested cell, and hide globals.
        (
            "X1 a o t\n.subckt t p n\n.param q=3k\nX2 p n s\n.ends\n\
          .subckt s p n\nR1 p n {q}\n.ends",
            3.,
        ),
        (
            ".param q=1k\nX1 a o t q=3k\n.subckt t p n q=5\nX2 p n s\n.ends\n\
          .subckt s p n\nR1 p n {q}\n.ends",
            3.,
        ),
        (
            ".param q=1k\nX1 a o t q=3k\n.subckt t p n q=5\nX2 p n s\n.ends\n\
          .subckt s p n r={q}\nR1 p n {r}\n.ends",
            3.,
        ),
        // The same definition with different values, in series.
        (
            "X1 a o t r=1k\n.subckt t p n r=2k\n.param q={3*r}\nX2 p m s r={q}\nX3 m n s\n.ends\n\
          .subckt s p n r=500\nR1 p n {r}\n.ends",
            3.5,
        ),
        // A declared M is an ordinary parameter.
        ("X1 a o s m=2\n.subckt s p n m=1\nR1 p n {m*1k}\n.ends", 2.),
    ] {
        for session in sessions(&deck(cards)) {
            let session = session.unwrap_or_else(|error| panic!("{error}\n{cards}"));
            let expected = 2. / (1. + kilohms);
            let actual = output(&session);
            assert!(
                (actual - expected).abs() < 1e-8,
                "{actual} {expected}\n{cards}"
            );
        }
    }
}

#[test]
fn every_device_reads_the_values_of_its_instance() {
    // Each cell drives 1 kohm with 3 mA or 3 V times its gain, for k = 3.
    for card in [
        "V1 n 0 {k}",
        "I1 0 n {k*1m}",
        "E1 n 0 p 0 {k/2}",
        "G1 0 n p 0 {k*0.5m}",
        "B1 n 0 V=V(p)*k/2",
        "E1 n 0 POLY(1) p 0 {k-1} {(4-k)/2}",
        "R1 p x 1k\nVs x 0 0\nF1 0 n Vs {k/2}",
        "R1 p x 1k\nVs x 0 0\nH1 n 0 Vs {k*500}",
        "R1 p x 1k\nVs x 0 0\nH1 n 0 POLY(1) Vs 0 {k*500}",
    ] {
        let cards = format!("X1 a o s k=3\n.subckt s p n k=1\n{card}\n.ends");
        for session in sessions(&deck(&cards)) {
            let session = session.unwrap_or_else(|error| panic!("{error}\n{cards}"));
            let actual = output(&session);
            assert!((actual - 3.).abs() < 1e-5, "{card}: {actual}");
        }
    }
}

#[test]
fn local_models_take_the_values_of_each_instance() {
    let thermal = 8.617_333_262_145e-5 * 300.15;
    // Two cells share one definition. 1 mA sets V = N Vt ln(1 + I/IS).
    let cards = "Ia 0 u 1m\nIb 0 w 1m\nXa u cell\nXb w cell is=1p n=2\n\
                 .subckt cell p is=1f n=1\n.param area=1\nD1 p 0 DX\n\
                 .model DX D(IS={is*area} N={n})\n.ends";
    for session in sessions(&deck(cards)) {
        let session = session.unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        for (node, saturation, emission) in [("u", 1e-15, 1.), ("w", 1e-12, 2.)] {
            let index = session.circuit().get_node_index(node).unwrap() - 1;
            let expected = emission * thermal * (1e-3_f64 / saturation).ln_1p();
            let actual = voltages[index];
            assert!(
                (actual - expected).abs() < 1e-6,
                "{node}: {actual} {expected}"
            );
        }
    }
}

#[test]
fn errors_name_the_card_the_parameter_and_the_instance() {
    for (cards, line, reasons) in [
        (
            "X1 a o s q=1\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            4,
            ["'s' has no parameter 'q'", ""],
        ),
        (
            "X1 a o s m=2\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            4,
            ["no parameter 'm'", ""],
        ),
        // A call cannot set a local parameter.
        (
            "X1 a o s q=1\n.subckt s p n\n.param q=1k\nR1 p n {q}\n.ends",
            4,
            ["no parameter 'q'", ""],
        ),
        (
            "X1 a o s r=1 R=2\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            4,
            ["set twice", ""],
        ),
        (
            "X1 a o s\n+ r=\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            5,
            ["r=''", ""],
        ),
        (
            "X1 a o s PARAMS: r\n.subckt s p n r=1k\nR1 p n {r}\n.ends",
            4,
            ["found 'r'", ""],
        ),
        (
            "X1 a o s\n.subckt s p n PARAMS: r\nR1 p n 1k\n.ends",
            5,
            ["found 'r'", ""],
        ),
        (
            "X1 a o s\n.subckt s p n r=1k\n+ r=2k\nR1 p n {r}\n.ends",
            6,
            ["declared twice", "'r'"],
        ),
        (
            "X1 a o s\n.subckt s p n r=1k\n.param q=1\n+ r=2k\nR1 p n {r}\n.ends",
            7,
            ["declared twice", ""],
        ),
        (
            "X1 a o s\n.subckt s p n\n.param q\nR1 p n 1k\n.ends",
            6,
            ["found 'q'", ""],
        ),
    ] {
        let [strict, permissive] = sessions(&deck(cards)).map(|s| s.err().map(|e| e.to_string()));
        let strict = strict.unwrap_or_else(|| panic!("accepted {cards}"));
        for reason in reasons {
            assert!(strict.contains(reason), "{reason}: {strict}\n{cards}");
        }
        assert!(
            strict.contains(&format!("cell.cir:{line}: ")),
            "{line}: {strict}\n{cards}"
        );
        let permissive = permissive.unwrap_or_else(|| panic!("permissive import accepted {cards}"));
        assert!(
            permissive
                .to_uppercase()
                .contains(&reasons[0].to_uppercase()),
            "{permissive}\n{cards}"
        );
    }

    // These depend on the values of one instance.
    for (cards, path, reason) in [
        // The caller or a global has the name too, but it is declared later.
        (
            ".param r=9k\nX1 a o s\n.subckt s p n q={r} r=1k\nR1 p n {q}\n.ends",
            "X1",
            "Q='{r}'",
        ),
        (
            ".param r=9k\nX1 a o s\n.subckt s p n\n.param q={r}\n.param r=1k\nR1 p n {q}\n.ends",
            "X1",
            "Q='{r}'",
        ),
        (
            ".param r=9k\nX1 a o s\n.subckt s p n r={r}\nR1 p n {r}\n.ends",
            "X1",
            "R='{r}'",
        ),
        (
            "X1 a o t\n.subckt t p n\nX2 p n s r=0\n.ends\n\
          .subckt s p n r=1\n.param g={1/r}\nR1 p n {g}\n.ends",
            "X1.X2",
            "G='{1/r}'",
        ),
        (
            "X1 a o t\n.subckt t p n\nX2 p n s r={zz}\n.ends\n\
          .subckt s p n r=1\nR1 p n {r}\n.ends",
            "X1.X2",
            "r='{zz}'",
        ),
        (
            "X1 a o t\n.subckt t p n\nX2 p n s\n.ends\n\
          .subckt s p n r=1\nR1 p n {zz}\n.ends",
            "X1.X2.R1",
            "ZZ",
        ),
    ] {
        for session in sessions(&deck(cards)) {
            let error = session
                .err()
                .unwrap_or_else(|| panic!("accepted {cards}"))
                .to_string();
            assert!(error.contains(&format!("'{path}'")), "{path}: {error}");
            assert!(error.contains(reason), "{reason}: {error}");
        }
    }
}

#[test]
fn strict_import_checks_a_local_model_with_the_values_of_each_call() {
    let cards = |value: &str| {
        format!(
            "Ia 0 u 1m\nX1 u t\n.subckt t p\nX2 p s\nX3 p s c2={value}\n.ends\n\
             .subckt s p c2=0\nQ1 p p 0 QX\n.model QX NPN(IS=1f BF=100 C2={{c2}})\n.ends"
        )
    };
    assert!(SimulationSession::from_netlist_strict(&deck(&cards("0")), "cell.cir").is_ok());
    let error = SimulationSession::from_netlist_strict(&deck(&cards("1")), "cell.cir")
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("X1.X3.QX") && error.contains("C2=1"),
        "{error}"
    );
}

#[test]
fn strict_import_keeps_its_line_numbers_where_no_parameter_is_involved() {
    // These cards need a name that only their caller has.
    for card in [
        "R1 p n {q} TC1=0",
        "E1 x 0 POLY(1) p 0 0 {q/3k}\nR1 x n 3k\nR2 p 0 1",
    ] {
        let cards = format!(
            "X1 a o t q=3k\n.subckt t p n q=5\nX2 p n s\n.ends\n.subckt s p n\n{card}\n.ends"
        );
        for session in sessions(&deck(&cards)) {
            let actual = output(&session.unwrap_or_else(|error| panic!("{error}\n{cards}")));
            assert!((actual - 0.5).abs() < 1e-6, "{card}: {actual}");
        }
    }
    let strict = |cards: &str| {
        let [strict, _] = sessions(&deck(cards));
        strict.err().map(|error| error.to_string()).unwrap()
    };
    for (card, line) in [("R1 p n {q} TC1=0", 6), ("E1 n 0 POLY(1) p 0 0 {q}", 6)] {
        let error = strict(&format!("X1 a o s\n.subckt s p n\n{card}\n.ends"));
        assert!(error.contains(&format!("cell.cir:{line}: ")), "{error}");
    }
    // The path to a definition skips the assignments of the call.
    let error = strict(
        "X1 a o t r=1\n.subckt t p n r=2\nX2 p n s\n.ends\n.subckt s p n\nD1 p n absent\n.ends",
    );
    assert!(error.contains("X1.X2.D1"), "{error}");
}

#[test]
fn nested_calls_cannot_expand_without_a_limit() {
    let mut cards = String::from("X1 a o c0\n");
    for level in 0..40 {
        let next = level + 1;
        cards.push_str(&format!(
            ".subckt c{level} p n k=1\nX1 p n c{next} k={{k}}\nX2 p n c{next} k={{k}}\n.ends\n"
        ));
    }
    cards.push_str(".subckt c40 p n k=1\nR1 p n {k*1k}\n.ends");
    let error = SimulationSession::from_netlist(&deck(&cards))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("more than 200000 components"), "{error}");
}
