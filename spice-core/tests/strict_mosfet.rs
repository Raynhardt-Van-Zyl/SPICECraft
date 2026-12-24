//! Strict import refuses the options and thresholds that the MOSFET model
//! does not use. Compatibility import keeps its earlier results.
use spice_core::engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession};

const BIAS: &str = "* t\nV1 v 0 5\nV2 g 0 2\nR1 v d 1k\n";
const RUN: &str = ".model NM NMOS(KP=100u VTO=1)\n.op\n";

fn refusal(deck: &str) -> String {
    let session = SimulationSession::from_netlist_strict(deck, "mos.cir");
    let error = session.err().unwrap_or_else(|| panic!("accepted\n{deck}"));
    error.to_string()
}

fn drain(session: spice_core::Result<SimulationSession>) -> f64 {
    let mut session = session.unwrap();
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point");
    };
    real_node_value(session.circuit(), &voltages, "d").unwrap()
}

#[test]
fn an_option_without_effect_is_refused_at_its_line() {
    for (operands, option, line) in [
        ("W=10u L=1u TEMP=125", "TEMP", 5),
        ("W=10u L=1u dtemp = 98", "DTEMP", 5),
        ("W=10u L=1u OFF", "OFF", 5),
        ("OFF W=10u L=1u", "OFF", 5),
        ("W=10u\n+ L=1u\n+ NRD=1", "NRD", 7),
        ("W=10u IC=1,2,3", "IC", 5),
        ("(W=10u\n+ LL=1u)", "LL", 6),
        ("10u 1u", "10U", 5),
        // The same name is a parameter in the first value.
        ("W={T*1u}\n+ T=3", "T", 6),
        ("W='T*1u'\n+ T=3", "T", 6),
        ("W={10u*(T)}\n+ T=3", "T", 6),
        ("W=10u L=1u\n+ T=3", "T", 6),
        // A word behind a value.
        ("W=10u\n+ L=1u\n+ thermal", "THERMAL", 7),
        ("(W=10u,\n+ L=1u) L=1u\n+ x L=1u", "X", 7),
    ] {
        let card = format!("M1 d g 0 0 NM {operands}\n");
        let error = refusal(&format!("{BIAS}{card}.param T=10\n{RUN}"));
        let expected = format!("mos.cir:{line}: unsupported option '{option}' on 'M1'");
        assert!(error.contains(&expected), "{operands}: {error}");

        let cell = format!("{BIAS}X1 d g cell\n.subckt cell d g T=10\n{card}.ends\n{RUN}");
        let error = refusal(&cell);
        assert!(
            error.contains(&format!("mos.cir:{}:", line + 2))
                && error.contains(&format!("'{option}'"))
                && error.contains("X1.M1"),
            "{operands}: {error}"
        );
    }
    // A node with the name of the option.
    let error = refusal(&format!(
        "{BIAS}R2 off g 1k\nM1 off g 0 0 NM W=10u L=1u\n+ OFF\n{RUN}"
    ));
    assert!(
        error.contains("mos.cir:7: unsupported option 'OFF'"),
        "{error}"
    );
    let error = refusal(&format!("{BIAS}M1 d g 0 0 NM W=(10u L=1u\n{RUN}"));
    assert!(error.contains("mos.cir:5: MOSFET 'M1'"), "{error}");
    let session =
        SimulationSession::from_netlist(&format!("{BIAS}M1 d g 0 0 NM W=10u L=1u TEMP=125\n{RUN}"));
    assert!((drain(session) - 4.5).abs() < 1e-6);
}

#[test]
fn every_geometry_option_is_accepted() {
    let deck = format!("{BIAS}M1 d g 0 0 NM (w=10u L=1u) M=2 AD=1p AS=1p PD=4u PS=4u\n{RUN}");
    // 5 V − 1 kΩ × 2 × 100 µA/V² × 10 × (1 V)² / 2.
    let actual = drain(SimulationSession::from_netlist_strict(&deck, "mos.cir"));
    assert!((actual - 4.).abs() < 1e-6, "{actual}");
}

#[test]
fn a_depletion_threshold_is_refused() {
    let top = |model: &str| format!("{BIAS}M1 d g 0 0 NM W=10u L=1u\n{model}\n.op\n");
    for (model, line, reason) in [
        (
            ".model NM NMOS(KP=100u\n+ VTO=-1)",
            7,
            "NMOS with a negative VTO",
        ),
        (".model NM PMOS(VT0=1)", 6, "PMOS with a positive VT0"),
        (
            ".model NM NMOS(VTO=1\n+ VT0=-1)",
            7,
            "NMOS with a negative VT0",
        ),
        (".model NM NMOS(VTO=1\n+ VT0=1)", 7, "same parameter"),
        (
            ".param v=2\n.model NM NMOS(VTO={-v})",
            7,
            "NMOS with a negative VTO",
        ),
    ] {
        let error = refusal(&top(model));
        assert!(
            error.contains(&format!("mos.cir:{line}:")) && error.contains(reason),
            "{error}"
        );
    }
    // The default of the definition is valid, the value of this call is not.
    let cell = |call: &str| {
        format!(
            "{BIAS}X1 d g cell {call}\n.subckt cell d g v=1\nM1 d g 0 0 NM W=10u L=1u\n\
             .model NM NMOS(KP=100u VTO={{v}})\n.ends\n.op\n"
        )
    };
    let error = refusal(&cell("v=-1"));
    assert!(
        error.contains(".MODEL 'NM': NMOS with a negative VTO") && error.ends_with("(instance X1)"),
        "{error}"
    );
    let actual = drain(SimulationSession::from_netlist_strict(&cell(""), "mos.cir"));
    assert!((actual - 4.5).abs() < 1e-6, "{actual}");
    // Compatibility import still reads the magnitude.
    let actual = drain(SimulationSession::from_netlist(&top(
        ".model NM NMOS(KP=100u VTO=-1)",
    )));
    assert!((actual - 4.5).abs() < 1e-6, "{actual}");
}

#[test]
fn a_sweep_cannot_turn_the_channel_into_a_depletion_device() {
    let deck = |from: &str, to: &str| {
        format!(
            "{BIAS}M1 d g 0 0 NM W=10u L=1u\n.param v={from}\n\
             .model NM NMOS(KP=100u VTO={{v}})\n.op\n.step param v list {from} {to}\n"
        )
    };
    let run = |deck: &str| {
        SimulationSession::from_netlist(deck).and_then(|mut s| s.run(AnalysisRequest::Infer))
    };
    run(&deck("1", "0")).unwrap();
    // 0.3 - 3 * 0.1 is -5.6e-17.
    run(&deck("0", "0.1").replace("VTO={v}", "VTO={0.3-3*v}")).unwrap();
    // A deck that starts with a depletion threshold keeps its earlier results.
    run(&deck("-1", "-2")).unwrap();
    let error = run(&deck("1", "-1")).unwrap_err().to_string();
    assert!(
        error.contains("'NM'") && error.contains("VTO=-1"),
        "{error}"
    );
}

#[test]
fn a_jfet_keeps_its_area_and_both_thresholds() {
    // The checks above are for MOSFETs. ID = AREA BETA VTO^2 = 2 mA.
    let deck = |fields: &str| {
        format!(
            "* t\nV1 v 0 5\nR1 v d 1k\nJ1 d 0 0 NJ AREA=.5\n\
             .model NJ NJF({fields} BETA=1m)\n.op\n"
        )
    };
    let session = SimulationSession::from_netlist_strict(&deck("VTO=-2"), "jfet.cir");
    let actual = drain(session);
    assert!((actual - 3.).abs() < 1e-6, "{actual}");
    SimulationSession::from_netlist_strict(&deck("VTO=-2 VT0=-2"), "jfet.cir").unwrap();
}
