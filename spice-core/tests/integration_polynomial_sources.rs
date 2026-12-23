//! Linear `POLY(n)` forms of E, F, G and H sources.
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, TransientAnalysis},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
};

/// Two controls, 2 V and 2 mA at A, 3 V and 3 mA at B.
const CONTROLS: &str = "VA a 0 DC 2 AC 1 PULSE(2 4 1u 1u 1u 5u 20u)\nVB b 0 3\n\
                        RA a a1 1k\nVM a1 0 0\nRB b b1 1k\nVN b1 0 0\n";

fn session(deck: &str) -> SimulationSession {
    SimulationSession::from_netlist_strict(deck, "poly.cir")
        .unwrap_or_else(|error| panic!("{error}\n{deck}"))
}

fn node(circuit: &Circuit, name: &str) -> usize {
    circuit.get_node_index(name).unwrap() - 1
}

fn output(deck: &str) -> f64 {
    let session = session(deck);
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    voltages[node(session.circuit(), "o")]
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 1e-12 + 1e-8 * expected.abs()
}

#[test]
fn each_source_adds_its_constant_and_linear_terms() {
    for (card, expected) in [
        // 1 + 10 * 2 V + 100 * 3 V
        ("E1 o 0 POLY(2) a 0 b 0 1 10 100", 321.),
        ("E1 o 0 poly ( 2 ) (a,0) (b,0) 1 10 100", 321.),
        ("E1 o 0 POLY(2)(a,0,b,0) 1 10 100", 321.),
        ("E1 o 0 POLY(2) b a 0 a 1 {k} {2*k}", 1. + 10. - 40.),
        // Missing gains are zero. So are the nonlinear ones here.
        ("E1 o 0 POLY(2) a 0 b 0 1 10", 21.),
        ("E1 o 0 POLY(1) a 0 0 3 0 0 0", 6.),
        ("E1 o 0 POLY(2) (a,0) (b,0) (1) ( 10 ) (-5e+0)", 6.),
        (
            "E1 o 0 POLY(2) a 0 b 0 {{k}} '{k}' {k*{.1}}",
            10. + 20. + 3.,
        ),
        // The output nodes may be grouped too.
        ("E1 (o 0) POLY(1) (a 0) 0 5", 10.),
        ("E1 (o 0)POLY(1) (a,0) 0 5", 10.),
        ("E1 o,0,POLY(1) a 0 0 5", 10.),
        ("E1 o 0,Poly(1) (a,0) 0 5", 10.),
        ("G1 (0,o) POLY(1) (a,0) 0 5m", 10.),
        ("G1 (0,o)POLY (1) (a 0) 0 5m", 10.),
        ("F1 (0 o) poly (1) VM 0 5", 10.),
        ("H1 o,0 POLY(1) VM 0 5k", 10.),
        // Nodes of that name on plain cards, 0 V here.
        ("E1 o 0 a poly (3)\nRP poly 0 1", 6.),
        ("E1 o 0 a poly ((3))\nRP poly 0 1", 6.),
        ("E1 o 0 a xpoly (3)\nRP xpoly 0 1", 6.),
        ("E1 o 0 a 0 max(3,poly)\n.param poly=1", 6.),
        ("F1 0 o VM {max(3, poly)}\n.param poly=1", 6.),
        // Currents of 2 and 3 mA, into 1 kohm for the current outputs.
        ("G1 0 o POLY(2) a 0 b 0 1m 1m 2m", 9.),
        ("F1 0 o POLY(2) VM VN 1m 10 -5", 1. + 20. - 15.),
        ("H1 o 0 POLY(2) VM VN 1 1k 2k", 9.),
        ("H1 o 0 POLY(1) (VM) 0 1k", 2.),
    ] {
        // Sense sources may follow the card.
        for deck in [
            format!("{CONTROLS}{card}\nRL o 0 1k\n"),
            format!("{card}\nRL o 0 1k\n{CONTROLS}"),
        ] {
            let actual = output(&format!("* poly\n.param k=10\n{deck}.op\n.end\n"));
            // Allow for the 1 pS node shunt and the 1 uohm behavioral output.
            assert!(close(actual, expected), "{card}: {actual} {expected}");
        }
    }
}

/// The same transfer with POLY cards and with plain linear sources.
fn pair() -> [String; 2] {
    let common = format!("* poly\n{CONTROLS}X1 a b o cell\nX2 b a p cell\nRo o 0 1k\nRp p 0 1k\n");
    let cell = |sources: &str| {
        format!(
            "{common}.subckt cell p q out\nRp p s 1k\nVs s 0 0\nRq q t 2k\nVt t 0 0\n{sources}\
             Rm m 0 1k\nCm m 0 1n\nRn n out 1k\nCn out 0 1n\n.ends\n"
        )
    };
    [
        cell(
            "G1 0 m POLY(2) p 0 q p 1m 2m -1m\nF1 0 m POLY(2) Vs Vt 0 2 3\n\
             E1 n k POLY(2) m 0 p q .5 2 1\nH1 k 0 POLY(1) Vt .25 1k\n",
        ),
        cell(
            "IG 0 m 1m\nG1 0 m p 0 2m\nG2 0 m q p -1m\nF1 0 m Vs 2\nF2 0 m Vt 3\n\
             VE n n1 .5\nE1 n1 n2 m 0 2\nE2 n2 k p q 1\nVH k k1 .25\nH1 k1 0 Vt 1k\n",
        ),
    ]
}

#[test]
fn polynomials_in_subcircuits_match_plain_sources_in_dc_ac_and_transient() {
    let [poly, plain] = pair().map(|deck| session(&deck));
    let nodes = |session: &SimulationSession| ["o", "p"].map(|n| node(session.circuit(), n));
    let bias = [&poly, &plain].map(|s| DCAnalysis::new().run(s.circuit()).unwrap());
    let ac = [&poly, &plain].map(|s| ACAnalysis::new(1e3, 1e7, 3).run(s.circuit()).unwrap());
    // A fixed grid compares the devices, not two adaptive step sequences.
    let mut transient = TransientAnalysis::new(10e-6, 50e-9);
    transient.timestep_controller.min_timestep = 50e-9;
    transient.timestep_controller.max_timestep = 50e-9;
    let trace = [&poly, &plain].map(|s| transient.run(s.circuit()).unwrap());
    assert_eq!(trace[0].time_points, trace[1].time_points);
    for (a, b) in nodes(&poly).into_iter().zip(nodes(&plain)) {
        assert!(bias[0][a].abs() > 1.);
        assert!(close(bias[0][a], bias[1][b]));
        for (x, y) in ac[0].iter().zip(&ac[1]) {
            let (x, y) = (x.voltages[a], y.voltages[b]);
            assert!((x - y).norm() < 1e-8 * y.norm(), "{x} {y}");
        }
        for (x, y) in trace[0].voltages.iter().zip(&trace[1].voltages) {
            assert!((x[a] - y[b]).abs() < 1e-6, "{} {}", x[a], y[b]);
        }
    }
}

#[test]
fn coefficients_follow_a_parameter_step() {
    let deck = format!(
        "* poly\n.param k=1\n{CONTROLS}E1 o 0 POLY(2) a 0 b 0 {{k}} {{2*k}} 1\nRL o 0 1k\n\
         .step PARAM k LIST 1 2 -1\n.op\n.end\n"
    );
    // A parameter sweep accepts constant sources only.
    let deck = deck.replace(" AC 1 PULSE(2 4 1u 1u 1u 5u 20u)", "");
    let mut session = session(&deck);
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep")
    };
    let o = node(session.circuit(), "o");
    for (row, expected) in result.node_voltages.iter().zip([8., 13., -2.]) {
        assert!(close(row[o], expected), "{} {expected}", row[o]);
    }
}

const OUTPUTS: &str = "write two output nodes before POLY";
const GROUPED: &str = "invalid node";

#[test]
fn unsupported_polynomials_name_the_card_and_the_reason() {
    for (card, reason) in [
        (
            "E1 o 0 POLY(1) a 0 0 1 2",
            "coefficient 3 belongs to a nonlinear term",
        ),
        (
            "E1 o 0 POLY(2) a 0 b 0 0 1 1 0 {k-1}",
            "coefficient 5 belongs",
        ),
        ("E1 o 0 POLY(1) a 0 5", "a single coefficient is ambiguous"),
        ("E1 o 0 POLY(2) a 0 b", "control 2 of 2 is missing"),
        ("F1 o 0 POLY(2) VM", "control 2 of 2 is missing"),
        ("G1 o 0 POLY(1) a 0", "no coefficients"),
        ("E1 o 0 POLY(0) 5", "invalid number of controls '0'"),
        ("E1 o 0 POLY(1 a 0 0 5", "missing ')'"),
        ("H1 o 0 POLY(1) VM 0 zz", "invalid coefficient 'zz'"),
        // ngspice reads only the leading number of these.
        ("E1 o 0 POLY(2) a 0 b 0 1 10-5", "'10-5' in braces"),
        ("E1 o 0 POLY(1) a 0 1 2*k", "'2*k' in braces"),
        ("E1 o 0 POLY(1) a 0 1e-3e-2 1", "'1e-3e-2' in braces"),
        ("E1 o 0 POLY(1) a 0 10ke-5 1", "'10ke-5' in braces"),
        ("E1 o 0 POLY(1) a 0 {k}-{k} 1", "'{k}-{k}' in braces"),
        ("E1 o 0 POLY(1) a 0 'k'-'k' 1", "''k'-'k'' in braces"),
        ("E1 o 0 x POLY(1) a 0 0 5", OUTPUTS),
        ("E1 o 0 a POLY(1 5", OUTPUTS),
        ("E1 POLY(1) a 0 0 5", OUTPUTS),
        ("E1 (o,0) (POLY(1) (a,0)) 0 5", GROUPED),
        (
            "E1 (o,0) POLY=1 (a,0) 0 5",
            "unsupported expression 'POLY=1'",
        ),
        ("E1 o 0 (POLY=1 (a,0) 5", GROUPED),
        ("E1 (o,0) POLY 1 (a,0),0 5", "invalid gain '(a,0),0 5'"),
        ("E1 o,0,POLY{1} a 0 0 5", "invalid gain '0 0 5'"),
    ] {
        let deck = format!("* poly\n.param k=1\n{CONTROLS}{card}\nRL o 0 1k\n.op\n.end\n");
        let error = match SimulationSession::from_netlist_strict(&deck, "poly.cir") {
            Ok(_) => panic!("accepted {card}"),
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains(reason) && error.contains("poly.cir:9"),
            "{card}: {error}"
        );
        // The permissive import must not run the deck without the source.
        let error = match SimulationSession::from_netlist(&deck) {
            Ok(_) => panic!("accepted {card}"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains(reason), "{card}: {error}");
    }

    // A sense source must exist where the card is.
    let deck = "* poly\nVM a 0 1\nRA a 0 1k\nX1 o cell\nRL o 0 1k\n.subckt cell o\n\
                F1 0 o POLY(1) VM 0 1\n.ends\n.op\n.end\n";
    let error = match SimulationSession::from_netlist_strict(deck, "poly.cir") {
        Ok(_) => panic!("accepted an outer sense source"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("X1.F1") && error.contains("VM"), "{error}");
}

#[test]
fn hostile_cards_end_with_an_error() {
    // Quadratic work on this card would take minutes.
    let name = "n".repeat(50_000);
    let mut cards = vec![format!("E1 {name} {name}b{}", " poly".repeat(50_000))];
    for (open, close) in [("(", ")"), ("{", "}")] {
        let [open, close] = [open, close].map(|c| c.repeat(100_000));
        cards.push(format!("E1 o 0 POLY(1) a 0 {open}1{close} 5"));
    }
    for card in cards {
        let deck = format!("* poly\nVA a 0 1\n{card}\nRL o 0 1k\n.op\n.end\n");
        assert!(SimulationSession::from_netlist_strict(&deck, "poly.cir").is_err());
    }
}
