//! The suffixes `mil` and `a`. ngspice 44.2 reads both on device cards, but
//! ignores `mil` in a parameter expression.
use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

const FILE: &str = "suffix.cir";

fn refusal(deck: &str) -> String {
    let session = SimulationSession::from_netlist_strict(deck, FILE);
    let error = session.err().unwrap_or_else(|| panic!("accepted\n{deck}"));
    error.to_string()
}

fn value_of(card: &str) -> [f64; 2] {
    let deck = format!("* t\n.param w=3mil n=2\n{card}\nV1 s 0 1\nR9 a 0 1k\n.op\n");
    [
        SimulationSession::from_netlist_strict(&deck, FILE),
        SimulationSession::from_netlist(&deck),
    ]
    .map(|session| session.unwrap().circuit().elements()[0].get_value())
}

#[test]
fn a_mil_is_rounded_once_in_every_value() {
    for (value, exact) in [
        ("10mil", 254e-6),
        ("10MIL", 254e-6),
        ("10mils", 254e-6),
        ("+.5Mil", 12.7e-6),
        ("1.5mil", 38.1e-6),
        ("1.e2mil", 2.54e-3),
        ("0.1e-1mil", 254e-9),
        ("{10mil}", 254e-6),
        ("{w}", 76.2e-6),
        ("'n*w'", 152.4e-6),
        ("1mi", 1e-3),
        ("1meg", 1e6),
        ("1milli", 25.4e-6),
    ] {
        assert_eq!(value_of(&format!("R1 a s {value}")), [exact; 2], "{value}");
    }
}

#[test]
fn strict_import_refuses_the_suffix_a_in_every_value() {
    for (card, literal) in [
        ("R1 a s 100a", "100a"),
        ("R1 a s {2*5A}", "5A"),
        ("C1 a s 1p IC=5a", "5a"),
        ("C1 a s 1.5e-3Amp", "1.5e-3Amp"),
        ("I1 a s DC 5A", "5A"),
        ("I1 a s 1 AC 2amps", "2amps"),
        ("I1 a s SIN(0 5A 1k)", "5A"),
        ("I1 a s PWL(0 0 1u .5a)", ".5a"),
        ("B1 a s I=V(s)*2a", "2a"),
        // The letters V and I alone are no probe.
        ("B1 0 a I=5A", "5A"),
        ("B1 0 a V=5A*V(s)", "5A"),
        ("R1 a s {i*5a}", "5a"),
        ("E1 a 0 s 0 3a", "3a"),
        ("E1 a 0 (s,0) 3a", "3a"),
        ("E1 a 0 POLY(2) (s,0) (s,0) 0 1a 2", "1a"),
        ("F1 a 0 V1 3a", "3a"),
        ("F1 a 0 POLY(1) V1 0 3a", "3a"),
        ("F1 a 0 POLY(1) V1 5a 1", "5a"),
        ("E1 (a,0)POLY(1) (s,0) 0 5a", "5a"),
        ("E1 a,0,POLY(1) s 0 0 5a", "5a"),
        ("R1 a s {if(5a==w,1,2)}", "5a"),
        ("R1 a s 1k\n.model DX D IS = 1a", "1a"),
        ("R1 a s 1k\n.subckt c (1a 2a) r=5a", "5a"),
        ("R1 a s 1k\n.meas dc 2a find V(a) at=1a", "1a"),
        ("K1 L1 L2 .5a", ".5a"),
        ("M1 a s 0 0 MX W=1u L=2a", "2a"),
        ("J1 a s 0 JX 2a", "2a"),
        ("J1 a s 0 0 JX 2a", "2a"),
        ("X1 a s cell r=1a", "1a"),
        ("R1 a s 1k\n.model DX D(IS=1a)", "1a"),
        ("R1 a s 1k\n.param x=3a", "3a"),
        ("R1 a s 1k\n.ic V(a)=2a", "2a"),
        ("R1 a s 1k\n.tran 1n 1a", "1a"),
        ("R1 a s 1k\n.dc V1 0 1a 1", "1a"),
        ("R1 a s 1k\n.meas dc m find V(a) at=1a", "1a"),
    ] {
        // The value is on the last line of the first card or directive.
        let deck = format!("* t\n{card}\nV1 s 0 1\nR9 a 0 1k\n");
        let line = 1 + card.lines().count();
        let error = refusal(&deck);
        assert!(
            error.starts_with(&format!(
                "Parse error: {FILE}:{line}: unclear suffix in '{literal}'"
            )),
            "{card}: {error}"
        );
    }
    let cell = "* t\nX1 a cell\n.subckt cell p\nR1 p 0\n+ 1a\n.ends\n.op\n";
    let error = refusal(cell);
    assert!(
        error.contains("suffix.cir:5") && error.contains("'1a'"),
        "{error}"
    );
}

#[test]
fn names_may_end_with_a_after_a_digit() {
    let deck =
        "* t\n.ic V(1a)=0\nV1 1a 0 1\nR1 1a 2A 1k\nE1 3a 0 1a 2A 2\nR2 (2A,0) 1k\nR3 3a 0 1k\n\
        E2 4a 0 POLY(1) 1a 0 0 1\nR4 4a 0 1k\nB1 5a 0 V=V(1a, 2A)+I(V1)\nR5 5a 0 1k\n\
        X1 1a 5a 1b\n.subckt 1b 1a 2a\nR1 1a 2a 1k\n.ends\n\
        S1 1a 2A 3a 0 SX\n.model SX SW\n.meas dc m max V(1a,2A)\n.dc V1 0 1 1\n.end\n";
    let deck = deck.replace(".ic V(1a)=0\n", "");
    SimulationSession::from_netlist_strict(&deck, FILE).unwrap();
    SimulationSession::from_netlist_strict(
        ".title 5A supply\nV1 1a 0 1 ; 5A\nR1 1a 0 1k\n.op\n",
        FILE,
    )
    .unwrap();
    let source = "V_5A in 0 DC 1 AC 1\nR9 in 0 1k\n";
    for cards in [
        "X1 in 0 c\n.subckt c (1a 2a)\nR1 1a 2a 1k\n.ends",
        "X1 in 0 c\n.subckt c (1a,2a) r=1k\nR1 1a 2a {r}\n.ends",
        "D1 in 0 2A\n.model 2A D",
        "J1 in 0 0 2A\n.model 2A NJF",
        "W1 in 0 V_5A 2A ON\n.model 2A CSW",
        "S1 in 0 in 0 2A ON\n.model 2A SW",
        "M1 in 0 0 0 2A W=1u L=1u\n.model 2A NMOS(LEVEL=1 VTO=1)",
        "Q1 in 0 0 2A\n.model 2A NPN",
        "Q1 in 0 0 0 2A\n.model 2A NPN",
        "R1 1a 0 1k\nE1 1a 0 POLY(2) in 0 5a 0 0 1 1\nR2 5a 0 1k\nR3 5a in 1k",
        "R1 in 0 1k\n.param 1a=2k 2a = 3",
        "X1 in 1a 2a cell\nR1 1a 0 1k\nR2 2a 0 1k\n.subckt cell a b c\nR1 a b 1k\nR2 b c 1k\n.ends",
        "G1 0 o in 2a 1m\nR1 o 0 1k\nR2 2a 0 1k",
        "E1 o 0 POLY(2) (in,0) (2a,0) 0 1 1\nR1 o 0 1k\nR2 2a 0 1k",
        "E1 o 0 POLY(2) (2a,0) (2a,0) 0 1 1\nR1 o 0 1k\nR2 2a 0 1k",
        "R1 in 2a 1k\nR2 2a 0 1k\n.tf v(2a) V_5A",
        "R1 in 2a 1k\nR2 2a 0 1k\n.tran 1n 1u\n.meas tran m max i(V_5A)",
        "J1 in 0 0 0 2A\n.model 2A NJF",
        // Expressions in a definition without a call.
        ".subckt c 1a 2a\nE1 1a 0 TABLE {V(1a, 2a)} = (0,0) (1,2)\n.ends",
        ".subckt c 1a 2a\nG1 1a 0 VALUE= {V(1a, 2a)}\n.ends",
        "R1 in 1a 1k\nR2 1a 0 1k\n.ac lin 2 1 2\n.meas ac m max VM(1a)",
        "R1 in 1a 1k\nR2 1a 0 1k\n.ac lin 2 1 2\n.meas ac 2a max VDB(1a)",
        "R1 in 1a 1k\nC1 1a 0 1n\n.pz in 0 1a 0 vol pz",
        ".dc V_5A 4 5 1",
    ] {
        let deck = format!("* t\n{source}{cards}\n");
        SimulationSession::from_netlist_strict(&deck, FILE)
            .unwrap_or_else(|error| panic!("{error}\n{deck}"));
    }
}

#[test]
fn compatibility_import_ignores_the_suffix_a() {
    let deck = "* t\nI1 0 a 5A\nR1 a 0 2\n.op\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point");
    };
    assert!((voltages[0] - 10.).abs() < 1e-9, "{}", voltages[0]);
}
