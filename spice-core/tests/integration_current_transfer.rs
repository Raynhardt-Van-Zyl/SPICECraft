use spice_core::{
    analysis::{DCAnalysis, TFResult, TransferFunctionAnalysis},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, parse_netlist_full, parse_prepared_netlist},
};
use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn cli(deck: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn close(actual: f64, expected: f64) {
    // Allow for the 1 pS shunt at every non-ground node.
    assert!(
        (actual - expected).abs() < 1e-15 + 1e-8 * expected.abs(),
        "{actual} vs {expected}"
    );
}

fn transfer(session: &mut SimulationSession, request: AnalysisRequest) -> TFResult {
    let RunOutput::TransferFunction { result } = session.run(request).unwrap() else {
        panic!("expected a transfer function");
    };
    result
}

fn check_deck(deck: &str, input: &str, output: &str, expected: [f64; 3]) {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for mut session in [
        SimulationSession::from_document(prepared.document()).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(deck).unwrap()).unwrap(),
    ] {
        let result = transfer(&mut session, AnalysisRequest::Infer);
        assert_eq!(result.input_source, input);
        assert_eq!(result.output_node, output);
        close(result.gain, expected[0]);
        close(result.input_impedance, expected[1]);
        close(result.output_impedance, expected[2]);
    }
    let output_csv = cli(deck);
    assert!(
        output_csv.status.success(),
        "{}",
        String::from_utf8_lossy(&output_csv.stderr)
    );
    assert!(output_csv.stderr.is_empty());
    let csv = String::from_utf8(output_csv.stdout).unwrap();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("Input source,Output node,Gain,Input impedance (ohm),Output impedance (ohm)")
    );
    let mut row = lines.next().unwrap().split(',');
    assert_eq!(row.next(), Some(input));
    assert_eq!(row.next(), Some(output));
    for value in expected {
        close(row.next().unwrap().parse().unwrap(), value);
    }
    assert_eq!(row.next(), None);
    assert_eq!(lines.next(), None);
}

#[test]
fn voltage_drive_and_sensor_polarities_independently_reverse_the_transconductance() {
    // The 0.4 V offset affects the DC bias only. For a unit drive the
    // midpoint voltage is 6/11 V, so the 3 kΩ arm carries 1/5500 A.
    for (drive, input_sign) in [("in 0", 1.), ("0 in", -1.)] {
        for (probe, output_sign) in [("load 0", 1.), ("0 load", -1.)] {
            let deck = format!(
                "Vdrive {drive} 5
Rtop in mid 1k
Rshunt mid 0 2k
Rfeed mid load 3k
Vsense {probe} .4
.tf i( vSeNsE ) Vdrive"
            );
            // Rin = 1k + (2k || 3k), Rout = 3k + (1k || 2k).
            check_deck(
                &deck,
                "Vdrive",
                "I(Vsense)",
                [input_sign * output_sign / 5500., 2200., 11000. / 3.],
            );
        }
    }
}

#[test]
fn current_division_into_a_floating_voltage_monitor_has_signed_current_gain() {
    for (drive, sign) in [("0 in", 1.), ("in 0", -1.)] {
        let deck = format!(
            "Idrive {drive} 3m
Rshunt in 0 1k
Rfeed in a 1k
Vsense a b 0
Rload b 0 2k
.TF I(Vsense) Idrive"
        );
        // The 3 kΩ arm receives a quarter of Idrive. Opening the input
        // leaves all three resistors in series around the sensing port.
        check_deck(&deck, "Idrive", "I(Vsense)", [sign * 0.25, 750., 4000.]);
    }
}

#[test]
fn nested_paths_disambiguate_identically_named_local_sources() {
    let deck = "Xleft net cell
Xright other cell
.SUBCKT cell out
Vdrive in 0 5
Rin in out 2k
Xmonitor out load
.ENDS
.SUBCKT load pin
Rload pin c 1k
Vsense c 0 0
.ENDS
.TF I(xLEFT.xMONITOR.vsense) Xleft.Vdrive";
    check_deck(
        deck,
        "Xleft.Vdrive",
        "I(Xleft.Xmonitor.Vsense)",
        [1. / 3000., 3000., 3000.],
    );
    // Moving only the monitor to the unexcited copy must give zero gain.
    check_deck(
        &deck.replace("xLEFT.xMONITOR", "xRIGHT.xMONITOR"),
        "Xleft.Vdrive",
        "I(Xright.Xmonitor.Vsense)",
        [0., 3000., 3000.],
    );
}

#[test]
fn the_driving_source_can_also_be_the_monitor_including_for_an_active_load() {
    for (extra, conductance) in [("", 1e-3), ("Gneg in 0 in 0 -2m", -1e-3)] {
        let deck = format!("Vin in 0 2\nRload in 0 1k\n{extra}\n.TF I(Vin) Vin");
        // A positive source current flows into its positive pin, opposite
        // the load current. Preserve the sign of a negative port resistance.
        check_deck(
            &deck,
            "Vin",
            "I(Vin)",
            [-conductance, 1. / conductance, 1. / conductance],
        );
    }
}

#[test]
fn explicit_request_keeps_the_nonlinear_operating_point_for_both_port_tests() {
    let mut session = SimulationSession::from_netlist(
        "Vin in 0 1\nR1 in d 1k\nD1 d a DM\nVsense a 0 0\n.MODEL DM D(IS=1e-14)\n.OP",
    )
    .unwrap();
    let dc = DCAnalysis::new();
    let before = dc.run(session.circuit()).unwrap();
    let d = session.circuit().get_node_index("d").unwrap() - 1;
    let vt = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
    let rd = vt / (1e-14 * (before[d] / vt).exp());
    let result = transfer(
        &mut session,
        AnalysisRequest::CurrentTransfer {
            input_source: "vin".into(),
            output_source: "VSENSE".into(),
        },
    );
    assert_eq!(result.output_node, "I(Vsense)");
    close(result.gain, 1. / (1000. + rd));
    close(result.input_impedance, 1000. + rd);
    close(result.output_impedance, 1000. + rd);
    assert_eq!(dc.run(session.circuit()).unwrap(), before);
}

#[test]
fn invalid_current_probes_and_drives_fail_without_a_partial_report() {
    let circuit = "Vin in 0 2
R1 in out 1k
Vsense out 0 0
Iload in 0 1m
L1 flux 0 1m
Ecopy e 0 in 0 2
Bcopy b 0 V={V(in)}";
    for (probe, drive) in [
        ("missing", "Vin"),
        ("R1", "Vin"),
        ("Iload", "Vin"),
        ("L1", "Vin"),
        ("Ecopy", "Vin"),
        ("Bcopy", "Vin"),
        ("Vsense", "R1"),
        ("Vsense", "Ecopy"),
        ("Vsense", "missing"),
    ] {
        let deck = format!("{circuit}\n.TF I({probe}) {drive}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{deck}");
        assert!(
            session.run(AnalysisRequest::OperatingPoint).is_ok(),
            "{deck}"
        );
        let failure = cli(&deck);
        assert!(!failure.status.success(), "{deck}");
        assert!(failure.stdout.is_empty(), "{deck}");
        assert!(!failure.stderr.is_empty(), "{deck}");
    }
}

#[test]
fn case_insensitive_duplicate_source_names_cannot_select_an_arbitrary_branch() {
    for extra in ["vsENSE b 0 0", "iDRIVE in 0 2m"] {
        let circuit = parse_netlist(&format!(
            "Idrive 0 in 1m\nR1 in a 1k\nVsense a 0 0\n{extra}"
        ))
        .unwrap();
        let error = TransferFunctionAnalysis::new()
            .run_current(&circuit, "Idrive", "Vsense")
            .unwrap_err();
        assert!(
            error.to_string().to_ascii_lowercase().contains("ambiguous"),
            "{error}"
        );
    }
}

#[test]
fn current_feedback_remains_active_during_the_output_resistance_test() {
    // Gdrive supplies I to each load and 0.5 I to Ffeedback. Driving
    // Vsense instead gives Vtest = −I (Rload + 1.5 Rout).
    check_deck(
        include_str!("../examples/current_transfer.cir"),
        "Vin",
        "I(Vsense)",
        [0.8e-3, 1.0 / (1e-4 + 1e-12), 2500.0],
    );
}
