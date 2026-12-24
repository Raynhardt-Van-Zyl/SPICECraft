//! Several analyses of one deck on the command line. Each table must equal
//! the output for a deck with only that analysis, byte for byte.
use std::{
    fs::File,
    io::Write,
    process::{Command, Output, Stdio},
};

const CIRCUIT: &str = "* Clamp\nV1 in 0 DC 1 AC 1 SIN(1 1 200k)\nR1 in out 1k\nD1 out 0 DM\n\
    C1 out 0 1n\n.model DM D(IS=1e-14)\n";
const CARDS: [&str; 5] = [
    ".op",
    ".ac dec 2 1k 100k",
    ".dc temp 0 100 50",
    ".tran 20n 1u",
    ".tf V(out) V1",
];
const NAMES: [&str; 5] = [".OP", ".AC", ".DC", ".TRAN", ".TF"];

fn cli(args: &[&str], deck: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(deck.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

fn table(args: &[&str], card: &str) -> String {
    let output = cli(args, &format!("{CIRCUIT}{card}\n"));
    assert!(output.status.success(), "{output:?}");
    text(output.stdout)
}

/// Join single tables in the way that the command documents.
fn joined(count: usize, tables: &[(usize, &str, String)]) -> String {
    let sections = tables.iter().map(|(number, name, table)| {
        assert!(!table.contains("\n\n") && table.ends_with('\n'));
        format!("# analysis {number} of {count} ({name})\n{table}")
    });
    sections.collect::<Vec<_>>().join("\n")
}

#[test]
fn every_analysis_gives_its_own_table_in_the_order_of_the_deck() {
    let deck = format!("{CIRCUIT}{}\n", CARDS.join("\n"));
    let single = |index: usize| (index + 1, NAMES[index], table(&[], CARDS[index]));
    let expected = joined(5, &std::array::from_fn::<_, 5, _>(single));
    for args in [&[][..], &["--strict"], &["--workers", "3"]] {
        let output = cli(args, &deck);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        assert_eq!(text(output.stdout), expected);
    }
}

#[test]
fn probes_and_step_counts_apply_to_the_analyses_of_their_type() {
    let deck = format!("{CIRCUIT}{}\n", CARDS[..4].join("\n"));
    for (args, selected) in [
        (&["--tran-probe", "I(V1)", "--tran-probe", "V(out)"][..], 3),
        (&["--ac-probe", "VDB(out)"], 1),
        (&["--tran-min-step", "1e-13"], 3),
    ] {
        let tables: [_; 4] = std::array::from_fn(|index| {
            let args = if index == selected { args } else { &[] };
            (index + 1, NAMES[index], table(args, CARDS[index]))
        });
        let output = cli(args, &deck);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        assert_eq!(text(output.stdout), joined(4, &tables));
    }

    // The windings start with a mode of 0.1 µs, so a lower minimum step adds rows.
    let windings = "* Windings\nV1 in 0 1\nR1 in p 1k\nL1 p 0 1m\nR2 s 0 1k\nL2 s 0 1m\n\
                    K1 L1 L2 .9999\n.tran 20n 2u uic\n";
    let args = ["--tran-min-step", "1e-13"];
    let transient = text(cli(&args, windings).stdout);
    assert!(transient.lines().count() > text(cli(&[], windings).stdout).lines().count());
    let output = text(cli(&args, &format!("{windings}.op\n")).stdout);
    let expected = format!("# analysis 1 of 2 (.TRAN)\n{transient}\n# analysis 2 of 2 (.OP)\n");
    assert!(output.starts_with(&expected), "{output}");

    // Two transients have one line of counts each.
    let cards = [".tran 20n 1u", ".op", ".tran 10n 1u"];
    let args = ["--tran-stats", "--tran-probe", "V(out)"];
    let output = cli(&args, &format!("{CIRCUIT}{}\n", cards.join("\n")));
    assert!(output.status.success(), "{output:?}");
    let counts = |number: usize| {
        let deck = format!("{CIRCUIT}{}\n", cards[number - 1]);
        let line = text(cli(&args, &deck).stderr);
        format!("analysis {number} of 3 (.TRAN): {line}")
    };
    assert_eq!(text(output.stderr), format!("{}{}", counts(1), counts(3)));
    let tables = [
        (1, ".TRAN", table(&args, cards[0])),
        (2, ".OP", table(&[], cards[1])),
        (3, ".TRAN", table(&args, cards[2])),
    ];
    assert_eq!(text(output.stdout), joined(3, &tables));
}

#[test]
fn a_failed_analysis_is_named_and_the_later_ones_still_run() {
    let alone = cli(&[], &format!("{CIRCUIT}{FAILING}\n"));
    assert_eq!(alone.status.code(), Some(1));
    let reason = text(alone.stderr);
    let reason = reason.strip_prefix("spicecraft: ").unwrap();
    // The first table has no empty line before it, wherever it comes from.
    for position in 0..3 {
        let mut cards = vec![(".op", ".OP"), (".ac lin 2 1k 2k", ".AC")];
        cards.insert(position, (FAILING, ".TF"));
        let deck: Vec<_> = cards.iter().map(|(card, _)| *card).collect();
        let output = cli(&["--strict"], &format!("{CIRCUIT}{}\n", deck.join("\n")));
        assert_eq!(output.status.code(), Some(1));
        let number = position + 1;
        assert_eq!(
            text(output.stderr),
            format!(
                "spicecraft: analysis {number} of 3 (.TF): {reason}\
                 spicecraft: 1 of 3 analyses failed\n"
            )
        );
        let tables: Vec<_> = (1..)
            .zip(cards)
            .filter(|(_, (card, _))| *card != FAILING)
            .map(|(number, (card, name))| (number, name, table(&[], card)))
            .collect();
        assert_eq!(text(output.stdout), joined(3, &tables));
    }
}

#[test]
fn the_step_limit_applies_to_each_transient_also_with_reports() {
    let cards = ".op\n.tran 1n 1u\n.tran 1n 2n\n.meas tran x MAX V(out)";
    let output = cli(&["--tran-max-steps", "20"], &format!("{CIRCUIT}{cards}\n"));
    assert_eq!(output.status.code(), Some(1));
    let error = text(output.stderr);
    assert!(error.contains("analysis 2 of 3 (.TRAN)"), "{error}");
    assert!(error.contains("--tran-max-steps"), "{error}");
}

#[test]
fn a_late_failure_keeps_complete_rows_and_a_separate_next_table() {
    // The huge capacitor overflows the admittance above 10 Hz.
    let circuit = "V1 n 0 DC 1 AC 1\nR1 n 0 1k\nC1 x 0 1e306\n";
    let output = cli(
        &["--ac-probe", "V(n)"],
        &format!("{circuit}.ac dec 1 1 1k\n.op\n"),
    );
    assert_eq!(output.status.code(), Some(1));
    let error = text(output.stderr);
    assert!(error.contains("analysis 1 of 2 (.AC): ") && error.contains("100 Hz"));
    let rows = text(output.stdout);
    let (partial, bias) = rows.split_once("\n\n").unwrap();
    assert_eq!(
        partial,
        "# analysis 1 of 2 (.AC)\nFrequency (Hz),V(n) (V)\n1e0,1e0\n1e1,1e0"
    );
    assert!(bias.starts_with("# analysis 2 of 2 (.OP)\nn,x\n1e0,"));
}

const FAILING: &str = ".tf V(missing) V1";
// The first table fails at its last flush, the second one while it grows.
const LOST_TABLES: [&str; 2] = [".op", ".ac lin 2000 1 1Meg"];

/// The command reads its whole deck before it writes, so both ends are closed
/// by then.
fn cli_with_closed_output(deck: &str, closes_errors: bool) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    if closes_errors {
        drop(child.stderr.take());
    }
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(deck.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

#[test]
fn a_reader_that_leaves_early_stops_the_deck_without_an_error() {
    for table in LOST_TABLES {
        let deck = format!("{CIRCUIT}{table}\n{FAILING}\n");
        let output = cli_with_closed_output(&deck, false);
        // The later analysis would name its failure.
        assert_eq!(text(output.stderr), "", "{table}");
        assert_eq!(output.status.code(), Some(0), "{table}");
    }
}

#[test]
fn a_reader_that_leaves_early_does_not_hide_an_earlier_failure() {
    for table in LOST_TABLES {
        let deck = format!("{CIRCUIT}{FAILING}\n{table}\n{FAILING}\n");
        let output = cli_with_closed_output(&deck, false);
        assert_eq!(output.status.code(), Some(1), "{table}");
        let error = text(output.stderr);
        let lines: Vec<_> = error.lines().collect();
        assert_eq!(lines.len(), 2, "{error}");
        assert!(lines[0].starts_with("spicecraft: analysis 1 of 3 (.TF): "));
        assert_eq!(lines[1], "spicecraft: 1 of 3 analyses failed");

        // The status is all that is left if standard error is closed too.
        let output = cli_with_closed_output(&deck, true);
        assert_eq!(output.status.code(), Some(1), "{table}");
    }
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn an_output_that_cannot_be_written_is_an_error_beside_a_failed_analysis() {
    // Every write fails, as on a full disk.
    let refusing = || {
        if cfg!(windows) {
            File::open(env!("CARGO_BIN_EXE_spicecraft")).unwrap()
        } else {
            File::options().write(true).open("/dev/full").unwrap()
        }
    };
    for table in LOST_TABLES {
        for first in [None, Some(FAILING)] {
            let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
                .arg("-")
                .stdin(Stdio::piped())
                .stdout(refusing())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            let first_card = first.unwrap_or("*");
            write!(stdin, "{CIRCUIT}{first_card}\n{table}\n{FAILING}\n").unwrap();
            drop(stdin);
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(1), "{table}");
            let error = text(output.stderr);
            assert!(error.contains("os error"), "{error}");
            let failed = if first.is_some() { 1 } else { 0 };
            assert_eq!(error.matches("(.TF)").count(), failed, "{error}");
            assert_eq!(error.lines().count(), 1 + 2 * failed, "{error}");
            assert_eq!(
                error.ends_with("spicecraft: 1 of 3 analyses failed\n"),
                first.is_some()
            );
        }
    }
}

#[test]
fn an_option_or_report_without_its_analysis_runs_nothing() {
    let study = [
        "--monte-carlo",
        "out",
        "--runs",
        "2",
        "--tolerance",
        "0",
        "--seed",
        "1",
    ];
    for (args, cards, message) in [
        (
            &["--ac-probe", "V(out)"][..],
            ".op\n.tran 1n 1u",
            "--ac-probe needs .AC",
        ),
        (
            &["--tran-probe", "V(out)"],
            ".op\n.ac lin 2 1 2",
            "--tran-probe needs .TRAN",
        ),
        (
            &["--tran-stats"],
            ".op\n.ac lin 2 1 2",
            "--tran-stats needs .TRAN",
        ),
        (
            &["--tran-min-step", "1e-13"],
            ".op\n.op",
            "--tran-min-step needs .TRAN",
        ),
        (
            &["--tran-probe", "V(out)"],
            ".op\n.tran 1n 1u\n.meas tran x MAX V(out)",
            "--tran-probe needs .TRAN without reports",
        ),
        (
            &["--tran-max-steps", "50"],
            ".op\n.ac lin 2 1 2",
            "--tran-max-steps requires a .TRAN analysis",
        ),
        (&study, ".op\n.op", "Monte Carlo requires .OP"),
        (
            &[],
            ".op\n.ac lin 2 1 2\n.meas tran x MAX V(out)",
            ".MEAS 'x' needs .TRAN",
        ),
        (
            &["--strict"],
            ".op\n.tran 1n 1u\n.step temp 0 20 10",
            "only one analysis can run with .STEP",
        ),
        (
            &[],
            ".op\n.tran 1n 1u\n.step temp 0 20 10",
            "operating-point analysis only",
        ),
    ] {
        let output = cli(args, &format!("{CIRCUIT}{cards}\n"));
        assert_eq!(output.status.code(), Some(1), "{args:?} {cards}");
        assert!(output.stdout.is_empty(), "{args:?} {cards}");
        let error = text(output.stderr);
        assert!(error.contains(message), "{error}");
        let is_warning = |line: &&str| line.contains("warning: ");
        let (warnings, errors): (Vec<_>, Vec<_>) = error.lines().partition(is_warning);
        assert_eq!(errors.len(), 1, "{error}");
        assert_eq!(
            warnings.is_empty(),
            !cards.contains(".step") || args == ["--strict"]
        );
    }
}
