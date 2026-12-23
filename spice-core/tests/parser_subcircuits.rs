use spice_core::{
    analysis::DCAnalysis,
    circuit::{
        elements::{BehavioralCurrentSource, BehavioralVoltageSource, Resistor},
        Circuit, Element,
    },
    expression::{EvalContext, Expr},
    netlist::{
        assemble_document, AssemblyResult, NetlistDocument, SubcircuitBodyKind, SubcircuitBodySpec,
        SubcircuitPassiveKind,
    },
    parser::{parse_netlist, parse_netlist_document},
    Result,
};

fn document_without_source_text(source: &str) -> NetlistDocument {
    let mut document = parse_netlist_document(source).expect("netlist should parse");
    document.source_text.clear();
    for component in &mut document.components {
        component.source_line.clear();
    }
    for definition in &mut document.subcircuits {
        for element in &mut definition.body {
            element.source_line.clear();
        }
    }
    document
}

fn assemble_without_source_text(source: &str) -> Result<AssemblyResult> {
    assemble_document(&document_without_source_text(source))
}

fn circuit_node(circuit: &Circuit, name: &str) -> usize {
    circuit
        .get_node_index(name)
        .unwrap_or_else(|| panic!("expected node '{name}'"))
}

fn circuit_element<'a>(circuit: &'a Circuit, name: &str) -> &'a dyn Element {
    circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap_or_else(|| panic!("expected element '{name}'"))
        .as_ref()
}

fn assert_assembly_error(result: Result<AssemblyResult>, expected: &[&str]) {
    let Err(error) = result else {
        panic!("assembly unexpectedly succeeded");
    };
    let message = error.to_string().to_ascii_lowercase();
    for fragment in expected {
        assert!(
            message.contains(&fragment.to_ascii_lowercase()),
            "expected {fragment:?} in {error}"
        );
    }
}

#[test]
fn parser_flattens_basic_subcircuit_instance() {
    let circuit = parse_netlist(
        r#"
.SUBCKT DIVIDER in out
R1 in out 1k
R2 out 0 1k
.ENDS DIVIDER
V1 vin 0 DC 1
X1 DIVIDER vin vout
"#,
    )
    .unwrap();

    let resistors = circuit
        .elements()
        .iter()
        .filter(|e| e.as_any().is::<Resistor>())
        .count();
    assert_eq!(resistors, 2);
    assert!(circuit.get_node_index("X1.in").is_some());
    assert!(circuit.get_node_index("X1.out").is_some());
    assert!(circuit.get_node_index("vout").is_none());
}

#[test]
fn parser_document_keeps_subcircuit_body_out_of_top_level_components() {
    let document = parse_netlist_document(
        r#"
.SUBCKT INV a y vdd
M1 y a 0 0 CMOSN W=5u L=1u
M2 y a vdd vdd CMOSP W=10u L=1u
.ENDS
VDD vdd 0 DC 5
X1 in out vdd INV
"#,
    )
    .unwrap();

    assert_eq!(document.subcircuits.len(), 1);
    assert_eq!(document.subcircuits[0].body.len(), 2);
    assert!(matches!(
        document.subcircuits[0].body[0].kind,
        SubcircuitBodyKind::Mosfet
    ));
    assert_eq!(document.subcircuits[0].body[0].name, "M1");
    assert_eq!(
        document
            .components
            .iter()
            .map(|component| component.name.as_str())
            .collect::<Vec<_>>(),
        vec!["VDD", "X1"]
    );
}

#[test]
fn native_assembly_binds_nested_forward_calls_and_isolates_repeated_instances() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Nested divider
VMAIN main 0 DC 10
VAUX aux 0 DC 4
X1 main out1 0 Wrapper
X2 aux out2 0 WRAPPER
.SUBCKT Wrapper supply output reference
Xleaf supply tap reference divider
Rout tap output 10
.ENDS
.SUBCKT Divider in out return
Rupper in mid 1k
Rlower mid RETURN 1k
Rtap MID out 10
.ENDS
"#,
    )
    .expect("forward child calls should assemble");
    let circuit = &assembly.circuit;
    let first_midpoint = circuit_node(circuit, "X1.Xleaf.mid");
    let second_midpoint = circuit_node(circuit, "X2.Xleaf.mid");

    assert_ne!(first_midpoint, second_midpoint);
    assert_eq!(
        circuit_element(circuit, "X1.Xleaf.Rupper").get_nodes(),
        vec![circuit_node(circuit, "main"), first_midpoint]
    );
    assert_eq!(
        circuit_element(circuit, "X2.Xleaf.Rupper").get_nodes(),
        vec![circuit_node(circuit, "aux"), second_midpoint]
    );
    assert_eq!(
        circuit_element(circuit, "X1.Xleaf.Rlower").get_nodes(),
        vec![first_midpoint, circuit.ground_node()]
    );
    assert_eq!(
        circuit_element(circuit, "X1.Xleaf.Rtap").get_nodes(),
        vec![first_midpoint, circuit_node(circuit, "X1.tap")]
    );
    assert!(circuit.get_node_index("X1.Xleaf.return").is_none());

    let voltages = DCAnalysis::new().run(circuit).expect("DC solution");
    for (name, expected) in [("out1", 5.0), ("out2", 2.0)] {
        let actual = voltages[circuit_node(circuit, name) - 1];
        assert!((actual - expected).abs() < 1e-6, "{name} was {actual} V");
    }
}

#[test]
fn native_assembly_prefers_a_trailing_definition_over_a_matching_first_node() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Definition name used as a node
V1 Legacy 0 DC 8
X1 Legacy out divider
.SUBCKT Legacy a b
Rlegacy a b 1k
.ENDS
.SUBCKT DIVIDER in out
Rupper in out 1k
Rlower out 0 1k
.ENDS
"#,
    )
    .expect("standard pin-first call should assemble");
    let circuit = &assembly.circuit;
    let voltages = DCAnalysis::new().run(circuit).expect("DC solution");
    let actual = voltages[circuit_node(circuit, "out") - 1];

    assert!((actual - 4.0).abs() < 1e-6, "out was {actual} V");
    assert!(circuit.get_node_index("X1.a").is_none());
}

#[test]
fn native_assembly_accepts_a_zero_pin_subcircuit() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Local bias
X1 local
.SUBCKT LOCAL
Vbias rail 0 DC 2
Rbias rail 0 1k
.ENDS
"#,
    )
    .expect("zero-pin definition should assemble");
    let circuit = &assembly.circuit;
    let voltages = DCAnalysis::new().run(circuit).expect("DC solution");
    let rail = voltages[circuit_node(circuit, "X1.rail") - 1];

    assert!((rail - 2.0).abs() < 1e-6, "rail was {rail} V");
}

#[test]
fn native_assembly_stamps_nested_behavioral_sources_on_bound_ports() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Nested behavioral sources
.PARAM LEVEL=6
R1 vout 0 1k
R2 iout 0 2k
X1 vout iout 0 Driver
.SUBCKT Driver voltage current reference
Xdrive voltage current reference Output
.ENDS
.SUBCKT Output v i return
Bdrive v return V={LEVEL}
Binject return i I={2m}
.ENDS
"#,
    )
    .expect("nested behavioral sources should assemble");
    let circuit = &assembly.circuit;
    let vout = circuit_node(circuit, "vout");
    let iout = circuit_node(circuit, "iout");

    assert_eq!(
        circuit_element(circuit, "X1.Xdrive.Bdrive").get_nodes(),
        vec![vout, circuit.ground_node()]
    );
    assert_eq!(
        circuit_element(circuit, "X1.Xdrive.Binject").get_nodes(),
        vec![circuit.ground_node(), iout]
    );
    assert!(circuit.get_node_index("v").is_none());
    assert!(circuit.get_node_index("i").is_none());
    assert!(circuit.get_node_index("return").is_none());

    let voltages = DCAnalysis::new().run(circuit).expect("DC solution");
    assert!((voltages[vout - 1] - 6.0).abs() < 1e-6);
    assert!((voltages[iout - 1] - 4.0).abs() < 1e-6);
}

#[test]
fn native_assembly_scopes_behavioral_voltage_and_branch_references() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Nested behavioral references
.PARAM GAIN=2
V1 input 0 DC 4
Xroot input observed measured 0 Instrument
.SUBCKT Instrument supply sense current reference
Xinner supply sense current reference Probe
.ENDS
.SUBCKT Probe in out current return
Vsense in private DC 1
R1 private return 1k
Bvolts out return V={V(in) + V(private)}
Bbranch return current I={I(Vsense) * GAIN}
.ENDS
"#,
    )
    .expect("nested references should assemble");
    let circuit = &assembly.circuit;
    let voltage = circuit_element(circuit, "Xroot.Xinner.Bvolts")
        .as_any()
        .downcast_ref::<BehavioralVoltageSource>()
        .expect("behavioral voltage source");
    let current = circuit_element(circuit, "Xroot.Xinner.Bbranch")
        .as_any()
        .downcast_ref::<BehavioralCurrentSource>()
        .expect("behavioral current source");

    let Expr::Add(input, private) = &voltage.expression else {
        panic!("expected two voltage references: {:?}", voltage.expression);
    };
    assert!(matches!(
        input.as_ref(),
        Expr::VoltageAt(name) if name.eq_ignore_ascii_case("input")
    ));
    assert!(matches!(
        private.as_ref(),
        Expr::VoltageAt(name) if name.eq_ignore_ascii_case("Xroot.Xinner.private")
    ));
    let Expr::Mul(branch, gain) = &current.expression else {
        panic!("expected branch-scaled current: {:?}", current.expression);
    };
    assert!(matches!(
        branch.as_ref(),
        Expr::CurrentAt(name) if name.eq_ignore_ascii_case("Xroot.Xinner.Vsense")
    ));
    assert!(matches!(
        gain.as_ref(),
        Expr::Parameter(name) if name.eq_ignore_ascii_case("GAIN")
    ));

    let context = EvalContext::new()
        .with_node_voltage("input", 4.0)
        .with_node_voltage("Xroot.Xinner.private", 3.0)
        .with_branch_current("Xroot.Xinner.Vsense", 0.25)
        .with_param("GAIN", 2.0);
    assert_eq!(voltage.expression.evaluate(&context), Some(7.0));
    assert_eq!(current.expression.evaluate(&context), Some(0.5));
}

#[test]
fn native_assembly_reports_the_scoped_owner_of_a_malformed_behavioral_source() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Invalid nested behavioral source
X1 out Wrapper
.SUBCKT Wrapper out
Xchild out Driver
.ENDS
.SUBCKT Driver out
Bbad out 0 V={@}
.ENDS
"#,
        ),
        &["X1.Xchild.Bbad", "behavioral", "expression"],
    );
}

#[test]
fn native_assembly_reports_an_unknown_parameter_with_its_instance_path() {
    assert_assembly_error(
        assemble_without_source_text(
            ".TITLE Unknown global parameter\nX1 out Driver\n.SUBCKT Driver out\n\
             Bbad out 0 V={MISSING + 1}\n.ENDS\n",
        ),
        &["X1.Bbad", "unknown global parameter 'MISSING'"],
    );
}

#[test]
fn local_parameters_do_not_overwrite_globals() {
    let source = ".TITLE Local parameters\n.PARAM LEVEL=2\nX1 out Driver\n\
                  .SUBCKT Driver out\n.param LEVEL=7\nB1 out 0 V={LEVEL}\n.ENDS\n\
                  B2 top 0 V={LEVEL}\n";
    let document = parse_netlist_document(source).unwrap();
    assert_eq!(document.parameters.scalars["LEVEL"], 2.);
    let circuit = assemble_document(&document).unwrap().circuit;
    let voltages = DCAnalysis::new().run(&circuit).unwrap();
    for (node, expected) in [("out", 7.), ("top", 2.)] {
        let actual = voltages[circuit.get_node_index(node).unwrap() - 1];
        assert!((actual - expected).abs() < 1e-9, "{node}: {actual}");
    }
}

#[test]
fn native_assembly_reports_undefined_child_definitions() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Missing child
X1 in Wrapper
.SUBCKT Wrapper in
Xmissing in Missing
.ENDS
"#,
        ),
        &["X1.Xmissing", "'Missing'", "not defined"],
    );
}

#[test]
fn native_assembly_reports_duplicate_definitions_in_source_order() {
    for duplicate in ["Shared", "sHARED"] {
        let source = format!(
            r#"
.TITLE Duplicate definitions
X1 in Shared
.SUBCKT Shared pin
R1 pin 0 1k
.ENDS
.SUBCKT {duplicate} pin
R2 pin 0 2k
.ENDS
"#,
        );
        let Err(error) = assemble_without_source_text(&source) else {
            panic!("duplicate subcircuit definition should fail");
        };
        assert!(
            error.to_string().contains(&format!(
                "subcircuit '{duplicate}' is defined more than once"
            )),
            "expected the duplicate definition's spelling in {error}"
        );
    }
}

#[test]
fn native_assembly_rejects_duplicate_formal_pins() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Duplicate formal pins
X1 in out Pair
.SUBCKT Pair pin PIN
R1 pin 0 1k
.ENDS
"#,
        ),
        &["'Pair'", "'X1'", "repeats formal pin 'PIN'"],
    );
}

#[test]
fn native_assembly_enforces_standard_pin_counts_at_every_level() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Too many top-level pins
X1 in out extra Divider
.SUBCKT Divider in out
R1 in out 1k
.ENDS
"#,
        ),
        &["'X1'", "'Divider'", "2 pins", "got 3"],
    );
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Too few child pins
X1 in Wrapper
.SUBCKT Wrapper in
Xleaf in Divider
.ENDS
.SUBCKT Divider in out
R1 in out 1k
.ENDS
"#,
        ),
        &["X1.Xleaf", "'Divider'", "2 pins", "got 1"],
    );
}

#[test]
fn native_assembly_reports_direct_and_indirect_recursion() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Direct recursion
X1 in A
.SUBCKT A in
Xself in a
.ENDS
"#,
        ),
        &["recurs", "X1.Xself", "A -> A"],
    );
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Indirect recursion
X1 in A
.SUBCKT A in
Xnext in B
.ENDS
.SUBCKT B in
Xcycle in a
.ENDS
"#,
        ),
        &["recurs", "X1.Xnext.Xcycle", "A -> B -> A"],
    );
}

#[test]
fn native_assembly_refuses_a_dotted_parent_node_aliasing_a_child_node() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Colliding parent and child internal nodes
Xroot in out Wrapper
.SUBCKT Wrapper a b
Rparent a Xleaf.mid 1k
Xleaf b Leaf
.ENDS
.SUBCKT Leaf a
Rchild a mid 2k
.ENDS
"#,
        ),
        &["Xroot.Xleaf.mid", "colli"],
    );
}

#[test]
fn native_assembly_refuses_case_insensitive_duplicate_instance_labels() {
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Duplicate top-level instance labels
Xsame Leaf
xSAME Leaf
.SUBCKT Leaf
.ENDS
"#,
        ),
        &["Xsame", "duplicate"],
    );
    assert_assembly_error(
        assemble_without_source_text(
            r#"
.TITLE Duplicate sibling instance labels
Xroot Wrapper
.SUBCKT Wrapper
Xchild Leaf
xCHILD Leaf
.ENDS
.SUBCKT Leaf
.ENDS
"#,
        ),
        &["Xroot.Xchild", "duplicate"],
    );
}

#[test]
fn native_assembly_refuses_a_scoped_node_aliasing_a_dotted_root_node_in_either_order() {
    for components in [
        "Rprobe Xroot.private 0 1k\nXroot in Wrapper",
        "Xroot in Wrapper\nRprobe Xroot.private 0 1k",
        "Xroot in Wrapper\nSprobe out 0 Xroot.private 0 SWMOD",
        "Xroot in Wrapper\nXprobe Xroot.private Wrapper",
    ] {
        let source = format!(
            r#"
.TITLE Colliding root and scoped nodes
{components}
.MODEL SWMOD SW Ron=10 Roff=1Meg Vt=2.5
.SUBCKT Wrapper a
Rload a private 1k
.ENDS
"#,
        );
        assert_assembly_error(
            assemble_without_source_text(&source),
            &["Xroot.private", "colli"],
        );
    }
}

#[test]
fn native_assembly_refuses_a_scoped_device_aliasing_a_root_device() {
    let mut document = document_without_source_text(
        r#"
.TITLE Colliding root and scoped devices
Xroot in Wrapper
Rprobe out 0 1k
.SUBCKT Wrapper a
Rload a 0 2k
.ENDS
"#,
    );
    let root_device = &mut document.components[1];
    root_device.name = "Xroot.Rload".into();
    root_device.raw_fields[0] = root_device.name.clone();

    assert_assembly_error(assemble_document(&document), &["Xroot.Rload", "colli"]);
}

#[test]
fn native_assembly_preserves_dotted_names_without_collisions() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Independent dotted names
V.supply feed.in 0 DC 8
R.probe Xroot.Xleaf.Rupper 0 1k
R.unused Xlegacy.unused 0 1k
Xlegacy Legacy no_connection
Xroot feed.in out.node Wrapper
.SUBCKT Legacy unused
.ENDS
.SUBCKT Wrapper in out
Xleaf in out Divider
.ENDS
.SUBCKT Divider a b
Rupper a mid 1k
Rlower mid 0 1k
Rtap mid b 10
.ENDS
"#,
    )
    .expect("distinct dotted names should assemble");
    let circuit = &assembly.circuit;
    let independent = circuit_node(circuit, "Xroot.Xleaf.Rupper");
    let midpoint = circuit_node(circuit, "Xroot.Xleaf.mid");
    assert_ne!(independent, midpoint);
    assert_eq!(
        circuit_element(circuit, "R.probe").get_nodes(),
        vec![independent, circuit.ground_node()]
    );
    assert_eq!(
        circuit_element(circuit, "Xroot.Xleaf.Rupper").get_nodes(),
        vec![circuit_node(circuit, "feed.in"), midpoint]
    );
    let voltages = DCAnalysis::new().run(circuit).expect("DC solution");
    assert!((voltages[circuit_node(circuit, "out.node") - 1] - 4.0).abs() < 1e-6);
}

#[test]
fn native_assembly_accepts_semicolon_comments_after_instance_calls() {
    let assembly = assemble_without_source_text(
        r#"
.TITLE Inline instance comments
Xroot in Wrapper; root comment
.SUBCKT Wrapper a; definition comment
Xleaf a Leaf ; child comment
.ENDS
.SUBCKT Leaf a
Rload a 0 1k
.ENDS
"#,
    )
    .expect("inline comments should not change the instance definition name");
    let circuit = &assembly.circuit;
    assert_eq!(
        circuit_element(circuit, "Xroot.Xleaf.Rload").get_nodes(),
        vec![circuit_node(circuit, "in"), circuit.ground_node()]
    );
}

#[test]
fn native_assembly_rejects_incomplete_typed_body_fields() {
    let mut document = document_without_source_text(
        r#"
.TITLE Malformed typed body
X1 in Load
.SUBCKT Load p
R1 p 0 1k
.ENDS
"#,
    );
    document.subcircuits[0].body[0] = SubcircuitBodySpec {
        name: "Rbad".to_string(),
        kind: SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Resistor),
        fields: vec!["Rbad".to_string(), "p".to_string()],
        source_line: String::new(),
    };

    assert_assembly_error(
        assemble_document(&document),
        &["X1.Rbad", "4 fields", "got 2"],
    );
}
