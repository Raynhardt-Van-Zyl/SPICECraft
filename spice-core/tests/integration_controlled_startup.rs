use spice_core::{
    analysis::TransientResult,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    SpicError,
};

const GATE: &str = "J1 0 g 0 FET\n.MODEL FET NJF(IS=0 CGS=10p)\n";

// Each ideal drive imposes 1 V on the gate. Vsense carries 1 mA toward ground.
const DRIVES: [(&str, &str); 4] = [
    ("Edrive", "Edrive g 0 ctrl 0 1\nVctrl ctrl 0 1\n"),
    (
        "Hdrive",
        "Hdrive g 0 vSense 1k\nVsense sense 0 0\nIin 0 sense 1m\n",
    ),
    ("Bdrive", "Bdrive g 0 V={2*V(ctrl)-1}\nVctrl ctrl 0 1\n"),
    (
        "Bcopy",
        "Bcopy g 0 V={1k*I(Vsense)}\nVsense sense 0 0\nIin 0 sense 1m\n",
    ),
];

fn simulate(deck: &str) -> (SimulationSession, TransientResult) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Transient { result, .. } = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{deck}\n{error}"))
    else {
        panic!("expected a transient")
    };
    assert_eq!(result.time_points.first(), Some(&0.));
    assert!(result.time_points.len() > 1);
    assert_eq!(result.num_nodes(), session.circuit().node_count() - 1);
    (session, result)
}

#[test]
fn ideal_drives_override_implicit_junction_voltages_and_seed_charge_without_an_impulse() {
    for (name, driver) in DRIVES {
        for ic in ["", ".IC V(g)=0.25\n"] {
            // The drive supplies 1 mA to Rload. A wrongly initialized gate
            // charge would produce a spurious first-step current in Hwatch.
            let deck = format!(
                "{GATE}Hwatch monitor 0 {name} -1k\nRload g 0 1k\n{driver}{ic}\
                 .TRAN 0.1n 1n 0 0.1n UIC\n"
            );
            let (session, trace) = simulate(&deck);
            for node in ["g", "monitor"] {
                let index = session.circuit().get_node_index(node).unwrap();
                for (t, v) in trace.node_voltage(index) {
                    assert!((v - 1.).abs() < 1e-7, "{name} {ic} V({node})={v} at {t} s");
                }
            }
        }
    }
}

#[test]
fn matching_node_or_capacitor_constraints_keep_the_ideal_drive_equation() {
    for (name, driver) in DRIVES {
        for (storage, uic) in [
            // Ordinary startup uses the node card and ignores device IC.
            ("C1 g 0 5p IC=0\n.IC V(g)=1", ""),
            ("C1 0 g 5p\n.IC V(g)=1", "UIC"),
            ("C1 0 g 5p IC=-1\n.IC V(g)=0.25", "UIC"),
        ] {
            let deck = format!("{GATE}{storage}\n{driver}.TRAN 0.1n 1n 0 0.1n {uic}\n");
            let (session, trace) = simulate(&deck);
            let gate = session.circuit().get_node_index("g").unwrap();
            for (t, actual) in trace.node_voltage(gate) {
                assert!(
                    (actual - 1.).abs() < 1e-9,
                    "{name} {storage}: {actual} V at {t} s"
                );
            }
        }
    }
}

#[test]
fn conflicting_explicit_constraints_name_the_node_or_capacitor_and_leave_dc_usable() {
    for (name, driver) in DRIVES {
        for (storage, uic, directive, offending) in [
            (".IC V(g)=0.25", "", ".IC", "'g'"),
            ("Cbad g 0 5p IC=0\n.IC V(g)=1", "UIC", "UIC", "Cbad"),
            ("Cbad 0 g 5p\n.IC V(g)=0.25", "UIC", "UIC", "Cbad"),
        ] {
            let deck = format!("{driver}{GATE}{storage}\n.TRAN 0.1n 1n 0 0.1n {uic}\n");
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let error = session.run(AnalysisRequest::Infer).unwrap_err();
            assert!(
                matches!(error, SpicError::Analysis(ref message)
                    if message.contains(directive) && message.contains(offending)),
                "{name} {storage}: {error}"
            );
            let gate = session.circuit().get_node_index("g").unwrap() - 1;
            let RunOutput::OperatingPoint { voltages, .. } =
                session.run(AnalysisRequest::OperatingPoint).unwrap()
            else {
                panic!("expected a DC operating point")
            };
            assert!((voltages[gate] - 1.).abs() < 1e-9);
        }
    }
}

#[test]
fn a_floating_chain_of_controlled_voltages_releases_the_initial_constraints() {
    // With ctrl=c, e=0.25+2c, h=e-1, g=h-c-0.25. The initial capacitor
    // spans two ideal output branches. Their signed sum changes after t=0.
    for uic in ["", "UIC"] {
        let deck = format!(
            "{GATE}C1 g e 5p IC=-1.75\nBdrive g h V={{-V(ctrl)-0.25}}\n\
             Hshift h e Vsense -1k\nEshift e base ctrl 0 2\nVbase base 0 .25\n\
             Vctrl ctrl 0 PWL(0 .5 10n .55)\nVsense sense 0 0\nIin 0 sense 1m\n\
             .IC V(g)=-0.5 V(e)=1.25\n.TRAN 0.5n 10n 0 0.5n {uic}\n"
        );
        let (session, trace) = simulate(&deck);
        assert_eq!(trace.time_points.last(), Some(&10e-9));
        for (node, intercept, change) in [("e", 1.25, 0.1), ("h", 0.25, 0.1), ("g", -0.5, 0.05)] {
            let index = session.circuit().get_node_index(node).unwrap();
            for (t, actual) in trace.node_voltage(index) {
                let expected = intercept + change * t / 10e-9;
                assert!(
                    (actual - expected).abs() < 1e-8,
                    "{node} at {t} s: {actual} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn oppositely_oriented_transresistances_can_cancel_in_a_series_path() {
    // V(x)-V(rail) and V(x)-V(drive) are both -1k*I(Vsense).
    // The load sets a nonzero sense current, but the net drop is zero.
    for second in [
        "Hsecond x drive Vsense -1k",
        "Bsecond x drive V={-1k*I(Vsense)}",
    ] {
        let deck = format!(
            "Vrail rail 0 1\nVsense drive g 0\nHfirst x rail Vsense -1k\n{second}\n\
             Rload g 0 1k\n{GATE}.TRAN .1n 1n 0 .1n UIC\n"
        );
        let (session, trace) = simulate(&deck);
        for (node, expected) in [("g", 1.), ("x", 0.)] {
            let index = session.circuit().get_node_index(node).unwrap();
            for (t, actual) in trace.node_voltage(index) {
                assert!(
                    (actual - expected).abs() < 1e-8,
                    "{second} {node} at {t} s: {actual}"
                );
            }
        }
    }
}

#[test]
fn parallel_ideal_drive_clamps_a_resistive_behavioral_output_in_either_order() {
    let resistive = "Bres g 0 V={V(ctrl)+1k*I(Bres)}";
    let ideal = "Hdrive g 0 Vsense 1k";
    for (first, second) in [(resistive, ideal), (ideal, resistive)] {
        // Hdrive fixes V(g)=1 V regardless of the 1 mA supplied by Bres.
        let deck = format!(
            "{first}\n{second}\nVsense sense 0 0\nIin 0 sense 1m\nVctrl ctrl 0 2\n\
             {GATE}.TRAN .1n 1n 0 .1n UIC\n"
        );
        let (session, trace) = simulate(&deck);
        let gate = session.circuit().get_node_index("g").unwrap();
        for (t, actual) in trace.node_voltage(gate) {
            assert!((actual - 1.).abs() < 1e-9, "{first} at {t} s: {actual}");
        }
    }
}

#[test]
fn two_port_gyrator_accepts_both_capacitor_voltages_beside_an_ideal_clamp() {
    // Each port senses only the opposite branch. The two initial voltages
    // jointly determine both currents even though neither port senses itself.
    let gyrator = "B1 p 0 V={1k*I(B2)}\nB2 n 0 V={-1k*I(B1)}\n\
                   C1 p 0 1n IC=1\nC2 n 0 1n IC=0\n";
    let clamp = format!("{GATE}Edrive g 0 ctrl 0 1\nVctrl ctrl 0 1\n");
    for circuit in [
        gyrator.to_string(),
        format!("{clamp}{gyrator}"),
        format!("{gyrator}{clamp}"),
    ] {
        for (ic, uic) in [("", "UIC"), (".IC V(p)=1 V(n)=0\n", "")] {
            let deck = format!("{circuit}{ic}.TRAN 1n 100n 0 1n {uic}\n");
            let (session, trace) = simulate(&deck);
            assert_eq!(trace.time_points.last(), Some(&100e-9));
            let index = |node| session.circuit().get_node_index(node).unwrap() - 1;
            let (p, n) = (index("p"), index("n"));
            let clamp_node = (circuit != gyrator).then(|| index("g"));
            // KCL gives dVp/dt = Vn/RC and dVn/dt = -Vp/RC, RC = 1 µs.
            for (&t, v) in trace.time_points.iter().zip(&trace.voltages) {
                let angle = t / 1e-6;
                // The first implicit Euler step has O((dt/RC)^2) error.
                let tolerance = if t == 0. { 1e-9 } else { 1e-6 };
                assert!(
                    (v[p] - angle.cos()).abs() < tolerance,
                    "{deck}\nVp={} at {t} s",
                    v[p]
                );
                assert!(
                    (v[n] + angle.sin()).abs() < tolerance,
                    "{deck}\nVn={} at {t} s",
                    v[n]
                );
                if let Some(g) = clamp_node {
                    assert!((v[g] - 1.).abs() < 1e-9, "{deck}\nVg={} at {t} s", v[g]);
                }
            }
        }
    }
}

fn check_charging(driver: &str, storage: &str, uic: &str) {
    let deck = format!("{driver}\n{storage}\n.IC V(g)=.25\n.TRAN 2n 1u 0 2n {uic}\n");
    let (session, trace) = simulate(&deck);
    let gate = session.circuit().get_node_index("g").unwrap();
    assert_eq!(trace.time_points.last(), Some(&1e-6));
    for (t, actual) in trace.node_voltage(gate) {
        // The source has finite resistance and charges the storage with
        // a 1 µs time constant. Include the first Euler step at dt/RC=0.002.
        let expected = 1. - 0.75 * (-t / 1e-6).exp();
        assert!(
            (actual - expected).abs() < 4e-6,
            "{deck}\n{t} s: {actual} vs {expected}"
        );
    }
}

#[test]
fn time_only_behavioral_voltage_keeps_its_series_resistance_at_startup() {
    // The scalar behavioral voltage has 1 µΩ in series with 1 F.
    for uic in ["", "UIC"] {
        check_charging("Bdrive g 0 V={1+0*TIME}", "C1 g 0 1 IC=.25", uic);
    }
}

#[test]
fn current_feedback_can_give_a_live_voltage_branch_finite_output_resistance() {
    // Each driver implements a 1 V source with 1 kΩ series resistance.
    // I(Bdrive) flows into the source. I(Vsense) flows toward the capacitor.
    for driver in [
        "Bdrive g 0 V={V(ctrl)+1k*I(Bdrive)}\nVctrl ctrl 0 1",
        "Vin src 0 1\nVsense drive g 0\nHres drive src Vsense -1k",
        "Vin src 0 1\nVsense drive g 0\nHfirst x src Vsense -2k\nHsecond x drive Vsense -1k",
    ] {
        check_charging(driver, "C1 g 0 1n IC=.25", "");
        check_charging(driver, "C1 g 0 1n IC=.25", "UIC");
        // A reverse-biased constant junction capacitance also retains .IC.
        check_charging(driver, "D1 0 g DM\n.MODEL DM D(IS=1e-18 CJO=1n M=0)", "UIC");
    }
}
