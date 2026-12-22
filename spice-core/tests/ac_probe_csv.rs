use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::write_ac_probe_csv,
    parser::parse_prepared_netlist,
};
use std::{
    io::{self, Write},
    process::{Command, Output, Stdio},
};

const DECK: &str = "Vin In 0 AC 1\nR1 In Out 1k\nC1 Out 0 1u\n.AC DEC 3 10 1k";

fn run(args: &[&str], deck: &str) -> Output {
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
fn selected_columns_reproduce_phasors_and_signed_currents_in_order() {
    let prepared = parse_prepared_netlist(DECK).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected AC results");
    };
    let probes = [
        "V(OUT)",
        "VP(out)",
        "VR(in,out)",
        "VI(out)",
        "VDB(out)",
        "IR(Vin)",
        "II(vin)",
        "I(vin)",
        "IDB(vin)",
        "IP(vin)",
    ];
    let mut serial = Vec::new();
    write_ac_probe_csv(&mut serial, &session, &probes).unwrap();
    let mut args = vec!["--strict", "--workers", "4"];
    for probe in probes {
        args.extend(["--ac-probe", probe]);
    }
    let output = run(&args, DECK);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    assert_eq!(serial, output.stdout);
    let mut lines = std::str::from_utf8(&serial).unwrap().lines();
    assert_eq!(lines.next(), Some("Frequency (Hz),V(OUT) (V),VP(out) (rad),\"VR(in,out) (V)\",VI(out) (V),VDB(out) (dBV),IR(Vin) (A),II(vin) (A),I(vin) (A),IDB(vin) (dB re 1 A),IP(vin) (rad)"));
    for point in results {
        let values: Vec<f64> = lines
            .next()
            .unwrap()
            .split(',')
            .map(|v| v.parse().unwrap())
            .collect();
        let v = point.voltages[1];
        let i = point.branch_currents["vin"];
        assert_eq!(
            values[..5],
            [
                point.frequency,
                v.norm(),
                v.arg(),
                (point.voltages[0] - v).re,
                v.im
            ]
        );
        assert!((values[5] - 20. * v.norm().log10()).abs() < 1e-12);
        assert_eq!(values[6..9], [i.re, i.im, i.norm()]);
        assert!((values[9] - 20. * i.norm().log10()).abs() < 1e-12);
        assert_eq!(values[10], i.arg());
        let x = point.omega * 1e-3;
        assert!((values[1] - 1. / x.hypot(1.)).abs() < 2e-9);
        assert!((values[2] + x.atan()).abs() < 2e-9);
        assert!(values[6] < 0.);
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn bad_options_probes_and_ambiguous_decks_never_write_headers() {
    for args in [
        vec!["--ac-probe"],
        vec!["--ac-probe", ""],
        vec!["--ac-probe=V(out)"],
        vec!["--ac-probe", "--strict"],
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
    for name in [
        "V(missing)",
        "IR(R1)",
        "VP(0)",
        "I()",
        "V(in,,out)",
        "out",
        "V(OUT)",
        "VF(in)",
        "V(\nin)",
    ] {
        let output = run(&["--ac-probe", "V(out)", "--ac-probe", name], DECK);
        assert_eq!(output.status.code(), Some(1), "{name} {output:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    for spec in [
        ".op",
        ".ac lin 2 1 10\n.meas ac peak max v(out)",
        ".ac lin 2 1 10\n.ac lin 2 2 20",
        ".tran 1u 1m",
    ] {
        let output = run(&["--ac-probe", "V(out)"], &format!("V1 out 0 AC 1\n{spec}"));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr)
            .unwrap()
            .contains("one .AC sweep"));
    }
}

#[test]
fn late_solver_failure_emits_only_the_valid_prefix() {
    let deck = "V1 n 0 AC 1\nR1 n 0 1k\nC1 x 0 1e306\n.AC DEC 1 1 1k";
    for workers in ["1", "4"] {
        let output = run(&["--ac-probe", "V(n)", "--workers", workers], deck);
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8(output.stderr).unwrap().contains("100 Hz"));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "Frequency (Hz),V(n) (V)\n1e0,1e0\n1e1,1e0\n"
        );
    }
    assert!(run(&[], deck).stdout.is_empty());
}

#[test]
fn preserves_write_error_and_stops_before_later_numerical_error() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            panic!("cannot flush failed writer")
        }
    }
    let session =
        SimulationSession::from_netlist("V1 n 0 AC 1\nR1 n 0 1k\nC1 x 0 1e306\n.AC DEC 1 1 1k")
            .unwrap();
    let err = write_ac_probe_csv(&mut Closed, &session, &["V(n)"]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    let mut empty = Vec::new();
    assert!(write_ac_probe_csv(&mut empty, &session, &[]).is_err());
    assert!(empty.is_empty());
}
