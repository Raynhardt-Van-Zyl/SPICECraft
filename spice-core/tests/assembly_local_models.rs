use spice_core::{
    analysis::DCAnalysis,
    circuit::{
        elements::{BJTPolarity, Diode, JFETPolarity, Mosfet, MosfetPolarity, Resistor, BJT, JFET},
        Circuit,
    },
    engine::SimulationSession,
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn device<'a, T: 'static>(circuit: &'a Circuit, name: &str) -> &'a T {
    circuit
        .elements()
        .iter()
        .find(|e| e.get_name() == name)
        .and_then(|e| e.as_any().downcast_ref())
        .unwrap_or_else(|| panic!("missing device {name}"))
}

#[test]
fn nested_calls_resolve_only_their_own_models_and_globals() {
    let deck = "V1 supply 0 12
Xparent supply p c s Wrapper
Xother supply repeat sibling
Rglobal supply g 1k Route
Rg g 0 1k
.SUBCKT Wrapper in a b c
Xchild in b LEAF
Xsib in c Sibling
Rtop in a route 1k
Rlow a 0 1k
.MODEL ROUTE R(TC1=.1)
.ENDS
.SUBCKT Leaf in out
.MODEL other R(TC1=.7)
Rtop in out 1k roUte
Rlow out 0 1k
.ENDS
.SUBCKT sibling in out
Rtop in out 1k rOuTe
Rlow out 0 1k
.MODEL Route R(TC1={coefficient})
.ENDS
.MODEL route R(TC1=0)
.PARAM coefficient=.2
.TEMP 37
.OP";
    let check = |circuit: &Circuit, sibling: f64| {
        let solution = DCAnalysis::new().run(circuit).unwrap();
        // Delta T = 10 C. The top resistors are respectively 1k,
        // 2k, 1k (child falls back to global), and 3k before editing.
        for (node, expected) in [
            ("g", 6.),
            ("p", 4.),
            ("c", 6.),
            ("s", sibling),
            ("repeat", sibling),
        ] {
            let actual = solution[circuit.get_node_index(node).unwrap() - 1];
            assert!(
                (actual - expected).abs() < 1e-8,
                "{node}: {actual} vs {expected}"
            );
        }
    };
    check(&parse_netlist(deck).unwrap(), 3.);
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    check(session.circuit(), 3.);

    let mut document = parse_netlist_document(deck).unwrap();
    document.source_text.clear();
    for definition in &mut document.subcircuits {
        for item in &mut definition.body {
            item.source_line.clear();
        }
    }
    // Only instances of the edited definition should change.
    document.subcircuits[2].models[0]
        .parameters
        .insert("TC1".to_owned(), 0.3);
    check(&assemble_document(&document).unwrap().circuit, 2.4);
}

#[test]
fn sibling_semiconductors_do_not_share_or_merge_model_parameters() {
    let deck = "X1 c b local
X2 c b defaults
.SUBCKT Local c b
D1 c 0 dz
Q1 c b 0 0 qx
J1 c b 0 NJF AREA=2 M=3
M1 c b 0 0 mx W=8u
.model Dz D(IS=4p BV=5)
.model Qx PNP(BF=81)
.model njf PJF(BETA=2m)
.model mX PMOS(VTO=-1.2)
.ENDS
.SUBCKT defaults c b
D1 c 0 DZ
Q1 c b 0 QX
J1 c b 0 njf
M1 c b 0 0 MX
.ENDS
.model dz D(IS=2p RS=123)
.model qx NPN(BF=35)
.model njf NJF(BETA=4m)
.model mx NMOS(VTO=.6)";
    let session = SimulationSession::from_prepared(
        parse_prepared_netlist(deck).unwrap().without_source_text(),
    )
    .unwrap();
    let circuit = session.circuit();
    let local = device::<Diode>(circuit, "X1.D1");
    let global = device::<Diode>(circuit, "X2.D1");
    assert_eq!((local.is, local.rs, local.bv), (4e-12, 0., Some(5.)));
    assert_eq!((global.is, global.rs, global.bv), (2e-12, 123., None));
    let local = &device::<BJT>(circuit, "X1.Q1").model;
    let global = &device::<BJT>(circuit, "X2.Q1").model;
    assert_eq!((local.polarity, local.bf), (BJTPolarity::Pnp, 81.));
    assert_eq!((global.polarity, global.bf), (BJTPolarity::Npn, 35.));
    let local = &device::<JFET>(circuit, "X1.J1").model;
    let global = &device::<JFET>(circuit, "X2.J1").model;
    assert_eq!(
        (local.polarity, local.beta),
        (JFETPolarity::PChannel, 12e-3)
    );
    assert_eq!(
        (global.polarity, global.beta),
        (JFETPolarity::NChannel, 4e-3)
    );
    let local = &device::<Mosfet>(circuit, "X1.M1").model;
    let global = &device::<Mosfet>(circuit, "X2.M1").model;
    assert_eq!(
        (local.polarity, local.vt0, local.width),
        (MosfetPolarity::Pmos, -1.2, 8e-6)
    );
    assert_eq!((global.polarity, global.vt0), (MosfetPolarity::Nmos, 0.6));
}

#[test]
fn an_undeclared_diode_in_a_different_scope_keeps_the_generic_model() {
    let circuit = parse_netlist(
        "X1 a parent\nDtop a 0 private\n\
         .SUBCKT parent x\n.model PRIVATE D(IS=5p RS=9)\nD1 x 0 private\nX2 x child\n.ENDS\n\
         .SUBCKT child y\nD2 y 0 Private\n.ENDS",
    )
    .unwrap();
    assert_eq!(device::<Diode>(&circuit, "X1.D1").rs, 9.);
    for name in ["X1.X2.D2", "Dtop"] {
        let diode = device::<Diode>(&circuit, name);
        assert_eq!((diode.is, diode.rs), (1e-14, 0.));
    }
}

#[test]
fn declared_locals_shadow_before_device_kind_and_parameter_validation() {
    for (element, global, invalid_local) in [
        ("R1 x 0 1k same", "R(TC1=0)", "D"),
        ("D1 x 0 same", "D", "NPN"),
        ("D1 x 0 (same)", "D", "R"),
        ("Q1 x 0 0 same", "NPN", "D"),
        ("M1 x 0 0 0 same", "NMOS", "NJF"),
        ("J1 x 0 0 same", "NJF", "PMOS"),
        ("D1 x 0 same", "D", "D(IS=0)"),
        ("M1 x 0 0 0 same", "NMOS", "NMOS(LEVEL=2)"),
    ] {
        let deck = format!("X1 a cell\n.SUBCKT cell x\n{element}\n.model SAME {invalid_local}\n.ENDS\n.model same {global}");
        let document = parse_netlist_document(&deck).unwrap();
        for result in [
            assemble_document(&document),
            assemble_document_with_source_fallback(&document),
        ] {
            let Err(error) = result else {
                panic!("accepted {deck}")
            };
            assert!(
                error.to_string().to_lowercase().contains("same"),
                "{deck}: {error}"
            );
        }
    }
}

#[test]
fn source_fallback_preserves_hierarchy_or_reports_unsupported_legacy_cards() {
    let body =
        "X1 a cell\n.SUBCKT cell x\nR1 x 0 1k RM\n.model rm R(TC1=.1)\n.ENDS\n.model RM R(TC1=0)";
    let source = NetlistDocument::new(format!(".TITLE Local fallback\nDlegacy a 0\n{body}"));
    let circuit = assemble_document_with_source_fallback(&source)
        .unwrap()
        .circuit;
    assert_eq!(device::<Resistor>(&circuit, "X1.R1").tc1, 0.1);
    assert!(circuit.elements().iter().any(|e| e.get_name() == "Dlegacy"));

    let source = NetlistDocument::new(format!("{body}\nZunknown a 0 1"));
    let Err(error) = assemble_document_with_source_fallback(&source) else {
        panic!("unsupported legacy hierarchy was flattened")
    };
    assert!(error.to_string().contains("local models"), "{error}");

    let body = "X1 a cell\n.SUBCKT cell x r=1k\nR1 x 0 {r}\n.ENDS";
    let source = NetlistDocument::new(format!("{body}\nZunknown a 0 1"));
    let Err(error) = assemble_document_with_source_fallback(&source) else {
        panic!("the legacy assembler ignored a parameter")
    };
    assert!(error.to_string().contains("parameters of"), "{error}");
}
