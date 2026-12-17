use spice_core::{
    analysis::DCAnalysis,
    netlist::{assemble_document, assemble_document_with_source_fallback},
    parser::{parse_netlist, parse_netlist_document},
};

const VT: f64 = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
const CELLS: &str = "I1 0 a 1m
I2 0 b 2m
XA a cell
XB b cell
.SUBCKT cell x
Xj x junction
.ENDS
.SUBCKT junction y
D1 y 0 dm
.ENDS
";

#[test]
fn nested_diodes_share_the_declared_model_and_keep_distinct_terminals() {
    let deck = format!("{CELLS}.MODEL DM D(IS=2e-12 N=1.5 RS=10)\n");
    let mut document = parse_netlist_document(&deck).unwrap();
    document.source_text.clear();
    let circuit = assemble_document(&document).unwrap().circuit;
    let voltages = DCAnalysis::new().run(&circuit).unwrap();
    for (name, node, current) in [("XA.Xj.D1", "a", 1e-3_f64), ("XB.Xj.D1", "b", 2e-3)] {
        assert!(circuit.elements().iter().any(|e| e.get_name() == name));
        let expected = 1.5 * VT * (current / 2e-12).ln_1p() + 10.0 * current;
        let actual = voltages[circuit.get_node_index(node).unwrap() - 1];
        assert!(
            (actual - expected).abs() < 2e-6,
            "{node}: {actual} vs {expected}"
        );
    }
}

#[test]
fn omitted_and_undeclared_diode_models_use_the_generic_junction() {
    for deck in [CELLS.to_owned(), CELLS.replace("D1 y 0 dm", "D1 y 0")] {
        let circuit = parse_netlist(&deck).unwrap();
        let voltages = DCAnalysis::new().run(&circuit).unwrap();
        let voltage = voltages[circuit.get_node_index("a").unwrap() - 1];
        assert!((voltage - VT * (1e-3_f64 / 1e-14).ln_1p()).abs() < 2e-6);
    }
}

#[test]
fn mismatched_or_invalid_declared_models_do_not_use_defaults() {
    for model in ["NPN", "D(IS=0)", "D(N=-1)", "D(VT=0)", "D(RS=-1)"] {
        for body in [CELLS, "I1 0 a 1m\nD1 a 0 dm\n"] {
            let deck = format!("{body}.MODEL DM {model}\n");
            let document = parse_netlist_document(&deck).unwrap();
            assert!(assemble_document(&document).is_err(), "{deck}");
            assert!(
                assemble_document_with_source_fallback(&document).is_err(),
                "{deck}"
            );
        }
    }
}

#[test]
fn missing_subcircuit_diode_terminal_is_an_error() {
    assert!(parse_netlist(&CELLS.replace("D1 y 0 dm", "D1 y")).is_err());
}
