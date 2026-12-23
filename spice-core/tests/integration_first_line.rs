//! Titles, byte order marks and comments with `$` or `//`. ngspice 44.2 takes
//! the first line of a deck as the title.
use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist_document, IncludeSources},
};

const FILE: &str = "first.cir";
const DIVIDER: &str = "V1 in 0 9\nR1 in series 1k\nR2 series 0 2k\n.op\n";

fn strict(deck: &str) -> Result<SimulationSession, String> {
    SimulationSession::from_netlist_strict(deck, FILE).map_err(|error| error.to_string())
}

/// Return the number of elements and the voltage of the last node.
fn solve(session: Result<SimulationSession, String>) -> (usize, f64) {
    let mut session = session.unwrap();
    let count = session.circuit().elements().len();
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point");
    };
    (count, voltages[voltages.len() - 1])
}

fn both(deck: &str) -> [(usize, f64); 2] {
    let default = SimulationSession::from_netlist(deck).map_err(|error| error.to_string());
    [strict(deck), default].map(solve)
}

fn assert_divider(deck: &str) {
    for (count, volts) in both(deck) {
        assert_eq!(count, 3, "{deck}");
        assert!((volts - 6.).abs() < 1e-6, "{deck}: {volts}");
    }
}

#[test]
fn strict_import_refuses_a_first_line_that_may_be_a_title() {
    for title in [
        "Resistor in series 5",
        "Rev 2 board 5",
        "R2 board rev 5",
        // The nodes are a value and a device name of other cards.
        "R3 9 r1 5",
        "Voltage divider 5",
        "Capacitor in series 1u",
        "Diode clamp test circuit",
        "Switch bank in the output stage",
        "K1 lamp coupler .5",
        "Kelvin lamp coupler .5",
        "Rload in series 1k",
    ] {
        for blank in ["", "\n \n"] {
            // The node of `R2` names a second resistor, but no other card
            // uses the nodes of the title.
            let body = DIVIDER.replace("R2", "R9");
            let error = strict(&format!("{blank}{title}\n{body}")).err().unwrap();
            let line = 1 + blank.lines().count();
            let expected =
                format!("Parse error: {FILE}:{line}: ambiguous first card '{title}', use .TITLE");
            assert!(error.starts_with(&expected), "{error}");
        }
        assert_divider(&format!(".title {title}\n{DIVIDER}"));
        assert_divider(&format!("* {title}\n{DIVIDER}"));
    }
}

#[test]
fn strict_import_accepts_a_first_line_that_is_clearly_a_card() {
    // A ground node, or a number in the name and a node that others use.
    for deck in [
        DIVIDER.to_string(),
        "Vin 0 in -9\nR1 in series 1k\nR2 series 0 2k\n.op\n".into(),
        "R1 in series 1k\nV1 in 0 9\nR2 series 0 2k\n.op\n".into(),
        "R1 in\n+ series 1k\nV1 in 0 9\nR2 series 0 2k\n.op\n".into(),
        "R1 IN Series 1k\nV1 in 0 9\nR2 series 0 2k\n.op\n".into(),
        "R1 in series 1k\nV1 (in 0) 9\nR2 (series 0) 2k\n.op\n".into(),
        // A card after a comment is no title.
        "* t\nRup in series 1k\nV1 in 0 9\nR2 series 0 2k\n.op\n".into(),
    ] {
        assert_divider(&deck);
    }
    for coils in ["L1 L2", "l1 l2"] {
        let rest = "L1 a 0 1m\nL2 b 0 1m\nR1 b 0 1\nI1 0 a 1\n.op\n";
        for name in ["K1", "Kcore"] {
            strict(&format!("{name} {coils} .5\n{rest}")).unwrap();
        }
    }
    strict("Rload in GND 1k\nV1 in 0 9\nR1 GND 0 1k\n.op\n").unwrap();
    for deck in [
        "Xload a cell\n.subckt cell p\nR1 p 0 1k\n.ends\n.op\n",
        "Dclamp a b DX\n.model DX D\nV1 a 0 1\nR1 b 0 1k\n.op\n",
        "Dclamp a b dx\n.model DX D\nV1 a 0 1\nR1 b 0 1k\n.op\n",
    ] {
        strict(deck).unwrap();
    }
}

#[test]
fn a_node_inside_a_subcircuit_does_not_make_the_title_a_card() {
    let cell = "X1 in cell\n.subckt cell board\nR1 board 0 1k\n.ends\n";
    let error = strict(&format!("R2 board rev 5\nV1 in 0 9\n{cell}.op\n"));
    assert!(error.err().unwrap().contains("ambiguous first card"));
}

#[test]
fn a_card_from_an_include_is_no_title() {
    let mut includes = IncludeSources::new();
    includes.insert("b", "Rload in out 1k\n").unwrap();
    let load = |deck: &str| {
        SimulationSession::from_netlist_strict_with_includes(deck, FILE, &includes)
            .map_err(|error| error.to_string())
    };
    for card in [".inc b", ".inc 'b' $ x", ".inc b // x", ".inc b $ x"] {
        let (count, volts) = solve(load(&format!("{card}\nV1 in 0 9\nR2 out 0 2k\n.op\n")));
        assert_eq!(count, 3, "{card}");
        assert!((volts - 6.).abs() < 1e-6, "{card}: {volts}");
    }
}

#[test]
fn a_card_after_an_empty_include_is_no_title() {
    let mut includes = IncludeSources::new();
    includes.insert("b", "\n").unwrap();
    let deck = ".inc b\nRload in out 1k\nV1 in 0 9\nR2 out 0 2k\n.op\n";
    SimulationSession::from_netlist_strict_with_includes(deck, FILE, &includes).unwrap();
    let title = "\nRload in out 1k\n.inc b\nV1 in 0 9\nR2 out 0 2k\n.op\n";
    let session = SimulationSession::from_netlist_strict_with_includes(title, FILE, &includes);
    let error = session.err().unwrap().to_string();
    assert!(error.contains("first.cir:2: ambiguous"), "{error}");
}

#[test]
fn a_transistor_with_an_extra_node_is_not_dropped() {
    let deck = format!("Jbuf in out s sub JX\n.model JX NJF\n{DIVIDER}");
    assert!(SimulationSession::from_netlist(&deck).is_err());
}

#[test]
fn the_deck_ends_at_an_end_card_with_a_comment() {
    for end in [".end $ x", ".end,$ x", ".END // x", ".end ; x"] {
        for (count, _) in [solve(strict(&format!(
            "* t\n{DIVIDER}{end}\nR9 series 0 2k\n"
        )))] {
            assert_eq!(count, 3, "{end}");
        }
    }
}

#[test]
fn an_included_comment_does_not_open_a_continuation() {
    for comment in ["$ parts", "// parts", "* parts"] {
        let mut includes = IncludeSources::new();
        let text = format!("{comment}\n+ tc1=0.5\n.temp 100\n");
        includes.insert("b", text).unwrap();
        let deck = "* t\nV1 in 0 9\nR2 out 0 2k\nR1 in out 1k\n.inc b\n.op\n";
        let session = SimulationSession::from_netlist_strict_with_includes(deck, FILE, &includes);
        let error = session.err().unwrap().to_string();
        assert!(
            error.contains("b:2: continuation '+' cannot cross"),
            "{error}"
        );
    }
}

#[test]
fn default_import_takes_a_device_without_a_model_as_the_title() {
    for title in [
        "Diode clamp test circuit",
        "Darlington pair with load",
        "Quad amplifier in a loop",
        "JFET buffer with bias",
        "MOSFET inverter with a load",
        "Motor drive with a resistive load",
        "Wien bridge oscillator with load",
        "Diode clamp (rev 2) test",
        "Diode in series with 0 V bias",
        // A declared model name, but not in the place of the model.
        "Diode in series with DX model",
        "S1 bank test circuit",
        // Short lines with a comma after the first word.
        "Diode, DX model",
        "Mixer, 0 dB gain",
        "Q1,Q2 NPN pair",
        "Q1,Q2 current mirror",
        "Switch, NMOS type",
        // Too short for a card.
        "D1 test",
        "J1 test",
        "Q1 output curves",
        "M1 output characteristics",
        "Switch at 0",
        "W1 bank test",
        "Switch bank in the output stage",
        "Wien bridge oscillator test",
    ] {
        let deck = format!("{title}\n.model DX D\n{DIVIDER}");
        assert_eq!(parse_netlist_document(&deck).unwrap().title, title);
        let session = SimulationSession::from_netlist(&deck).map_err(|error| error.to_string());
        let (count, volts) = solve(session);
        assert_eq!(count, 3, "{title}");
        assert!((volts - 6.).abs() < 1e-6, "{title}: {volts}");
        let source = NetlistDocument::new(deck);
        let assembly = assemble_document_with_source_fallback(&source).unwrap();
        assert_eq!(assembly.circuit.elements().len(), 3, "{title}");
    }
    // A number, a ground node or a declared model marks a card.
    for (first, model) in [
        ("D1 in out DX", ""),
        ("Dclamp in 0 DX", ""),
        ("Dclamp in out DX", ".model dx D\n"),
        ("Qamp in out e QX", ".model qx NPN\n"),
        ("Qamp in out e sub QX", ".model qx NPN\n"),
        ("Jbuf in out s JX", ".model jx NJF\n"),
        ("Mload in out s b MX", ".model mx NMOS\n"),
        ("Sbank in out c d SX", ".model sx SW\n"),
        ("Wbank in out V1 WX", ".model wx CSW\n"),
        ("* t\nDclamp in out DX", ""),
        ("Dclamp in GND DX", ""),
        ("Jbuf in out s NJF", ""),
        ("Jbuf in out s njfet", ""),
        ("Jbuf in out s JFET", ""),
        ("Jbuf in out s PJF", ""),
        ("Jbuf in out s PJFET", ""),
        ("Drect in out D", ""),
        ("Drect in out diode", ""),
        ("Qamp in out e PNP", ""),
        ("Mload in out s b NMOS", ""),
        ("Qamp in out e npn", ""),
        ("Mload in out s b PMOS", ""),
    ] {
        let deck = format!("{first}\n{model}{DIVIDER}");
        let document = parse_netlist_document(&deck).unwrap();
        assert_eq!(document.components.len(), 4, "{first}");
    }
}

#[test]
fn default_import_refuses_a_grouped_device_on_the_first_line() {
    for (first, model) in [
        ("Dclamp ( in out ) DX", ".model DX D\n"),
        ("Dclamp in , out DX", ".model DX D\n"),
        ("Dclamp (in 0) DX", ""),
        ("Dclamp (in out DX", ".model DX D\n"),
        ("Qamp ( in out e ) QX", ".model QX NPN\n"),
        ("Mload ( in out s b ) MX", ".model MX NMOS\n"),
        ("Sbank ( in out ) ( c d ) SX", ".model SX SW\n"),
        // One field for several nodes, and a missing parenthesis.
        ("Dclamp (in,out) DX", ".model DX D\n"),
        ("Dclamp (in out DX)", ".model DX D\n"),
        ("Dclamp (in,out DX", ".model DX D\n"),
        ("Dclamp (in 0 DX", ""),
        ("Qamp (in,out,e) QX", ".model QX NPN\n"),
        ("Jbuf (in,out,s) JX", ".model JX NJF\n"),
        ("Mload (in,out,s,b) MX", ".model MX NMOS\n"),
        ("Sbank (in,out) (c,d) SX", ".model SX SW\n"),
        ("S1 (in,out) (c,0) SX", ".model SX SW\n"),
        ("S1 in,out c,d SX", ".model SX SW\n"),
        ("S1(in,out) (c,0) SX", ".model SX SW\n"),
        ("D1(in,0) DX", ".model DX D\n"),
        ("W1 (in,out) V1 WX", ".model WX CSW\n"),
    ] {
        let deck = format!("{first}\n{model}{DIVIDER}");
        let error = SimulationSession::from_netlist(&deck).err();
        let error = error.unwrap_or_else(|| panic!("{first}")).to_string();
        assert!(error.contains("start a title with .TITLE"), "{error}");
    }
}

#[test]
fn a_switch_without_controls_keeps_its_first_line() {
    let rest = "V1 in 0 9\nR1 out 0 2k\n.model SWITCH SW RON=1k\n.op\n";
    let deck = format!("SW in out SWITCH\n{rest}");
    let (count, volts) = solve(SimulationSession::from_netlist(&deck).map_err(|e| e.to_string()));
    assert_eq!(count, 3);
    assert!((volts - 6.).abs() < 1e-6, "{volts}");
    // The same words with a model that is not declared are a title.
    let deck = format!("Switch in out demo\n{rest}");
    let session = SimulationSession::from_netlist(&deck).unwrap();
    assert_eq!(session.circuit().elements().len(), 2);
}

#[test]
fn an_incomplete_switch_is_not_dropped() {
    for first in ["", "* t\n"] {
        for switch in ["S1 in series 0 SX", "W1 in series WX"] {
            let models = ".model SX SW\n.model WX CSW\n";
            let deck = format!("{first}{switch}\n{models}{DIVIDER}");
            assert!(SimulationSession::from_netlist(&deck).is_err(), "{deck}");
        }
    }
    // Only the first line may be a title with these words.
    let deck = format!("* t\nS1 bank test circuit\n{DIVIDER}");
    assert!(SimulationSession::from_netlist(&deck).is_err());
}

#[test]
fn a_byte_order_mark_is_no_part_of_the_first_line() {
    let mark = '\u{feff}';
    for first in ["", "* t\n", ".title t\n", "\n"] {
        assert_divider(&format!("{mark}{first}{DIVIDER}"));
    }
    // Only one mark. A second one is text.
    let twice = format!("{mark}{mark}{DIVIDER}");
    assert!(strict(&twice).is_err());
    let none = IncludeSources::new();
    assert!(SimulationSession::from_netlist_strict_with_includes(&twice, FILE, &none).is_err());

    let deck = format!("{mark}* t\nV1 in 0 9\n.inc a\n.inc b\n.op\n");
    let mut includes = IncludeSources::new();
    includes
        .insert("a", format!("{mark}R1 in series 1k\n"))
        .unwrap();
    includes
        .insert("b", format!("{mark}R2 series 0 2k"))
        .unwrap();
    let session = SimulationSession::from_netlist_strict_with_includes(&deck, FILE, &includes);
    let (count, volts) = solve(session.map_err(|error| error.to_string()));
    assert_eq!(count, 3);
    assert!((volts - 6.).abs() < 1e-6, "{volts}");
}

#[test]
fn a_dollar_or_two_slashes_after_a_space_start_a_comment() {
    for deck in [
        "* t\nV1 in 0 9 $ supply\nR1 in series 1k // top 5\nR2 series 0 2k\t$ low\n.op $ run\n",
        "* t\n$ R9 in 0 1\nV1 in 0 9\n// R9 in 0 1\n  $ x\nR1 in series 1k\nR2 series 0 2k\n.op\n",
        "* t\nV1 in 0 9\nR1 in $ a\n$ b\n+ series // c\n+ 1k $ d ; e\nR2 series 0 2k ; $ f\n.op\n",
        "* t\n.param r=1k $ r=5\nV1 in 0 9\nR1 in series {r}\nR2 series 0 {2*r} $ x\n.op\n",
        "* t\nV1 in 0 9,$ x\nR1 in series 1k,// x\nR2 series 0 2k , $ x\n.op\n",
        "$ t\nV1 in 0 9\nR1 in series 1k\nR2 series 0 2k\n.op\n.end $ x\n",
    ] {
        assert_divider(deck);
    }
    // Without the space these are names.
    let deck = "* t\nV1 in 0 9\nR1 in net$1 .5k\nR3 net$1 a//b .5k\nR2 a//b 0 2k\n.op\n";
    for (count, volts) in both(deck) {
        assert_eq!(count, 4);
        assert!((volts - 6.).abs() < 1e-6, "{volts}");
    }
    assert!(strict("* t\nR1 a 0 1k\nR2 a 0 $ 2k\n.op\n").is_err());
}

#[test]
fn a_transistor_with_a_comment_keeps_its_model() {
    let deck = "* t\nV1 c 0 5\nI1 0 b 1u\nQ1 c b 0 QN $ output stage\n.model QN NPN(BF=50)\n\
                .op\n";
    let document = parse_netlist_document(deck).unwrap();
    assert_eq!(document.components[2].raw_fields.len(), 5);
    let results = both(deck);
    assert_eq!(results[0], results[1]);
}

#[test]
fn a_title_and_a_control_command_keep_dollars() {
    let title = "Filter // two stages $ 5";
    let document = parse_netlist_document(&format!("{title}\n{DIVIDER}")).unwrap();
    assert_eq!(document.title, title);
    let deck = format!(".title Cost $ 5\n{DIVIDER}");
    assert_eq!(parse_netlist_document(&deck).unwrap().title, "Cost $ 5");
    let deck = format!("* t\n{DIVIDER}.control\nprint $ x\n$ whole line\n.endc\n");
    let block = parse_netlist_document(&deck).unwrap().control_block;
    assert!(format!("{block:?}").contains("$ X"), "{block:?}");
}
