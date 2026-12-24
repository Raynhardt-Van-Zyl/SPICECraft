use spice_core::{
    engine::{
        AnalysisRequest, RunOutput, SimulationSession, TransientMeasurementKind,
        TransientMeasurementRequest,
    },
    SpicError,
};
use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn cli(args: &[&str], deck: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command can refuse its options before it reads the deck.
    let _ = child.stdin.take().unwrap().write_all(deck.as_bytes());
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A buck converter from 12 V with a duty of one half. The whole 1.5 ms of
/// issue 149 need about 126,000 steps, so these tests stop after 30 µs.
const BUCK: &str = "Vs vdd 0 12\nVg g 0 PULSE(0 5 0 10n 10n 5u 10u)\nS1 vdd sw g 0 SW1\n\
    .model SW1 SW(RON=.05 ROFF=1meg VT=2.5)\nD1 0 sw DF\n.model DF D(IS=1n RS=.05)\n\
    L1 sw out 100u\nC1 out 0 10u\nR1 out 0 10\n.tran 100n 30u\n";

#[test]
fn a_converter_finishes_with_a_higher_limit() {
    let options = ["--tran-max-steps", "2000", "--tran-probe", "V(out)"];
    let stopped = cli(&options, BUCK);
    assert!(!stopped.status.success());
    let error = text(&stopped.stderr);
    for part in ["2000 step limit", "Shorten the run", "--tran-max-steps"] {
        assert!(error.contains(part), "{error}");
    }

    let whole = cli(&["--tran-probe", "V(out)"], BUCK);
    assert!(whole.status.success(), "{}", text(&whole.stderr));
    let options = ["--tran-max-steps", "200000", "--tran-probe", "V(out)"];
    let raised = cli(&options, BUCK);
    // A limit that is not reached changes nothing.
    assert_eq!(raised.stdout, whole.stdout);
    let csv = text(&raised.stdout);
    assert!(csv.lines().last().unwrap().starts_with("3e-5,"), "{csv}");
    // A stopped run prints the steps up to the limit and no more.
    let partial = text(&stopped.stdout);
    assert_eq!(partial.lines().count(), 2 + 2000);
    assert!(csv.starts_with(&partial));
}

const RC: &str = "V1 in 0 PULSE(0 1 0 1u 1u 20u 50u)\nR1 in out 1k\nC1 out 0 1n\n";

#[test]
fn every_transient_request_of_a_session_uses_the_limit() {
    let mut session = SimulationSession::from_netlist(&format!("{RC}.tran 1u 200u\n")).unwrap();
    assert_eq!(session.transient_max_steps(), 100_000);
    assert!(session.set_transient_max_steps(Some(0)).is_err());
    assert_eq!(session.transient_max_steps(), 100_000);

    let steps = |session: &mut SimulationSession| {
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a transient result");
        };
        result.time_points.len() - 1
    };
    let count = steps(&mut session);
    // The limit is the number of accepted steps, no more and no less.
    session.set_transient_max_steps(Some(count)).unwrap();
    assert_eq!(steps(&mut session), count);
    session.set_transient_max_steps(Some(count - 1)).unwrap();
    let is_limit = |error: SpicError| error.to_string().contains("step limit");
    let error = session.run(AnalysisRequest::Infer).unwrap_err();
    assert!(error.to_string().contains("set_transient_max_steps"));
    assert!(is_limit(error));

    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let visit = session.visit_transient(request, |_| Ok(std::ops::ControlFlow::Continue(())));
    assert!(is_limit(visit.unwrap_err()));
    let fourier = AnalysisRequest::Fourier {
        node: "out".into(),
        time_step: 1e-6,
        stop_time: 200e-6,
        fundamental_frequency: 20e3,
        num_harmonics: 3,
        window_type: spice_core::analysis::WindowType::None,
    };
    let measurements = AnalysisRequest::TransientMeasurements {
        time_step: 1e-6,
        stop_time: 200e-6,
        measurements: vec![TransientMeasurementRequest {
            name: "peak".into(),
            kind: TransientMeasurementKind::Max,
            node: "out".into(),
        }],
    };
    for request in [fourier, measurements] {
        session.set_transient_max_steps(Some(20)).unwrap();
        assert!(is_limit(session.run(request.clone()).unwrap_err()));
        session.set_transient_max_steps(None).unwrap();
        session.run(request).unwrap();
    }
    assert_eq!(steps(&mut session), count);
}

#[test]
fn source_events_follow_the_limit() {
    // Each source needs more steps than a small limit from the start. The
    // message names the source, so that the user finds it.
    let corners: String = (0..150).map(|i| format!(" {i}u {}", i % 2)).collect();
    let pwl = format!("PWL({corners})");
    let sources = [
        ("PULSE(0 1 0 .1u .1u .3u 1u)", "pulse V1 exceeds"),
        ("SIN(0 1 1meg)", "sine V1 cannot be resolved"),
        (&pwl, "breakpoints exceed"),
    ];
    for (source, message) in sources {
        // Save only the end of the run.
        let deck = format!("V1 in 0 {source}\nR1 in 0 1k\n.tran 1u 125u 124u\n");
        let output = cli(&["--tran-max-steps", "120"], &deck);
        assert!(!output.status.success());
        let error = text(&output.stderr);
        assert!(error.contains(message), "{error}");
        assert!(error.contains("120 step limit. Shorten the run"), "{error}");
        assert!(output.stdout.is_empty());
        for limit in ["150000", &usize::MAX.to_string()] {
            let output = cli(&["--tran-max-steps", limit], &deck);
            assert!(output.status.success(), "{}", text(&output.stderr));
        }
    }
}

#[test]
fn the_option_accepts_reports_and_refuses_wrong_values() {
    let tran = format!("{RC}.tran 1u 200u\n");
    let measured = format!("{tran}.meas tran peak MAX V(out)\n");
    let spectrum = format!("{tran}.four 20k V(out)\n");
    for deck in [&measured, &spectrum] {
        assert!(cli(&["--tran-max-steps", "50000"], deck).status.success());
        let output = cli(&["--tran-max-steps", "10"], deck);
        assert!(text(&output.stderr).contains("10 step limit"));
    }
    let flag = "--tran-max-steps";
    let startup = format!("{RC}.tran 1u 200u UIC\n");
    let output = cli(&[flag, "50000"], &startup);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let trials = [
        flag,
        "5",
        "--monte-carlo",
        "out",
        "--runs",
        "3",
        "--seed",
        "1",
        "--tolerance",
        ".1",
    ];
    for (args, message) in [
        (&[flag, "0"][..], "positive integer"),
        (&[flag, "-5"], "positive integer"),
        (&[flag, "1e6"], "positive integer"),
        (&[flag, "+5"], "positive integer"),
        (&[flag, ""], "positive integer"),
        (&[flag, "5", flag, "6"], "duplicate"),
        (&[flag, "5", "--ac-probe", "V(out)"], "cannot be combined"),
        (&trials, "--tran-max-steps cannot be combined"),
    ] {
        let output = cli(args, &tran);
        assert!(!output.status.success());
        let error = text(&output.stderr);
        assert!(error.contains(message), "{args:?}: {error}");
    }
    // An option without its value is not the name of a deck.
    let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg(flag)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let output = cli(&[flag, "5"], &format!("{RC}.op\n"));
    assert!(text(&output.stderr).contains("requires a .TRAN analysis"));
}
