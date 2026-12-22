use std::{
    fs,
    io::Write,
    process::{Command, Output, Stdio},
};

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_spicecraft"))
}

fn stdin(args: &[&str], deck: &str) -> Output {
    let mut child = command()
        .args(args)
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

fn diagnostic(output: Output, location: &str, token: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains(location), "{error}");
    assert!(
        error
            .to_ascii_uppercase()
            .contains(&token.to_ascii_uppercase()),
        "{error}"
    );
}

#[test]
fn strict_diagnostics_use_physical_stdin_lines_and_name_the_offending_card() {
    for (card, token) in [
        (".include missing.lib", ".include"),
        ("D1 out 0 AbsentDiode", "AbsentDiode"),
        (".model DM D(BV=0)\nD1 out 0 DM", "BV"),
        (".model DM D(BV=5 IBV=1u TCV=1m)\nD1 out 0 DM", "TCV"),
        (".model DM D(IBV=1u)\nD1 out 0 DM", "IBV"),
        (".model DM D(NBV=2)\nD1 out 0 DM", "NBV"),
        (".if (1)\nR2 out 0 1k\n.else\nR3 out 0 2k\n.endif", ".if"),
        (".else", ".else"),
        (".control\nrun\n.endc", ".control"),
    ] {
        let deck = format!("* Strict check\nV1 in 0 1\n\nR1 in out 1k\n{card}\n.op\n.end\n");
        diagnostic(stdin(&["--strict", "-"], &deck), "<stdin>:5", token);
    }
}

#[test]
fn file_diagnostic_preserves_the_input_path_and_rejects_even_an_existing_include() {
    let path = std::env::temp_dir().join(format!("strict deck {}.cir", std::process::id()));
    let existing = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/rc_lowpass.cir");
    let mut file = fs::File::create_new(&path).unwrap();
    writeln!(file, "Vbias n 0 1\n.include \"{existing}\"\n.op\n.end").unwrap();
    drop(file);
    let output = command().arg("--strict").arg(&path).output().unwrap();
    fs::remove_file(&path).unwrap();
    diagnostic(output, &format!("{}:2", path.display()), ".include");
}

#[test]
fn end_stops_validation_and_assembly_before_extra_devices_and_directives() {
    let deck = "V1 in 0 1
R1 in out 1k
R2 out 0 1k
.op
.end
Rextra out 0 1k
.include missing.lib
.control
run
.endc";
    let csv = success(stdin(&["--strict", "-"], deck));
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("in,out"));
    let (input, output) = rows.next().unwrap().split_once(',').unwrap();
    assert_eq!(input.parse::<f64>().unwrap(), 1.);
    assert!((output.parse::<f64>().unwrap() - 0.5).abs() < 1e-9);
    assert_eq!(rows.next(), None);
}

#[test]
fn strict_and_workers_combine_in_either_order_for_valid_and_invalid_inputs() {
    let deck = include_str!("../examples/rc_lowpass.cir");
    let expected = success(stdin(&["-"], deck));
    assert_eq!(expected.lines().count(), 22);
    for args in [
        ["--strict", "--workers", "2", "-"],
        ["--workers", "2", "--strict", "-"],
    ] {
        assert_eq!(success(stdin(&args, deck)), expected);
        diagnostic(
            stdin(&args, "V1 n 0 1\n.include missing.lib\n"),
            "<stdin>:2",
            ".include",
        );
    }
}

#[test]
fn default_and_worker_only_runs_keep_legacy_diode_and_include_handling() {
    let deck = "V1 in 0 1\nR1 in out 1k\n.include missing.lib\nD1 out 0 AbsentDiode\n.op\n.end\n";
    let baseline = success(stdin(&["-"], deck));
    assert!(baseline.starts_with("in,out\n"));
    assert_eq!(success(stdin(&["--workers", "2", "-"], deck)), baseline);
}

#[test]
fn strict_is_an_optional_flag_before_one_input() {
    let help = success(command().arg("--help").output().unwrap());
    assert!(help.contains("[--strict]") && help.contains("[--workers N]"));
    for args in [
        &["--strict"][..],
        &["--strict=true", "-"],
        &["--strict", "--strict", "-"],
        &["-", "--strict"],
        &["--strict", "--workers", "0", "-"],
        &["--strict", "--workers", "2"],
        &["--workers", "2", "--strict"],
        &["--strict", "--help"],
        &["--version", "--strict"],
    ] {
        let output = command().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(!output.stderr.is_empty(), "{args:?}");
    }
}
