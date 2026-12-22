use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::write_transient_probe_csv,
    parser::parse_prepared_netlist,
};
use std::{
    io::{self, Write},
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
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn retained_samples_match_full_trajectory_and_signed_current_balance() {
    for suffix in ["", " UIC", " 3n 0.5n", " 3n 0.5n UIC"] {
        let deck =
            format!("Vin In 0 1\nR1 In Out 1k\nLcoil Out 0 1m IC=0.25m\n.TRAN 2n 6n{suffix}");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let mut bytes = Vec::new();
        write_transient_probe_csv(
            &mut bytes,
            &session,
            &["V(OUT)", "I(vin)", "i(Lcoil)", "V(out,In)", "V(0)"],
        )
        .unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient");
        };
        let mut lines = std::str::from_utf8(&bytes).unwrap().lines();
        assert_eq!(
            lines.next(),
            Some("Time (s),V(OUT) (V),I(vin) (A),i(Lcoil) (A),\"V(out,In) (V)\",V(0) (V)")
        );
        for (&time, nodes) in result.time_points.iter().zip(result.voltages) {
            let row: Vec<f64> = lines
                .next()
                .unwrap()
                .split(',')
                .map(|x| x.parse().unwrap())
                .collect();
            let [t, out, supply, coil, drop, ground] = row[..] else {
                panic!("wrong column count")
            };
            assert_eq!(
                [t, out, drop, ground],
                [time, nodes[1], nodes[1] - nodes[0], 0.]
            );
            let resistor = (nodes[0] - out) / 1000.;
            assert!((supply + resistor + 1e-12 * nodes[0]).abs() < 1e-14);
            assert!((coil - resistor + 1e-12 * out).abs() < 1e-14);
            if t == 0. && suffix.contains("UIC") {
                assert_eq!(coil, 0.25e-3);
            }
        }
        assert!(lines.next().is_none());
    }
}

#[test]
fn cli_and_session_preserve_hierarchical_names_column_order_and_precision() {
    let deck = ".subckt cell in\nVsense in tap 0\nR1 tap 0 2k\n.ends\nXstage out cell\nV1 out 0 2\n.tran 1u 1u";
    let expressions = ["V(xstage.Tap)", "I(Xstage.Vsense)", "V(0,out)"];
    let mut bytes = Vec::new();
    let session = SimulationSession::from_netlist(deck).unwrap();
    write_transient_probe_csv(&mut bytes, &session, &expressions).unwrap();
    let mut args = vec!["--strict", "--workers", "2"];
    for expr in expressions {
        args.extend(["--tran-probe", expr]);
    }
    let output = cli(&args, deck);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout, bytes);
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text.lines().next(),
        Some("Time (s),V(xstage.Tap) (V),I(Xstage.Vsense) (A),\"V(0,out) (V)\"")
    );
    assert_eq!(text.lines().count(), 3);
    assert!(text.ends_with(",-2e0\n"));
}

#[test]
fn malformed_or_mixed_requests_fail_before_the_header() {
    let deck = "V1 out 0 2\nR1 out 0 1k\n.TRAN 1n 2n";
    for args in [
        vec!["--tran-probe"],
        vec!["--tran-probe", ""],
        vec!["--tran-probe=V(out)"],
        vec!["--tran-probe", "--strict"],
        vec!["--tran-probe", "V(out)", "--ac-probe", "V(out)"],
        vec!["--ac-probe", "V(out)", "--tran-probe", "V(out)"],
    ] {
        // Usage errors can exit before the parent has written to stdin.
        let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
            .args(args)
            .arg("-")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(!output.stderr.is_empty());
        assert!(output.stdout.is_empty());
    }
    for expr in [
        "out",
        "VM(out)",
        "IR(V1)",
        "V(missing)",
        "I(R1)",
        "I(V1,out)",
        "V(,out)",
        "v ( OUT )",
        "V(\nout)",
    ] {
        let output = cli(&["--tran-probe", "V(out)", "--tran-probe", expr], deck);
        assert_eq!(output.status.code(), Some(1), "{expr}: {output:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    for spec in [
        ".op",
        ".ac lin 2 1 10",
        ".tran 1u 1m\n.tran 1u 2m",
        ".tran 1u 1m\n.meas tran peak MAX V(out)",
        ".tran 1u 1m\n.four 1k V(out)",
        ".tran 1u 1m\n.control\nrun\n.endc",
    ] {
        let session = SimulationSession::from_netlist(&format!("V1 out 0 1\n{spec}")).unwrap();
        let mut bytes = Vec::new();
        let error = write_transient_probe_csv(&mut bytes, &session, &["V(out)"]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(bytes.is_empty());
    }
}

const OVERFLOW: &str = "V1 a 0 PWL(0 0 1 1e308)\nV2 b 0 PWL(0 0 1 -1e308)\n.tran 1 1";

#[test]
fn invalid_differential_read_leaves_only_complete_earlier_rows() {
    // Each voltage is finite. Their difference overflows in the last column.
    let args = ["--tran-probe", "V(a)", "--tran-probe", "V(a,b)"];
    let late = cli(&args, OVERFLOW);
    assert_eq!(late.status.code(), Some(1));
    assert!(String::from_utf8(late.stderr).unwrap().contains("sample 1"));
    assert_eq!(
        late.stdout,
        b"Time (s),V(a) (V),\"V(a,b) (V)\"\n0e0,0e0,0e0\n"
    );
    let first = cli(&args, "V1 a 0 1e308\nV2 b 0 -1e308\n.tran 1 1");
    assert_eq!(first.status.code(), Some(1));
    assert!(first.stdout.is_empty());
}

#[test]
fn late_solver_failure_keeps_the_window_prefix() {
    let deck = "B1 out 0 V={1/(2-TIME)}\nR1 out 0 1k\n.tran 1 2 1 1";
    let output = cli(&["--tran-probe", "V(out)"], deck);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr).unwrap().contains("B1"));
    let csv = String::from_utf8(output.stdout).unwrap();
    assert!(csv.starts_with("Time (s),V(out) (V)\n1e0,"));
    assert!(csv.ends_with('\n'));
    for line in csv.lines().skip(1) {
        let (time, volts) = line.split_once(',').unwrap();
        assert!((1.0..2.0).contains(&time.parse::<f64>().unwrap()));
        assert!(volts.parse::<f64>().unwrap().is_finite());
    }
    assert!(cli(&[], deck).stdout.is_empty());
}

#[test]
fn writer_error_stops_before_a_later_bad_sample() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            panic!("cannot flush failed writer")
        }
    }
    let session = SimulationSession::from_netlist(OVERFLOW).unwrap();
    let err = write_transient_probe_csv(&mut Closed, &session, &["V(a,b)"]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    assert!(write_transient_probe_csv(&mut Closed, &session, &[]).is_err());
}
