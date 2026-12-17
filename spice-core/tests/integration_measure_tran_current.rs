use spice_core::{
    analysis::{measure::AnalysisKind, MeasureEvaluator, Measurement},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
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

fn prepared(deck: &str) -> SimulationSession {
    let input = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(input).unwrap()
}

fn check_report(deck: &str, expected: &[(&str, f64)]) {
    let mut session = prepared(deck);
    let RunOutput::Measurements { analysis, results } = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{deck}\n{error}"))
    else {
        panic!("expected a transient measurement report");
    };
    assert_eq!(analysis, AnalysisKind::Tran);
    assert_eq!(results.len(), expected.len());
    let output = cli(deck);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let csv = String::from_utf8(output.stdout).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("Name,Value"));
    for (result, &(name, value)) in results.iter().zip(expected) {
        let (label, field) = lines.next().unwrap().split_once(',').unwrap();
        assert_eq!(label, name);
        assert_eq!(result.name, name);
        for actual in [result.value, field.parse::<f64>().unwrap()] {
            assert!(
                (actual - value).abs() < 1e-15 + 1e-9 * value.abs(),
                "{name}: {actual} vs {value}"
            );
        }
    }
    assert_eq!(lines.next(), None);
}

const RAMP: &str = "Iwave 0 port PWL(0 -2m 8u 6m)
Vsense one port 0
Vcondition one two 0
Vtrigger two three 0
Vtarget 0 three 0
Vmarker marker 0 PWL(0 0 8u 8)
Vref ref 0 1
Valias Vsense 0 7
.TRAN 1.5u 8u 1.25u 400n
";

#[test]
fn reversed_sensor_statistics_use_signed_current_over_the_saved_interval() {
    // With time in µs the sensor current in mA is 2 - t. The saved
    // window starts at 1.25 µs, and a node named Vsense is unrelated.
    // On [1.5,6.5] the endpoints are +0.5 and -4.5 mA.
    check_report(
        &format!(
            "{RAMP}\
.measure tran first FIND i ( vSeNsE ) AT=1.25u
.MEAS TRAN node FIND V(Vsense) AT=1.25u
.MEAS TRAN highest MAX I(Vsense)
.MEAS TRAN lowest MIN I(Vsense)
.MEAS TRAN span PP I(Vsense)
.MEAS TRAN peakTime MAX_AT I(Vsense)
.MEAS TRAN mean AVG I(Vsense) FROM=1.5u TO=6.5u
.MEAS TRAN rmsVal RMS I(Vsense) FROM=1.5u TO=6.5u
.MEAS TRAN area INTEG I(Vsense) FROM=1.5u TO=6.5u
.MEAS TRAN duration PARAM='area / mean'
"
        ),
        &[
            ("first", 0.75e-3),
            ("node", 7.),
            ("highest", 0.75e-3),
            ("lowest", -6e-3),
            ("span", 6.75e-3),
            ("peakTime", 1.25e-6),
            ("mean", -2e-3),
            ("rmsVal", 1e-3 * (18.25_f64 / 3.).sqrt()),
            ("area", -10e-9),
            ("duration", 5e-6),
        ],
    );
}

#[test]
fn mixed_current_and_voltage_events_interpolate_on_the_same_trace() {
    // The three series sensors used only in WHEN, TRIG and TARG still
    // need their own traces. Vcondition and Vtrigger point opposite to
    // Vsense. Vtarget points the same way. V(marker,ref) = t - 1 V.
    check_report(
        &format!(
            "{RAMP}\
.MEAS TRAN falling WHEN I(Vsense)=-1.25m FALL=1
.MEAS TRAN volts FIND V(marker,ref) WHEN I(Vcondition)=2.125m RISE=LAST
.MEAS TRAN amps FIND I(vsense) WHEN V(marker,ref)=4.25 RISE=1
.MEAS TRAN lag TRIG I(Vtrigger) VAL=1m RISE=1 TARG V(marker,ref) VAL=5 RISE=1
.MEAS TRAN lead TRIG V(marker,ref) VAL=5 RISE=1 TARG I(Vtarget) VAL=.25m FALL=1
"
        ),
        &[
            ("falling", 3.25e-6),
            ("volts", 3.125),
            ("amps", -3.25e-3),
            ("lag", 3e-6),
            ("lead", -4.25e-6),
        ],
    );
}

#[test]
fn inductor_bias_and_first_euler_step_honor_uic_and_the_maximum_step() {
    let load = 1e-3 + 1e-12; // Includes the 1 pS node shunt.
    for (ic, startup, initial) in [
        ("IC=-2m", "", load),
        ("IC=-2m", "UIC", -2e-3),
        ("", "UIC", 0.),
    ] {
        // TMAX selects h = 250 ns even though TSTEP = 1 µs. A 1 mH
        // inductor contributes L/h = 4 kΩ on the initial Euler step.
        let first = (1. + 4000. * initial) / (4000. + 1. / load);
        check_report(
            &format!(
                "Vdrive in 0 1
L1 in out 1m {ic}
Rload out 0 1k
.TRAN 1u 2u 0 250n {startup}
.MEAS TRAN bias FIND I(l1) AT=0
.MEAS TRAN source FIND I(Vdrive) AT=0
.MEAS TRAN midway FIND I(L1) AT=125n
.MEAS TRAN first FIND I(L1) AT=250n
.MEAS TRAN voltage FIND V(out) AT=250n
"
            ),
            &[
                ("bias", initial),
                ("source", -initial - 1e-12),
                ("midway", (initial + first) / 2.),
                ("first", first),
                ("voltage", first / load),
            ],
        );
    }
}

#[test]
fn missing_currents_and_discarded_times_do_not_publish_partial_reports() {
    for bad in [
        "MAX I(missing)",
        "FIND I(marker) AT=2u",
        "FIND V(marker) WHEN I(Iwave)=1m",
        "TRIG AT=0 TARG I(missing) VAL=0 RISE=1",
        "FIND I(Vsense) AT=1u",
    ] {
        let deck = format!("{RAMP}.MEAS TRAN ok MAX V(marker)\n.MEAS TRAN bad {bad}\n");
        let mut session = prepared(&deck);
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{bad}");
        let plot = AnalysisRequest::infer_from_specs(session.analyses());
        assert!(matches!(
            session.run(plot).unwrap(),
            RunOutput::Transient { .. }
        ));
        let output = cli(&deck);
        assert!(!output.status.success(), "{bad}");
        assert!(output.stdout.is_empty(), "{bad}");
        assert!(!output.stderr.is_empty(), "{bad}");
    }
}

#[test]
fn a_voltage_only_trace_cannot_substitute_a_same_named_node_for_a_branch() {
    let mut session = prepared(RAMP);
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient plot");
    };
    let mut evaluator = MeasureEvaluator::new();
    evaluator
        .add_measurement(Measurement::from_directive(".MEAS TRAN node MAX V(Vsense)").unwrap());
    evaluator
        .evaluate_transient_with_circuit(session.circuit(), &result)
        .unwrap();
    assert_eq!(evaluator.get_result("node"), Some(7.));
    evaluator
        .add_measurement(Measurement::from_directive(".MEAS TRAN sensor MAX I(Vsense)").unwrap());
    assert!(evaluator
        .evaluate_transient_with_circuit(session.circuit(), &result)
        .is_err());
    assert!(evaluator.results.is_empty());
}
