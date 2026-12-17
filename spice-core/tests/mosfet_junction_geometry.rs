use spice_core::{
    circuit::{elements::Mosfet, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn session(deck: &str) -> SimulationSession {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

fn junctions(circuit: &Circuit, name: &str) -> [f64; 5] {
    let m = &circuit
        .elements()
        .iter()
        .find(|device| device.get_name() == name)
        .and_then(|device| device.as_any().downcast_ref::<Mosfet>())
        .unwrap_or_else(|| panic!("missing MOSFET {name}"))
        .model;
    [m.cbd, m.cbs, m.cbd_sidewall, m.cbs_sidewall, m.mjsw]
}

fn check_femtofarads(circuit: &Circuit, name: &str, caps: [f64; 4], mjsw: f64) {
    let actual = junctions(circuit, name);
    for (value, expected) in actual.iter().zip(caps) {
        assert!(
            (value * 1e15 - expected).abs() < 1e-12,
            "{name}: {actual:?}"
        );
    }
    assert_eq!(actual[4], mjsw);
}

#[test]
fn nested_devices_share_densities_but_keep_individual_bottom_and_sidewall_capacitances() {
    let deck = "X1 d g s b pair
.SUBCKT pair d g s b
M1 d g s b pch AD=2p AS=5p PD=3u PS=7u M=4
X2 d g s b single
.ENDS
.SUBCKT single d g s b
M2 d g s b PCH AS={x * 3p} PD='x * 4u' M=.5
.ENDS
.PARAM x=2
.MODEL Pch PMOS(LEVEL=1 cj={x * 1m} Cjsw='x * 500p'
+ MJ=.25 Mjsw={1 - 1 / (x + 2)})";
    let run = session(deck);
    // CJ = 2 mF/m² and CJSW = 1 nF/m. All four fields are per device.
    check_femtofarads(run.circuit(), "X1.M1", [4., 10., 3., 7.], 0.75);
    check_femtofarads(run.circuit(), "X1.X2.M2", [0., 12., 8., 0.], 0.75);
}

#[test]
fn explicit_bottom_caps_override_only_their_own_area_including_explicit_zero() {
    for (absolute, drain, source) in [
        ("", 4., 10.),
        ("CBD=0", 0., 10.),
        ("CBS=0", 4., 0.),
        ("CBD=11f", 11., 10.),
        ("CBS=13f", 4., 13.),
        ("CBD=0 CBS=13f", 0., 13.),
    ] {
        let deck = format!(
            "M1 d g s b NM AD=2p AS=5p PD=3u PS=7u\n\
             .MODEL NM NMOS({absolute} CJ=2m CJSW=1n MJ=.25)"
        );
        let typed = parse_netlist(&deck).unwrap();
        let document = NetlistDocument::new(format!("{deck}\nDlegacy d 0"));
        let legacy = assemble_document_with_source_fallback(&document).unwrap();
        for circuit in [&typed, &legacy.circuit] {
            check_femtofarads(circuit, "M1", [drain, source, 3., 7.], 0.5);
        }
    }
    // A disabled bottom capacitance must not evaluate an overflowing product.
    let circuit = parse_netlist("M1 d g s b NM AD=2\n.MODEL NM NMOS(CJ=1e308 CBD=0)").unwrap();
    assert_eq!(junctions(&circuit, "M1"), [0., 0., 0., 0., 0.5]);
}

#[test]
fn densities_and_sidewall_grading_are_validated_even_without_instance_geometry() {
    let deck = "Mbad d g s b NM\n.MODEL NM NMOS(LEVEL=1)";
    let mut typed = parse_netlist_document(deck).unwrap();
    for key in ["CJ", "CJSW", "MJSW"] {
        for value in [-1e-12, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            typed.models[0].parameters.insert(key.into(), value);
            let Err(error) = assemble_document_with_source_fallback(&typed) else {
                panic!("accepted {key}={value}");
            };
            assert!(error.to_string().contains("Mbad"), "{key}: {error}");
        }
        typed.models[0].parameters.remove(key);
    }
    for bad in ["CJ=-1p", "CJSW=-1p", "MJSW=-.1", "MJSW=1.01"] {
        let deck = format!("Mbad d g s b PM\n.MODEL PM PMOS({bad})");
        assert!(parse_netlist(&deck).is_err(), "{deck}");
    }
}

#[test]
fn each_nonzero_product_must_survive_geometry_and_multiplier_scaling() {
    for (extent, density) in [("AD", "CJ"), ("AS", "CJ"), ("PD", "CJSW"), ("PS", "CJSW")] {
        for (size, coefficient, multiplier) in [
            ("2", "1e308", "1"),
            ("1e-200", "1e-200", "1"),
            ("1", "1e308", "2"),
            ("1", "1e-200", "1e-200"),
        ] {
            let deck = format!(
                "Mbad d g s b NM {extent}={size} M={multiplier}\n.MODEL NM NMOS({density}={coefficient})"
            );
            assert!(parse_netlist(&deck).is_err(), "{deck}");
        }
    }
}

#[test]
fn zero_bias_sum_must_be_finite_on_each_physical_terminal() {
    for (bottom, same, opposite) in [("CBD", "PD", "PS"), ("CBS", "PS", "PD")] {
        // Both terms are finite after scaling by M. Their sum would overflow
        // only when they belong to the same terminal.
        for (cap, multiplier) in [("1e308", 1), ("5e307", 2)] {
            let deck = |perimeter| {
                format!(
                "M1 d g s b NM {perimeter}=1 M={multiplier}\n.MODEL NM NMOS({bottom}={cap} CJSW={cap})"
            )
            };
            assert!(parse_netlist(&deck(same)).is_err(), "{}", deck(same));
            assert!(parse_netlist(&deck(opposite)).is_ok(), "{}", deck(opposite));
        }
    }
}

fn sweep_deck(geometry: &str, model: &str) -> String {
    format!(
        ".PARAM k=.5 ratio={{k}}
Vdd rail 0 6
Vg gate 0 2
Rload rail out 1k
M1 out gate 0 0 NM W=1u L=1u M=2 {geometry}
.MODEL NM NMOS(VTO=1 KP=400u {model})
.STEP PARAM k LIST 0 1"
    )
}

#[test]
fn only_an_area_density_overridden_on_both_sides_loses_its_sweep_dependency() {
    let deck = sweep_deck("AD=2p AS=3p", "CJ=ratio CBD=0 CBS=2p");
    let error = session(&deck).run(AnalysisRequest::Infer).unwrap_err();
    assert!(error.to_string().contains("not used"), "{error}");
}

#[test]
fn model_and_instance_sweeps_recompute_junctions_and_preserve_nominal_bias_on_failure() {
    // A finite late value overflows the product only if the trial geometry or
    // coefficient is actually used. MJSW instead crosses its upper limit.
    for (geometry, model, bad) in [
        ("AD=ratio", "CJ=2", "1e308"),
        ("AS=ratio", "CJ=2", "1e308"),
        ("PD=ratio", "CJSW=2", "1e308"),
        ("PS=ratio", "CJSW=2", "1e308"),
        ("AD=2 AS=3", "CJ=ratio CBD=0", "1e308"),
        ("AD=2 AS=3", "CJ=ratio CBS=1p", "1e308"),
        ("PD=2 PS=3", "CJSW=ratio", "1e308"),
        ("PD=2 PS=3", "CJSW=1p MJSW=ratio", "1.01"),
        ("AD=2 AS=3", "CJ=1p CBD=ratio", "1e308"),
        ("AD=2 AS=3", "CJ=1p CBS=ratio", "1e308"),
    ] {
        let deck = sweep_deck(geometry, model);
        let mut valid = session(&deck);
        let nominal = junctions(valid.circuit(), "M1");
        let RunOutput::ParameterSweep { nodes, result, .. } = valid
            .run(AnalysisRequest::Infer)
            .unwrap_or_else(|error| panic!("{deck}\n{error}"))
        else {
            panic!("expected a parameter sweep");
        };
        // The capacitors carry no DC current. With 1 V overdrive, the two
        // parallel unit channels draw 400 µA through the 1 kΩ load.
        let out = nodes.iter().position(|name| name == "out").unwrap();
        assert_eq!(result.step_values, [0., 1.]);
        assert_eq!(result.node_voltages.len(), 2);
        for row in result.node_voltages {
            assert!((row[out] - 5.6).abs() < 1e-8, "{deck}: {row:?}");
        }
        let mut failed = session(&format!("{deck} {bad}"));
        let error = failed.run(AnalysisRequest::Infer).unwrap_err();
        assert!(error.to_string().contains("M1"), "{deck}\n{error}");
        assert_eq!(junctions(failed.circuit(), "M1"), nominal);
        let RunOutput::OperatingPoint { voltages, .. } =
            failed.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected nominal bias");
        };
        assert!((voltages[out] - 5.6).abs() < 1e-8);
    }
}
