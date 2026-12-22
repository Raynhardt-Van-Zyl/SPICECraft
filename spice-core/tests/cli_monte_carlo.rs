use spice_core::{
    analysis::MonteCarloAnalysis, engine::SimulationSession, export::write_seeded_trials_csv,
};
use std::{
    io::{self, Write},
    process::{Command, Output, Stdio},
};

const STUDY: &[&str] = &[
    "--monte-carlo",
    "out",
    "--tolerance",
    "0.05",
    "--runs",
    "32",
    "--seed",
    "18446744073709551615",
];
const DECK: &str = include_str!("../../workflows/divider_yield/divider.cir");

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
fn ordered_rows_preserve_seed_voltage_bits_and_inclusive_yield() {
    let mut session = SimulationSession::from_netlist(DECK).unwrap();
    let study = MonteCarloAnalysis::new().with_runs(32).with_tolerance(0.05);
    let expected = session
        .run_seeded_monte_carlo(&study, "out", None, u64::MAX)
        .unwrap();
    let limit = expected.voltages[0];
    let argument = format!("{limit:e}");
    let mut serial = Vec::new();
    for workers in ["1", "2", "4"] {
        let args = [
            &["--upper-limit", &argument, "--workers", workers][..],
            STUDY,
            &["--strict"],
        ]
        .concat();
        let output = cli(&args, DECK);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty());
        if workers == "1" {
            serial = output.stdout;
        } else {
            assert_eq!(output.stdout, serial);
        }
    }
    let mut rows = std::str::from_utf8(&serial).unwrap().lines();
    assert_eq!(
        rows.next(),
        Some("Trial,Seed,Tolerance,V(out) (V),Upper limit (V),Pass")
    );
    for (trial, voltage) in expected.voltages.into_iter().enumerate() {
        let row = rows.next().unwrap();
        assert_eq!(
            row,
            format!(
                "{trial},{},5e-2,{voltage:e},{limit:e},{}",
                u64::MAX,
                u8::from(voltage <= limit)
            )
        );
    }
    assert!(rows.next().is_none());
}

#[test]
fn signed_voltage_and_optional_limit_work_without_a_directive() {
    let mut args = STUDY.to_vec();
    args[3] = "0";
    args[5] = "1";
    args[7] = "0";
    let output = cli(&args, "V1 0 out 2");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout,
        b"Trial,Seed,Tolerance,V(out) (V)\n0,0,0e0,-2e0\n"
    );
    args.extend(["--upper-limit", "-2"]);
    let output = cli(&args, "V1 0 out 2");
    assert!(output.stdout.ends_with(b"0,0,0e0,-2e0,-2e0,1\n"));
}

#[test]
fn usage_errors_do_not_open_an_input_or_emit_csv() {
    let reject = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
            .args(args)
            .arg("does-not-exist.cir")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?} {output:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    };
    for option in STUDY.as_chunks::<2>().0 {
        reject(option);
        reject(&[STUDY, option].concat());
    }
    for extra in [
        &["--ac-probe", "V(out)"][..],
        &["--tran-probe", "I(V1)"],
        &["--upper-limit", "inf"],
        &["--upper-limit", "1", "--upper-limit", "2"],
    ] {
        reject(&[STUDY, extra].concat());
    }
    for (index, value) in [
        (1, ""),
        (3, "-0.5"),
        (3, "NaN"),
        (3, "1e999"),
        (3, "5%"),
        (5, "0"),
        (5, "5.0"),
        (5, "1000001"),
        (7, "-1"),
        (7, "18446744073709551616"),
    ] {
        let mut args = STUDY.to_vec();
        args[index] = value;
        reject(&args);
    }
}

#[test]
fn incompatible_decks_and_failed_draws_emit_no_prefix() {
    for deck in [
        "V1 n 0 1",
        "V1 out 0 1\n.op\n.op",
        "V1 out 0 1\n.ac lin 3 1 10",
        "V1 out 0 1\n.tran 1u 1m",
        "V1 out 0 1\n.op\n.meas tran hi max V(out)",
        "V1 out 0 1\n.control\nrun\n.endc",
        "V1 out 0 1\nV2 out 0 2",
    ] {
        let output = cli(STUDY, deck);
        assert_eq!(output.status.code(), Some(1), "{deck} {output:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    // Trial 0 succeeds. Trial 1 draws a negative Rdown.
    let mut args = STUDY.to_vec();
    args[3] = "2";
    args[7] = "26";
    args.extend(["--workers", "4"]);
    let output = cli(&args, DECK);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr).unwrap().contains("Rdown"));
}

#[test]
fn csv_quotes_node_names_and_validates_all_rows_before_writing() {
    let mut session = SimulationSession::from_netlist(DECK).unwrap();
    let mut result = session
        .run_seeded_monte_carlo(&MonteCarloAnalysis::new().with_runs(3), "out", None, 0)
        .unwrap();
    result.summary.output_name = "stage,\"x\"".into();
    let mut bytes = Vec::new();
    write_seeded_trials_csv(&mut bytes, &result).unwrap();
    assert!(bytes.starts_with(b"Trial,Seed,Tolerance,\"V(stage,\"\"x\"\") (V)\"\n"));
    bytes.clear();
    result.voltages[2] = f64::NAN;
    assert_eq!(
        write_seeded_trials_csv(&mut bytes, &result)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
    assert!(bytes.is_empty());
    result.voltages.pop();
    assert!(write_seeded_trials_csv(&mut bytes, &result).is_err());
    assert!(bytes.is_empty());
}
