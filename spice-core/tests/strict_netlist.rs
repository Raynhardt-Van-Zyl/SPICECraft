use spice_core::{
    engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_prepared_netlist, parse_prepared_netlist_strict},
    SpicError,
};

const FILE: &str = "models/bench α.cir";

fn rejected(deck: &str, line: usize, tokens: &[&str]) {
    let error = |e| match e {
        Some(SpicError::Parse(message)) => message,
        _ => panic!("expected a strict parse failure for {deck}"),
    };
    // Fail at ingestion, before a reusable document can lose its source.
    let message = error(parse_prepared_netlist_strict(deck, FILE).err());
    assert_eq!(
        message,
        error(SimulationSession::from_netlist_strict(deck, FILE).err())
    );
    assert!(message.starts_with(&format!("{FILE}:{line}:")), "{message}");
    for token in tokens {
        assert!(message.contains(token), "{message} should identify {token}");
    }
}

fn voltage(mut session: SimulationSession, node: &str) -> f64 {
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected operating point");
    };
    real_node_value(session.circuit(), &voltages, node).unwrap()
}

#[test]
fn external_access_and_conditional_selection_fail_before_simulation() {
    let load = "I1 0 x 1m\nD1 x 0 NONEXISTENT\n.op";
    rejected(
        &format!("* Missing model\n.InClUdE missing.lib\n{load}"),
        2,
        &[".InClUdE", "missing.lib"],
    );
    rejected(load, 2, &["D1", "NONEXISTENT"]);
    for directive in [
        ".lib device.lib tt",
        ".inc other.cir",
        ".control",
        ".endc",
        ".endif",
        ".else",
        ".options quiet",
        ".endless",
    ] {
        rejected(
            directive,
            1,
            &[directive.split_whitespace().next().unwrap()],
        );
    }
    let conditional = "* Conditional load\nV1 x 0 1\nR1 x y 1k\n.if (1)\nR2 y 0 1k\n.else\nR3 y 0 2k\n.endif\n.op";
    rejected(conditional, 4, &[".if"]);
}

#[test]
fn breakdown_parameters_and_malformed_models_have_source_locations() {
    let bias = "* Breakdown\nV1 x 0 10\nR1 x y 1k\nD1 0 y Z\n";
    rejected(
        &format!("{bias}.model Z D(IS=1e-14 BV=5.1 IBV=1m TCV=1m)\n.op"),
        5,
        &["Z", "TCV", "unsupported"],
    );
    rejected(
        &format!("{bias}.model Z D(IS=1e-14 ; BV=ignored\r\n* comment\r\n\r\n + ibv=1m)\n.op"),
        8,
        &["Z", "IBV", "requires BV"],
    );
    rejected(
        ".model Orphan DIODE(nbv=1.2)",
        1,
        &["Orphan", "NBV", "requires BV"],
    );
    for (field, prefix) in [("BV", "IS=1p"), ("IBV", "BV=5"), ("NBV", "BV=5")] {
        for value in ["0", "-1", "{1 / 0}", "1e999"] {
            // Even an unused model must identify the actual continuation.
            rejected(
                &format!("* model\n.model Bad D({prefix}\n+ {field}={value})"),
                3,
                &["Bad", field],
            );
        }
    }
    rejected(
        ".model Z D(BV=5 NBV=2\n+ NBV=0)\n",
        2,
        &["Z", "NBV", "positive"],
    );
    rejected(&format!("{bias}.model Z D(IS=BAD)"), 5, &["Z", "IS"]);
    rejected(
        &format!("{bias}.model Z D(IS=1p"),
        5,
        &["Z", "unterminated"],
    );
    rejected(".param A=1\n.model\n.op", 2, &[".MODEL"]);
    rejected(".model m NMOS(level=3)", 1, &["m", "LEVEL"]);
    rejected(".model M Unknown", 1, &["M", "Unknown"]);
    rejected(".model A D\n.MODEL a D", 2, &["duplicate", "a"]);
}

#[test]
fn end_bounds_both_compilation_and_replay_while_legacy_still_reads_trailing_cards() {
    let divider = "* .end\r\nV1 x 0 1\nR1 x y 1k ; .end\nR2 y 0 1k\n.op\n  .EnD; stop\nR3 y 0 1k\n";
    let legacy = parse_prepared_netlist(divider)
        .unwrap()
        .without_source_text();
    let value = voltage(SimulationSession::from_prepared(legacy).unwrap(), "y");
    assert!((value - 1. / 3.).abs() < 1e-8, "{value}");
    let deck = format!("{divider}.model Broken\n.include bad\n.end\n+ orphan\n");
    let strict = parse_prepared_netlist_strict(&deck, FILE).unwrap();
    assert!(strict.document().source_text.ends_with(".EnD; stop"));
    assert_eq!(strict.document().components.len(), 3);
    for session in [
        SimulationSession::from_netlist_strict(&deck, FILE).unwrap(),
        SimulationSession::from_prepared(strict.without_source_text()).unwrap(),
    ] {
        let value = voltage(session, "y");
        assert!((value - 0.5).abs() < 1e-8, "{value}");
    }
}

#[test]
fn model_references_follow_device_syntax_and_preserve_definition_scope() {
    for device in [
        "D1 x 0 absent",
        "M1 d g s b absent W=5u",
        "Q1 c b e absent",
        "Q2 c b e sub absent",
        "J1 d g s absent",
        "J2 d g s 0 absent AREA=2",
        "S1 x y c 0 absent",
        "W1 x y Vctrl absent",
    ] {
        let deck = format!("* One cell\n.subckt Cell x y\n{device}\n.ends Cell\nX1 in 0 Cell\n.op");
        rejected(
            &deck,
            3,
            &[
                ".SUBCKT Cell",
                device.split_whitespace().next().unwrap(),
                "absent",
            ],
        );
    }
    rejected("D1 d 0\n+ missing\n.end", 2, &["D1", "missing"]);
    rejected("D1 x 0 M\n.model M NMOS", 1, &["D1", "M", "NMOS"]);
    rejected(".subckt Unit in\n.ends other", 2, &["Unit", "other"]);
    rejected("X1 x 0 absent", 1, &["X1", "absent"]);
    rejected("V1 x 0 1\nY1 x 0 unsupported", 2, &["Y1"]);
    rejected("D1 x 0", 1, &["D1"]);
    rejected("* x\n+ orphan", 2, &["+"]);
}

#[test]
fn model_lookup_follows_the_definition_and_allows_forward_references() {
    // The child sees the global diode even when called by a parent whose
    // local model with the same name is a resistor. The sibling uses a BJT.
    let deck = "X1 a Parent\nX2 b Other\nDtop c 0 DX\n\
                .subckt Child p\nD1 p 0 dx\n.ends\n\
                .subckt Parent p\nXchild p Child\nR1 p 0 1k Dx,TC1=0\n\
                R2 p 0 dx {base * 2}\n.model dx R(TC1={alpha})\n.ends\n\
                .subckt Other p\nQ1 p p 0 dX\n.model Dx npn\n.ends\n\
                .model DX D(IS=1p)\n.param alpha=.01 base=1k\n.end";
    parse_prepared_netlist_strict(deck, FILE).unwrap();
    // A parameter can share a model's spelling in a spaced expression.
    parse_prepared_netlist_strict(".param m=2\n.model m D\nR1 a 0 m * 1k", FILE).unwrap();
}

#[test]
fn a_wrong_kind_local_model_hides_the_global_one() {
    for (global, device) in [
        ("D", "D1 p 0"),
        ("NPN", "Q1 p p 0"),
        ("NMOS", "M1 p p 0 0"),
        ("NJF", "J1 p 0 0"),
        ("RES", "R1 p 0 1k"),
    ] {
        let deck = format!(
            ".model m {global}\nX1 x Cell\n.subckt Cell p\n{device}\n+ m\n.model M SW\n.ends"
        );
        rejected(&deck, 5, &[".SUBCKT Cell", "X1.", "model 'm'", "SW"]);
    }
}

#[test]
fn local_models_do_not_leak_to_top_level_siblings_or_called_definitions() {
    let parent = ".subckt Parent p\n.model Secret D\nXchild p Child\n.ends\n";
    rejected(
        &format!("{parent}Dtop p 0 Secret\n.subckt Child p\n.ends"),
        5,
        &["Dtop", "undefined", "Secret"],
    );
    let child = ".subckt Child p\nD1 p 0 Secret\n.ends";
    rejected(
        &format!("{parent}Xroot x Parent\n{child}"),
        7,
        &[".SUBCKT Child", "Xroot.Xchild.D1", "undefined", "Secret"],
    );
    let sibling = ".subckt A p\n.model RT R\n.ends\n.subckt B p\nR1 p 0 1k\n+ RT\n.ends";
    rejected(sibling, 6, &[".SUBCKT B", "R1", "undefined", "RT"]);
}

#[test]
fn local_model_diagnostics_preserve_scope_and_physical_line() {
    let prefix = ".model dx D\n.subckt A p\n.model dx D\n.ends\n.subckt B p\n";
    for (model, tokens) in [
        (".model M D\n.model m D", ["duplicate", "m"]),
        (".model dx D(IS=1p\n+ TCV=1m)", ["dx", "TCV"]),
        (".model M D(\n+ IS={missing})", ["IS", "missing"]),
    ] {
        rejected(
            &format!("{prefix}{model}\n.ends"),
            7,
            &[".SUBCKT B", tokens[0], tokens[1]],
        );
    }
    rejected(
        ".subckt A p\n.model\n.ends\n.param k=2",
        2,
        &[".SUBCKT A", ".MODEL"],
    );
}

#[test]
fn local_model_support_does_not_enable_parameterized_or_nested_definitions() {
    for directive in [".param k=1", ".subckt Child p"] {
        rejected(
            &format!(".subckt A p\n{directive}\n.ends"),
            2,
            &[".SUBCKT A", "unsupported"],
        );
    }
    for field in ["PaRaMs:", "k=1", "params:k=1"] {
        rejected(
            &format!(".subckt A p\n+ {field}\n.ends"),
            2,
            &[".SUBCKT A", field],
        );
        rejected(
            &format!("X1 x A\n+ {field}\n.subckt A p\n.ends"),
            2,
            &["X1", "override", field],
        );
    }
}

#[test]
fn ends_does_not_terminate_the_deck_and_models_may_be_defined_later() {
    let deck = ".TITLE test\n.SUBCKT Clamp x\nD1 x 0 dM\n.ends Clamp\nI1 0 x 1m\nX1 x Clamp\n.model DM D(IS={leak})\n.param leak=1e-14\n.op\n.end";
    let prepared = parse_prepared_netlist_strict(deck, FILE)
        .unwrap()
        .without_source_text();
    let value = voltage(SimulationSession::from_prepared(prepared).unwrap(), "x");
    assert!((0.6..0.7).contains(&value), "{value}");
}

#[test]
fn nested_model_errors_name_a_reachable_instance_even_if_the_definition_is_shared() {
    let deck = ".subckt Unit i\nD1 i 0 absent\n.ends\n.subckt Filter i\nXclamp i Unit\n.ends\nXleft a Filter\nXright b Filter";
    rejected(deck, 2, &[".SUBCKT Unit", "Xleft.Xclamp.D1", "absent"]);
    let cycle = ".subckt Unit i\nXloop i Unit\nD1 i 0 absent\n.ends";
    rejected(cycle, 3, &[".SUBCKT Unit", "D1", "absent"]);
}

#[test]
fn device_names_are_unique_ignoring_case_within_each_scope() {
    let duplicate = "V1 in 0 1\nRload out 0 1k\nR1 in out 1k\nr1 in out 1k";
    rejected(duplicate, 4, &["duplicate", "r1"]);
    assert!(parse_prepared_netlist(duplicate).is_ok());
    rejected(
        ".subckt Cell p\nR1 p 0 1k\nR1 p 0 2k\n.ends",
        3,
        &[".SUBCKT Cell", "duplicate", "R1"],
    );
    rejected(
        "X1 a Cell\nx1 b Cell\n.subckt Cell p\nR1 p 0 1k\n.ends",
        2,
        &["duplicate", "x1"],
    );

    let deck = "V1 in 0 1\nR1 in x 1k\nX1 x Cell\nX2 x Cell\nX3 x Load\n\
                .subckt Cell p\nr1 p 0 1k\n.ends\n.subckt Load p\nR1 p 0 1k\n.ends";
    let session = SimulationSession::from_netlist_strict(deck, FILE).unwrap();
    assert!((voltage(session, "x") - 0.25).abs() < 1e-8);
}

#[test]
fn lossy_lines_require_recognized_inline_assignments() {
    let line = "O1 in 0 out 0";
    rejected(line, 1, &["O1", "inline"]);
    for operand in ["missing", "Z0=50", "R=", "L={unknown}", "C=1p*2"] {
        rejected(&format!("{line} R=10\n+ {operand}"), 2, &["O1", operand]);
    }
    assert!(parse_prepared_netlist(&format!("{line} missing")).is_ok());
    for length in ["LEN=2", "td=2n"] {
        let deck = format!(".param rl=10\n{line} r={{rl}} L=1u g=1n C=1p {length}");
        SimulationSession::from_netlist_strict(&deck, FILE).unwrap();
    }
}

#[test]
fn failed_model_expressions_point_to_the_authored_assignment() {
    rejected(
        " .model DM D(IS=1p ; TT irrelevant\n* note\n+ TT={missing})\nI1 0 x 1m\nD1 x 0 DM",
        3,
        &["DM", "TT", "missing"],
    );
    rejected(
        ".model Z D(\n + IS=1p\n + IS={missing}\n + IS=1n)",
        3,
        &["Z", "IS", "missing"],
    );
}
