use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn run(args: &[&str], deck: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_spicecraft"));
    command.args(args);
    let Some(deck) = deck else {
        return command.output().unwrap();
    };
    let mut child = command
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

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

fn failure(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    String::from_utf8(output.stderr).unwrap()
}

fn compare(deck: &str) -> String {
    let serial = success(run(&["-"], Some(deck)));
    let parallel = success(run(&["--workers", "3", "-"], Some(deck)));
    assert_eq!(parallel, serial, "{deck}");
    serial
}

#[test]
fn help_describes_opt_in_and_version_stays_standalone() {
    let help = success(run(&["--help"], None));
    assert_eq!(help, success(run(&["-h"], None)));
    for part in [
        "[--workers N]",
        "default 1",
        "256",
        ".AC",
        ".STEP PARAM",
        "serially",
    ] {
        assert!(help.contains(part), "{help}");
    }
    assert_eq!(
        success(run(&["--version"], None)),
        format!("spicecraft {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn worker_option_requires_one_count_before_one_input() {
    for args in [
        &[][..],
        &["--workers"],
        &["--workers", "-"],
        &["--workers", "2"],
        &["--workers=2"],
        &["--workers=2", "-"],
        &["--worker", "2", "-"],
        &["-", "--workers", "2"],
        &["--workers", "2", "--workers", "3", "-"],
        &["--workers", "2", "--help"],
        &["--workers", "2", "--version"],
        &["--workers", "2", "-", "extra"],
    ] {
        assert!(
            failure(run(args, None), 2).contains("--workers"),
            "{args:?}"
        );
    }
}

#[test]
fn decimal_bounds_are_checked_before_opening_files_or_allocating_workers() {
    let path = "--missing-workers-input.cir";
    for n in [
        "0",
        "257",
        "-1",
        "+2",
        "2.0",
        "1e1",
        "0x02",
        "",
        " 3",
        "2 ",
        "４",
        "18446744073709551616",
    ] {
        let error = failure(run(&["--workers", n, path], None), 2);
        assert!(
            error.contains("--workers") && error.contains("256"),
            "{n}: {error}"
        );
    }
    // A missing file exercises the upper limit without starting 256 threads.
    let missing = failure(run(&[path], None), 1);
    assert!(missing.contains(path));
    for n in ["1", "0002", "256"] {
        assert_eq!(failure(run(&["--workers", n, path], None), 1), missing);
    }
}

#[test]
fn file_and_stdin_preserve_per_decade_and_fixed_count_ac_grids() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/rc_lowpass.cir");
    let serial = success(run(&[path], None));
    assert_eq!(serial.lines().count(), 22);
    for n in ["1", "03"] {
        assert_eq!(success(run(&["--workers", n, path], None)), serial);
    }
    let csv = compare("V1 in 0 AC 1\nR1 in out 1k\nC1 out 0 1u\n.AC LIN 17 0 2k\n");
    let frequencies: Vec<f64> = csv
        .lines()
        .skip(1)
        .map(|row| row.split_once(',').unwrap().0.parse().unwrap())
        .collect();
    assert_eq!(
        frequencies,
        (0..=16).map(|i| (125 * i) as f64).collect::<Vec<_>>()
    );
}

#[test]
fn ac_measurements_see_the_complete_ordered_trace() {
    let report = compare(
        "V1 in 0 AC 1
R1 in out 1k
C1 out 0 1u
.AC DEC 8 10 1k
.MEAS AC corner WHEN VM(out)=0.7071067811865476 FALL=1
.MEAS AC phase FIND VP(out) WHEN VM(out)=0.7071067811865476 FALL=1",
    );
    let mut rows = report.lines();
    assert_eq!(rows.next(), Some("Name,Value"));
    let corner: f64 = rows
        .next()
        .unwrap()
        .strip_prefix("corner,")
        .unwrap()
        .parse()
        .unwrap();
    assert!((corner - 159.155).abs() < 2.);
    assert!(rows.next().unwrap().starts_with("phase,"));
    assert_eq!(rows.next(), None);
}

#[test]
fn parameter_sweep_preserves_repeated_and_out_of_order_trials() {
    let csv = compare(
        ".PARAM RVAL=1k\nI1 0 out 1m\nR1 out 0 {RVAL}\n.STEP PARAM RVAL LIST 2k 470 1k 2k\n",
    );
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("Parameter (RVAL),out"));
    for resistance in [2000., 470., 1000., 2000.] {
        let (trial, voltage) = rows.next().unwrap().split_once(',').unwrap();
        assert_eq!(trial.parse::<f64>().unwrap(), resistance);
        assert!((voltage.parse::<f64>().unwrap() - resistance * 1e-3).abs() < 1e-8);
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn analyses_without_parallel_sweeps_still_accept_workers() {
    for analysis in [
        ".OP",
        ".DC V1 1 0 -0.25",
        ".TRAN 1u 3u",
        ".STEP TEMP 10 30 10",
    ] {
        let csv = compare(&format!("V1 in 0 1\nR1 in 0 1k\n{analysis}\n"));
        assert!(csv.lines().count() >= 2);
    }
}

#[test]
fn late_row_and_measurement_failures_leave_stdout_empty() {
    for (deck, location) in [
        (".PARAM trim=1 gain={1 / (2 - trim)}\nV1 out 0 DC {gain}\nR1 out 0 1k\n.STEP PARAM trim LIST -1 1.5 0 2\n", "TRIM=2"),
        ("V1 out 0 AC 1\n.AC LIN 9 0 2k\n.MEAS AC ok MAX VM(out)\n.MEAS AC bad FIND VM(out) AT=3k\n", "AT=3000"),
    ] {
        let serial = failure(run(&["-"], Some(deck)), 1);
        assert!(serial.contains(location), "{serial}");
        assert_eq!(failure(run(&["--workers", "3", "-"], Some(deck)), 1), serial);
    }
}
