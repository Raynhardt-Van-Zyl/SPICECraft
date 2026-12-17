use spice_core::{
    analysis::DCAnalysis,
    circuit::{
        elements::{Mosfet, MosfetModel},
        Circuit,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn model<'a>(circuit: &'a Circuit, name: &str) -> &'a MosfetModel {
    &circuit
        .elements()
        .iter()
        .find(|e| e.get_name() == name)
        .and_then(|e| e.as_any().downcast_ref::<Mosfet>())
        .unwrap_or_else(|| panic!("missing {name}"))
        .model
}

fn session(deck: &str) -> SimulationSession {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

#[test]
fn nominal_currents_and_areas_survive_hierarchy_and_source_fallback() {
    let card = "M1 d 0 s 0 ch AD={n * 1p} AS=5p M=2.5";
    let definitions =
        ".PARAM n=2\n.MODEL CH NMOS(LEVEL=1 is='n * 5f' Js={n * 10m} CBD=0 CBS=0 CJ=1m)";
    let nested = session(&format!(
        "X1 d s cell\n.SUBCKT cell d s\n{card}\n.ENDS\n{definitions}"
    ));
    let source = NetlistDocument::new(format!("{card}\nDlegacy 0 d\n{definitions}"));
    let legacy = assemble_document_with_source_fallback(&source).unwrap();
    for m in [
        model(nested.circuit(), "X1.M1"),
        model(&legacy.circuit, "M1"),
    ] {
        assert_eq!(m.multiplier, 2.5);
        assert_eq!((m.is, m.js), (10e-15, 0.02));
        assert_eq!((m.drain_area, m.source_area), (2e-12, 5e-12));
        assert_eq!((m.cbd, m.cbs), (0., 0.));
    }
    let default = parse_netlist("M1 d 0 s 0 NM\n.MODEL NM NMOS(LEVEL=1)").unwrap();
    let m = model(&default, "M1");
    assert_eq!([m.is, m.js, m.drain_area, m.source_area], [0.; 4]);
}

// Ground the gate and bulk and keep the channel off in both orientations.
// The drain and source have separate forward-biased resistive load lines.
fn fixture(kind: &str, geometry: &str, parameters: &str) -> String {
    let rail = if kind == "NMOS" { -0.55 } else { 0.55 };
    format!(
        "Vrail rail 0 {rail}
Rd rail d 1k
Rs rail s 2k
M1 d 0 s 0 CH M=2.5 {geometry}
.MODEL CH {kind}(LEVEL=1 VTO=2 TNOM=27 {parameters})"
    )
}

fn forward_voltage(temperature: f64, nominal_fa: f64, resistance: f64) -> f64 {
    let vt = |t: f64| 1.380_649e-23 * t / 1.602_176_634e-19;
    let gap = |t: f64| 1.16 - 7.02e-4 * t * t / (1108. + t);
    let t = temperature + 273.15;
    let ratio = (gap(300.15) / vt(300.15) - gap(t) / vt(t)).exp();
    let saturation = nominal_fa * 1e-15 * 2.5 * ratio;
    // Bisect the intersection of the resistor and Shockley currents.
    let (mut low, mut high) = (0., 0.55);
    for _ in 0..60 {
        let v = f64::midpoint(low, high);
        if saturation * (v / vt(t)).exp_m1() > (0.55 - v) / resistance {
            high = v;
        } else {
            low = v;
        }
    }
    low
}

fn check_voltages(circuit: &Circuit, row: &[f64], temperature: f64, saturation_fa: [f64; 2]) {
    let voltage = |node| row[circuit.get_node_index(node).unwrap() - 1];
    for ((pin, r), current) in [("d", 1e3), ("s", 2e3)].into_iter().zip(saturation_fa) {
        let expected = voltage("rail").signum() * forward_voltage(temperature, current, r);
        let actual = voltage(pin);
        assert!(
            (actual - expected).abs() < 1e-8,
            "V({pin}) at {temperature} °C with {current} fA: {actual} vs {expected}"
        );
    }
}

#[test]
fn density_requires_both_positive_areas_and_falls_back_to_is_for_both_pins() {
    for kind in ["NMOS", "PMOS"] {
        for (geometry, parameters, expected) in [
            ("AD=2p AS=5p", "IS=13f JS=20m", [40., 100.]),
            ("AD=2p AS=5p", "IS=0 JS=20m", [40., 100.]),
            ("AD=2p AS=5p", "IS=13f JS=0", [13.; 2]),
            ("AD=2p", "IS=13f JS=20m", [13.; 2]),
            ("AS=5p", "IS=13f JS=20m", [13.; 2]),
            ("AD=0 AS=5p", "IS=0 JS=20m", [0.; 2]),
            ("AD=2p AS=5p", "", [0.; 2]),
        ] {
            let circuit = parse_netlist(&fixture(kind, geometry, parameters)).unwrap();
            let bias = DCAnalysis::new().run(&circuit).unwrap();
            check_voltages(&circuit, bias.as_slice(), 27., expected);
        }
    }
}

#[test]
fn each_current_and_area_can_reselect_the_active_law_during_a_parameter_sweep() {
    // Expected per-device saturation currents in fA at k = 0, 2, 3.
    for (geometry, parameters, currents) in [
        (
            "AD=2p AS=0",
            "IS={k*13f} JS=20m",
            [[0.; 2], [26.; 2], [39.; 2]],
        ),
        (
            "AD=2p AS=5p",
            "IS=13f JS={k*20m}",
            [[13.; 2], [80., 200.], [120., 300.]],
        ),
        (
            "AD={k*2p} AS=5p",
            "IS=13f JS=20m",
            [[13.; 2], [80., 100.], [120., 100.]],
        ),
        (
            "AD=2p AS={k*5p}",
            "IS=13f JS=20m",
            [[13.; 2], [40., 200.], [40., 300.]],
        ),
    ] {
        // Explicit CBD/CBS override CJ, but must leave both areas live for JS.
        let model = format!("{parameters} CBD=0 CBS=0 CJ=1m");
        let deck = format!(
            ".PARAM k=1\n{}\n.STEP PARAM k LIST 0 2 3",
            fixture("NMOS", geometry, &model)
        );
        let mut run = session(&deck);
        let RunOutput::ParameterSweep { result, .. } = run.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep");
        };
        assert_eq!(result.step_values, [0., 2., 3.]);
        assert_eq!(result.node_voltages.len(), 3);
        for (row, expected) in result.node_voltages.iter().zip(currents) {
            check_voltages(run.circuit(), row.as_slice(), 27., expected);
        }
    }
}

#[test]
fn replay_and_late_errors_preserve_nominal_temperature_and_per_device_parameters() {
    let drive = fixture("PMOS", "AD=2p AS=5p", "IS=13f JS={k * 20m}");
    let deck = format!(".PARAM k=1\n.TEMP {{27 + k * 10}}\n{drive}\n.STEP PARAM k LIST 2 0 3");
    for tail in ["", " -1"] {
        let mut run = session(&format!("{deck}{tail}"));
        for _ in 0..2 {
            let report = run.run(AnalysisRequest::Infer);
            if tail.is_empty() {
                let RunOutput::ParameterSweep { result, .. } = report.unwrap() else {
                    panic!("expected a temperature-dependent parameter sweep");
                };
                let expected = [(47., [80., 200.]), (27., [13.; 2]), (57., [120., 300.])];
                assert_eq!(result.node_voltages.len(), expected.len());
                for (row, (temp, currents)) in result.node_voltages.iter().zip(expected) {
                    check_voltages(run.circuit(), row.as_slice(), temp, currents);
                }
            } else {
                let error = report.unwrap_err();
                assert!(error.to_string().contains("M1"), "{error}");
            }
            let circuit = run.circuit();
            let m = model(circuit, "M1");
            assert_eq!(circuit.ambient_temperature_c(), Some(37.));
            assert_eq!((m.temperature_c, m.tnom), (37., 27.));
            assert_eq!((m.is, m.js), (13e-15, 0.02));
            let bias = DCAnalysis::new().run(circuit).unwrap();
            check_voltages(circuit, bias.as_slice(), 37., [40., 100.]);
        }
    }
}

#[test]
fn invalid_is_or_js_is_rejected_even_when_the_other_parameter_would_be_used() {
    for (key, geometry) in [("IS", "AD=2p AS=5p"), ("JS", "AD=0 AS=5p")] {
        let deck = fixture("NMOS", geometry, "IS=13f JS=20m");
        let mut document = parse_netlist_document(&deck).unwrap();
        for bad in [-1e-14, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            document.models[0].parameters.insert(key.into(), bad);
            let Err(error) = assemble_document_with_source_fallback(&document) else {
                panic!("accepted {key}={bad}");
            };
            assert!(error.to_string().contains("M1"), "{key}: {error}");
        }
    }
    for (geometry, parameters) in [
        ("", "IS=-1f"),
        ("AD=2 AS=1", "JS=-1"),
        ("", "IS=1e308"),
        ("AD=2 AS=1", "JS=1e308"),
        ("AD=1 AS=1e-200", "JS=1e-200"),
    ] {
        let deck = fixture("NMOS", geometry, parameters);
        assert!(parse_netlist(&deck).is_err(), "{deck}");
    }
}
