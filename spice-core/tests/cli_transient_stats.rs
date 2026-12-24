use std::{
    collections::HashMap,
    io::Write,
    process::{Command, Output, Stdio},
};

fn cli(options: &[&str], deck: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg("--strict")
        .args(options)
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

fn report(output: &Output) -> HashMap<&str, &str> {
    let diagnostics = std::str::from_utf8(&output.stderr).unwrap();
    let mut lines = diagnostics.lines();
    let counters: HashMap<_, _> = lines
        .next()
        .unwrap()
        .strip_prefix("transient ")
        .unwrap()
        .split_whitespace()
        .map(|field| field.split_once('=').unwrap())
        .collect();
    let n = |field: &str| counters[field].parse::<usize>().unwrap();
    assert_eq!(n("attempted"), n("accepted") + n("rejected"));
    assert!(n("startup_rejections") <= n("rejected"));
    assert!(n("unavailable_estimates") <= n("estimate_solves"));
    if output.status.success() {
        assert_eq!(lines.next(), None, "{diagnostics}");
    }
    counters
}

#[test]
fn winding_stats_are_separate_from_full_and_selected_csv() {
    let deck =
        "V1 in 0 1\nR1 in p 1k\nL1 p 0 1m\nR2 s 0 1k\nL2 s 0 1m\nK1 L1 L2 .9999\n.tran 20n 20n UIC";
    let mut expected = None;
    for args in [&[][..], &["--tran-probe", "V(s)", "--tran-probe", "I(L1)"]] {
        let original = cli(args, deck);
        assert!(
            original.status.success() && original.stderr.is_empty(),
            "{original:?}"
        );
        let output = cli(&[args, &["--tran-stats"]].concat(), deck);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(original.stdout, output.stdout);
        let counts = report(&output);
        assert_eq!(counts["startup_at_minimum"], "true");
        let rejected: usize = counts["startup_rejections"].parse().unwrap();
        assert!(rejected > 0);
        assert_eq!(
            counts["estimate_solves"].parse::<usize>().unwrap(),
            2 * rejected
        );
        let rows = std::str::from_utf8(&output.stdout).unwrap().lines().count();
        assert_eq!(counts["accepted"].parse::<usize>().unwrap() + 2, rows);
        assert_eq!(
            expected.get_or_insert(output.stderr.clone()),
            &output.stderr
        );
    }
}

#[test]
fn counts_include_steps_before_the_first_saved_row() {
    let deck = "V1 p 0 1\nR1 p s 1k\nC1 s 0 1n\n.tran 10n 100n 80n 10n UIC";
    let output = cli(&["--tran-stats"], deck);
    assert!(output.status.success(), "{output:?}");
    let counts = report(&output);
    let csv = std::str::from_utf8(&output.stdout).unwrap();
    assert!(counts["accepted"].parse::<usize>().unwrap() > csv.lines().count() - 1);
    assert_eq!(counts["startup_at_minimum"], "false");
    assert_eq!(counts["estimate_solves"], "0");
    assert_eq!(cli(&[], deck).stdout, output.stdout);
}

#[test]
fn late_failure_keeps_counts_and_earlier_samples() {
    let deck = "B1 out 0 V={1/(2-TIME)}\nR1 out 0 1k\n.tran 1 2 1 1";
    for args in [
        &["--tran-stats"][..],
        &["--tran-stats", "--tran-probe", "V(out)"],
    ] {
        let output = cli(args, deck);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(std::str::from_utf8(&output.stdout)
            .unwrap()
            .contains("\n1e0,"));
        assert!(std::str::from_utf8(&output.stderr).unwrap().contains("B1"));
        let counts = report(&output);
        assert_ne!(counts["rejected"], "0");
    }
}

#[test]
fn malformed_options_and_analysis_mismatches_do_not_claim_any_work() {
    for args in [
        &["--tran-stats"][..],
        &["--tran-stats", "--tran-stats", "-"],
        &["--tran-stats", "--ac-probe", "V(p)", "-"],
        &["--tran-stats", "--monte-carlo", "p", "-"],
    ] {
        // Invalid flags can exit before opening stdin.
        let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
    for deck in [
        "V1 p 0 1\n.op",
        "V1 p 0 1\n.tran 1 2\n.meas tran peak MAX V(p)",
    ] {
        let output = cli(&["--tran-stats"], deck);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(!std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains("attempted="));
    }
}

#[test]
fn corner_solves_have_their_own_counter() {
    // Two solves on each of three short steps after each of two corners.
    let output = cli(
        &["--tran-stats"],
        "V1 a 0 PWL(0 0 10u 0 20u 1 100u 1)\nC1 a 0 1n\n.tran 1u 100u",
    );
    assert!(output.status.success(), "{output:?}");
    let counters = report(&output);
    assert_eq!(counters["corner_solves"], "12");
    assert_eq!(counters["estimate_solves"], "0");
}
