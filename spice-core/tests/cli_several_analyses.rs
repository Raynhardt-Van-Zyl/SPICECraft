//! Several analyses of one deck on the command line. Each table must equal
//! the output for a deck with only that analysis, byte for byte.
use std::{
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
    let failing = ".tf V(missing) V1";
    let alone = cli(&[], &format!("{CIRCUIT}{failing}\n"));
    assert_eq!(alone.status.code(), Some(1));
    let reason = text(alone.stderr);
    let reason = reason.strip_prefix("spicecraft: ").unwrap();
    // The first table has no empty line before it, wherever it comes from.
    for position in 0..3 {
        let mut cards = vec![(".op", ".OP"), (".ac lin 2 1k 2k", ".AC")];
        cards.insert(position, (failing, ".TF"));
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
            .filter(|(_, (card, _))| *card != failing)
            .map(|(number, (card, name))| (number, name, table(&[], card)))
            .collect();
        assert_eq!(text(output.stdout), joined(3, &tables));
    }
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
        assert_eq!(error.lines().count(), 1, "{error}");
    }
}
