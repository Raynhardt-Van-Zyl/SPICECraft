use spice_core::{
    analysis::{measure::AnalysisKind, MeasureType},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist_document, parse_netlist_full, parse_prepared_netlist},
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

fn close(name: &str, actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-15 + 1e-10 * expected.abs(),
        "{name}: {actual} vs {expected}"
    );
}

fn check_results(session: &mut SimulationSession, kind: AnalysisKind, expected: &[(&str, f64)]) {
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a measurement report");
    };
    assert_eq!(analysis, kind);
    assert_eq!(results.len(), expected.len());
    assert!(matches!(
        results.last().unwrap().measure_type,
        MeasureType::Param
    ));
    for (result, &(name, value)) in results.iter().zip(expected) {
        assert_eq!(result.name, name);
        close(name, result.value, value);
    }
}

fn check_deck(deck: &str, kind: AnalysisKind, expected: &[(&str, f64)]) {
    let prepared = parse_prepared_netlist(deck).unwrap();
    for mut session in [
        SimulationSession::from_document(prepared.document()).unwrap(),
        SimulationSession::from_prepared(prepared.clone()).unwrap(),
        SimulationSession::from_prepared(prepared.without_source_text()).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(deck).unwrap()).unwrap(),
    ] {
        check_results(&mut session, kind, expected);
        // Explicitly selecting the plot still returns the original samples.
        let plot = AnalysisRequest::infer_from_specs(session.analyses());
        assert!(matches!(
            (kind, session.run(plot).unwrap()),
            (AnalysisKind::Ac, RunOutput::Ac { .. })
                | (AnalysisKind::Dc, RunOutput::DcSweep { .. })
                | (AnalysisKind::Tran, RunOutput::Transient { .. })
        ));
    }

    let output = cli(deck);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let csv = String::from_utf8(output.stdout).unwrap();
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("Name,Value"));
    for &(name, expected) in expected {
        let (label, value) = rows.next().unwrap().split_once(',').unwrap();
        assert_eq!(label, name);
        close(label, value.parse().unwrap(), expected);
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn transient_crossings_feed_a_chain_of_derived_slew_measurements() {
    check_deck(
        ".PARAM base=2 Gain={base + 1}
V1 in 0 PWL(0 0 2m 4)
.TRAN 125u 2m
.MEAS TRAN tLow WHEN V(in)=1 RISE=1
.MEASURE TRAN tHigh WHEN V(in)=3 RISE=1
.meas tran Width pArAm = 'THIGH - tlow' ; seconds
.MEAS TRAN Slew PARAM={2 / wIdTh}
.MEAS TRAN Scaled PARAM = sLeW * gAiN / 1k
.END",
        AnalysisKind::Tran,
        &[
            ("tLow", 0.5e-3),
            ("tHigh", 1.5e-3),
            ("Width", 1e-3),
            ("Slew", 2000.),
            ("Scaled", 6.),
        ],
    );
}

#[test]
fn ac_measurements_combine_real_and_imaginary_parts_of_the_same_phasor() {
    // V(a,b) is 3 - 4j at every frequency, including between samples.
    check_deck(
        ".PARAM NormRef=2
Va a 0 AC 3
Vb b 0 AC 4 90
.AC LIN 3 1k 3k
.MEAS AC RePart FIND VR(a,b) AT=2k
.MEAS AC ImPart FIND VI(a,b) AT=1.5k
.MEAS AC Length PARAM='sqrt(REPART * RePart + impart * ImPart)'
.MEAS AC Ratio PARAM=Length / normref",
        AnalysisKind::Ac,
        &[
            ("RePart", 3.),
            ("ImPart", -4.),
            ("Length", 5.),
            ("Ratio", 2.5),
        ],
    );
}

#[test]
fn dc_measurements_resolve_globals_and_previous_scalars_in_declaration_order() {
    check_deck(
        ".PARAM units=1k resistance={2 * units}
V1 in 0 7
.DC V1 2 -2 -1
.MEAS DC High MAX V(in)
.MEAS DC Low MIN V(in)
.MEAS DC Span PARAM = high - LOW
.MEAS DC Amps PARAM={SPAN / resistance}
.MEAS DC MilliAmps PARAM='max(amps, 500u) * UNITS'",
        AnalysisKind::Dc,
        &[
            ("High", 2.),
            ("Low", -2.),
            ("Span", 4.),
            ("Amps", 0.002),
            ("MilliAmps", 2.),
        ],
    );
}

#[test]
fn previous_results_shadow_typed_globals_only_for_the_rest_of_the_current_report() {
    let mut document = parse_netlist_document(
        ".PARAM scale=7
V1 in 0 0
.DC V1 0 2 1
.MEAS DC Before PARAM=scale + 1
.MEAS DC sCaLe MAX V(in)
.MEAS DC After PARAM={before + SCALE}",
    )
    .unwrap();
    document.source_text.clear();
    document.parameters.scalars.insert("SCALE".into(), 12.);
    let mut session = SimulationSession::from_document(&document).unwrap();
    for _ in 0..2 {
        check_results(
            &mut session,
            AnalysisKind::Dc,
            &[("Before", 13.), ("sCaLe", 2.), ("After", 15.)],
        );
        assert_eq!(session.circuit().parameters()["SCALE"], 12.);
    }
}

#[test]
fn source_fallback_retains_globals_for_a_session_built_from_the_assembled_circuit() {
    // The model-less diode selects the legacy flat assembler.
    let source = NetlistDocument::new(
        ".PARAM divisor=4
V1 in 0 0
Dlegacy 0 in
.DC V1 0 2 1
.MEAS DC Peak MAX V(in)
.MEAS DC Ratio PARAM={peak / DIVISOR}",
    );
    let assembled = assemble_document_with_source_fallback(&source).unwrap();
    let mut session = SimulationSession::new(assembled.circuit, assembled.analyses);
    check_results(
        &mut session,
        AnalysisKind::Dc,
        &[("Peak", 2.), ("Ratio", 0.5)],
    );
}

#[test]
fn invalid_derived_measurements_publish_no_partial_csv_and_allow_an_explicit_sweep() {
    for (line, diagnostic) in [
        (".MEAS DC bad PARAM={Peak + }", ".MEAS"),
        (".MEAS DC bad PARAM={Peak + V(in)}", "PARAM"),
        (".MEAS DC bad PARAM='Peak + missing'", "MISSING"),
        (
            ".MEAS DC bad PARAM=Future\n.MEAS DC Future PARAM=1",
            "FUTURE",
        ),
        (".MEAS DC bad PARAM={Peak / (Peak - peak)}", "PARAM"),
        (".MEAS DC pEAK PARAM=1", "DUPLICATE"),
        (".MEAS DC a1 PARAM=1\n.MEAS DC A1 PARAM=2", "DUPLICATE"),
        (".MEAS AC bad PARAM=Peak", "DOES NOT MATCH"),
    ] {
        let deck = format!("V1 in 0 7\n.DC V1 0 2 1\n.MEAS DC Peak MAX V(in)\n{line}\n");
        let output = cli(&deck);
        assert!(!output.status.success(), "{line}");
        assert!(output.stdout.is_empty(), "{line}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.to_ascii_uppercase().contains(diagnostic),
            "{line}: {stderr}"
        );

        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err();
        assert!(
            error.to_string().to_ascii_uppercase().contains(diagnostic),
            "{line}: {error}"
        );
        let RunOutput::DcSweep { result, .. } = session
            .run(AnalysisRequest::DcSweepStep {
                source: "V1".into(),
                start: -1.,
                stop: 1.,
                step: 1.,
            })
            .unwrap()
        else {
            panic!("expected a raw DC sweep");
        };
        assert_eq!(result.source_values, [-1., 0., 1.]);
    }
}
