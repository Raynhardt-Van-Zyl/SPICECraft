use spice_core::{
    analysis::dc::voltage_source_loop,
    circuit::{elements::VoltageSource, Circuit, Element, ElementState, ElementType},
    engine::{error_category, AnalysisRequest, RunErrorCategory, SimulationSession},
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{
    any::Any,
    io::Write,
    process::{Command, Output, Stdio},
};

fn cli(deck: &str, strict: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_spicecraft"));
    if strict {
        command.arg("--strict");
    }
    let mut child = command
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn diagnostic(deck: &str, strict: bool) -> String {
    let output = cli(deck, strict);
    assert_eq!(output.status.code(), Some(1), "{deck}");
    assert!(output.stdout.is_empty(), "{deck}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn equal_and_conflicting_parallel_sources_keep_the_same_solver_error() {
    for (second, sign) in [("OUT 0 5", '+'), ("Out 0 3", '+'), ("0 out -5", '-')] {
        let deck = format!("Vdrive Out 0 5\nVtest {second}\n.op\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err();
        assert!(matches!(error, SpicError::SingularMatrix));
        assert_eq!(error_category(&error), RunErrorCategory::Analysis);
        let expected = format!("0 --[-Vdrive]--> Out --[{sign}Vtest]--> 0");
        assert_eq!(voltage_source_loop(session.circuit()).unwrap(), expected);
        let message = diagnostic(&deck, false);
        assert!(
            message.starts_with("spicecraft: Singular matrix. Ideal voltage-source loop "),
            "{message}"
        );
        assert!(message.contains(&expected), "{message}");
        assert!(message.contains("series impedance"), "{message}");
    }
}

#[test]
fn cycle_excludes_leads_and_marks_each_traversed_polarity_in_a_sweep() {
    let deck = "Vlead Rail 0 1\nVdead Rail open 2\nVa Rail mid 1\nVb top mid 2\nVc top Rail 1\n.DC Vc 0 3 1\n";
    let message = diagnostic(deck, true);
    assert!(
        message.contains("Rail --[+Va]--> mid --[-Vb]--> top --[+Vc]--> Rail"),
        "{message}"
    );
    assert!(
        !message.contains("Vlead") && !message.contains("Vdead"),
        "{message}"
    );
}

#[test]
fn finds_a_closed_path_in_a_separate_source_component() {
    let deck = "Vmain rail 0 1\nR1 rail a 1k\nVx a b 2\nVy b c 3\nVz a c 5\n";
    let circuit = parse_netlist(deck).unwrap();
    assert_eq!(
        voltage_source_loop(&circuit).as_deref(),
        Some("a --[+Vx]--> b --[+Vy]--> c --[-Vz]--> a")
    );
}

#[test]
fn hierarchical_cycle_reports_assembled_instance_and_node_names() {
    let deck = ".subckt child p\nVleft p InSide 2\nVright inside p -2\n.ends\nXlow Feed child\nVrail Feed 0 2\n";
    let message = diagnostic(deck, false);
    assert!(
        message.contains("Feed --[+Xlow.Vleft]--> Xlow.InSide --[+Xlow.Vright]--> Feed"),
        "{message}"
    );
}

#[test]
fn self_loops_include_ground_only_sources_and_distinct_error_prefixes() {
    for (node, prefix) in [
        ("0", "netlist has no non-ground nodes"),
        ("out", "Singular matrix"),
    ] {
        for value in ["0", "3"] {
            let message = diagnostic(&format!("* t\nVself {node} {node} {value}\n"), true);
            assert!(
                message.starts_with(&format!("spicecraft: {prefix}.")),
                "{message}"
            );
            assert!(
                message.contains(&format!("{node} --[+Vself]--> {node}")),
                "{message}"
            );
        }
    }
    assert_eq!(
        diagnostic("R1 0 0 5\n", false),
        "spicecraft: netlist has no non-ground nodes\n"
    );
}

#[test]
fn unrelated_failures_and_resistive_paths_are_not_reported_as_source_loops() {
    for other in ["L1 a 0 10u", "E1 a 0 a 0 1"] {
        let deck = format!("V1 a 0 1\n{other}\n");
        assert_eq!(diagnostic(&deck, false), "spicecraft: Singular matrix\n");
    }
    let message = diagnostic("V1 a 0 1\nV2 a 0 2\n.DC Missing 0 1 1\n", false);
    assert!(
        message.contains("Missing") && !message.contains("loop"),
        "{message}"
    );
    let deck = "V1 a 0 1\nR1 a b 1\nV2 b 0 2\n";
    assert!(voltage_source_loop(&parse_netlist(deck).unwrap()).is_none());
    let output = cli(deck, false);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

// A custom stamp can expose a voltage source for inspection without
// imposing its voltage on the terminals.
struct Custom(VoltageSource);

impl Element for Custom {
    fn element_type(&self) -> ElementType {
        ElementType::VoltageSource
    }
    fn get_nodes(&self) -> Vec<usize> {
        self.0.get_nodes()
    }
    fn get_name(&self) -> &str {
        self.0.get_name()
    }
    fn stamp_dc(&self, _: &mut EquationSystem) {
        panic!("diagnostics must not replay stamps");
    }
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}
    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {}
    fn as_any(&self) -> &dyn Any {
        &self.0
    }
}

#[test]
fn uses_actual_builtin_sources_and_node_identity() {
    let mut circuit = Circuit::new("distinct programmatic nets");
    let a = circuit.get_or_create_node("out");
    let b = circuit.get_or_create_node("OUT");
    circuit.add_element(Box::new(VoltageSource::dc("Va", a, 0, 1.0)));
    circuit.add_element(Box::new(VoltageSource::dc("Vb", b, 0, 2.0)));
    circuit.add_element(Box::new(Custom(VoltageSource::dc("Vcustom", a, b, 1.0))));
    assert!(voltage_source_loop(&circuit).is_none());
    circuit.add_element(Box::new(VoltageSource::dc("Voutside", 0, usize::MAX, 0.)));
    assert!(voltage_source_loop(&circuit).is_none());
}
