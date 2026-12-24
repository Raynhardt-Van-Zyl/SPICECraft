//! DIALECT.md is the manifest. Every linked deck also runs unchanged on the CLI.
use spice_core::{engine::SimulationSession, export::write_csv, SpicError};
use std::{collections::BTreeSet, fs, io::Write, path::Path, process::Command};

const PROFILE: &str = "v1";
const EMPTY: &str = "—";

#[derive(Default)]
struct Counts {
    imported: usize,
    executed: usize,
    agreed: usize,
    refused: usize,
}

#[test]
fn strict_dialect_matrix() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let manifest = fs::read_to_string(root.join("DIALECT.md")).unwrap();
    assert_eq!(
        manifest.lines().next().unwrap(),
        format!("# SPICECraft strict dialect profile {PROFILE}")
    );
    let directory = format!("spice-core/tests/dialect/{PROFILE}");
    let mut unlisted = fs::read_dir(root.join(&directory))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".cir"))
        .collect::<BTreeSet<_>>();
    let mut counts = Counts::default();
    let mut statuses = BTreeSet::new();
    let table = manifest
        .lines()
        .skip_while(|line| !line.starts_with("| Construct |"));
    for row in table.skip(2).take_while(|line| line.starts_with('|')) {
        let cells: Vec<_> = row.trim_matches('|').split('|').map(str::trim).collect();
        let &[scope, status, runs, refused, evidence] = cells.as_slice() else {
            panic!("invalid matrix row {row}");
        };
        let required = match status {
            "Supported" => (true, false),
            "Partial" => (true, true),
            "Rejected" => (false, true),
            _ => panic!("unknown status in {row}"),
        };
        assert!(!scope.is_empty() && !evidence.is_empty(), "{row}");
        assert_eq!((runs != EMPTY, refused != EMPTY), required, "{row}");
        statuses.insert(status);
        for (link, should_run) in [(runs, true), (refused, false)] {
            if link == EMPTY {
                continue;
            }
            let name = link
                .strip_prefix('[')
                .and_then(|s| s.split_once(']'))
                .unwrap_or_else(|| panic!("invalid link {link}"))
                .0;
            let file = format!("{name}.cir");
            assert_eq!(link, format!("[{name}]({directory}/{file})"));
            assert!(unlisted.remove(&file), "missing or repeated case {file}");
            check_case(&root.join(&directory).join(file), should_run, &mut counts);
        }
    }
    assert!(unlisted.is_empty(), "unlisted cases {unlisted:?}");
    assert_eq!(
        statuses,
        BTreeSet::from(["Supported", "Partial", "Rejected"])
    );
    println!(
        "Strict {PROFILE} decks — imported {}, executed {}, agreed {}, explicitly rejected {}",
        counts.imported, counts.executed, counts.agreed, counts.refused
    );
}

fn check_case(path: &Path, runs: bool, counts: &mut Counts) {
    let name = path.file_name().unwrap().to_str().unwrap();
    let deck = fs::read_to_string(path).unwrap();
    let source = path.to_string_lossy();
    let session = SimulationSession::from_netlist_strict(&deck, &source);
    let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg("--strict")
        .arg(path)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let csv: Vec<_> = deck
        .lines()
        .filter_map(|line| line.strip_prefix("* CSV "))
        .collect();
    let refusals: Vec<_> = deck
        .lines()
        .filter_map(|line| line.strip_prefix("* REJECT "))
        .collect();
    if runs {
        assert!(
            refusals.is_empty() && csv.len() >= 2,
            "{name} needs a CSV header and rows"
        );
        let mut session = session.unwrap_or_else(|e| panic!("{name} import failed: {e}"));
        counts.imported += 1;
        let runs = session
            .run_all()
            .unwrap_or_else(|e| panic!("{name} execution failed: {e}"));
        let mut bytes = Vec::new();
        for run in &runs {
            let result = run.result.as_ref();
            let result = result.unwrap_or_else(|e| panic!("{name} {}: {e}", run.analysis));
            if runs.len() > 1 {
                let gap = if bytes.is_empty() { "" } else { "\n" };
                writeln!(bytes, "{gap}# {}", run.analysis).unwrap();
            }
            write_csv(&mut bytes, result).unwrap_or_else(|e| panic!("{name} export failed: {e}"));
        }
        counts.executed += 1;
        assert!(
            output.status.success() && stderr.is_empty(),
            "{name} CLI: {stderr}"
        );
        let actual = String::from_utf8(bytes).unwrap();
        let cli = String::from_utf8(output.stdout).unwrap();
        assert_eq!(cli, actual, "{name} CLI and library CSV differ");
        let actual: Vec<_> = actual.lines().filter(|line| !line.is_empty()).collect();
        let (expected, actual) = (tables(&csv), tables(&actual));
        assert_eq!(expected.len(), actual.len(), "{name} table count");
        for ((title, expected), (actual_title, actual)) in expected.into_iter().zip(actual) {
            assert_eq!(title, actual_title, "{name} table title");
            check_csv(name, &expected, &actual);
        }
        counts.agreed += 1;
        println!(
            "{name} matched {} CSV lines including the header",
            csv.len()
        );
    } else {
        assert!(
            csv.is_empty() && refusals.len() == 1,
            "{name} needs one rejection"
        );
        let Some((line, tokens)) = refusals[0].split_once(' ') else {
            panic!("{name} needs a physical line and diagnostic tokens");
        };
        let message = match session {
            Err(SpicError::Parse(message)) => message,
            Err(error) => panic!("{name} unexpected import error: {error}"),
            Ok(_) => panic!("{name} unexpectedly imported"),
        };
        let detail = message
            .strip_prefix(&format!("{source}:{line}:"))
            .unwrap_or_else(|| panic!("{name} expected line {line}, got {message}"));
        assert!(!tokens.trim().is_empty(), "{name} needs a diagnostic token");
        for token in tokens.split_whitespace() {
            assert!(detail.contains(token), "{name} missing {token} in {detail}");
        }
        assert_eq!(output.status.code(), Some(1), "{name} CLI: {stderr}");
        assert!(output.stdout.is_empty(), "{name} leaked partial CSV");
        assert_eq!(
            stderr,
            format!("spicecraft: Parse error: {message}\n"),
            "{name}"
        );
        counts.refused += 1;
        println!("{name} rejected on line {line} for {tokens}");
    }
}

// A deck with several analyses has a title line before each table.
fn tables<'a>(lines: &[&'a str]) -> Vec<(Option<&'a str>, Vec<&'a str>)> {
    let mut tables = Vec::new();
    for &line in lines {
        if line.starts_with("# analysis ") {
            tables.push((Some(line), Vec::new()));
            continue;
        }
        if tables.is_empty() {
            tables.push((None, Vec::new()));
        }
        tables.last_mut().unwrap().1.push(line);
    }
    tables
}

// Header spelling, quoting and units are literal. Only the numeric body
// is split at commas. The profile includes no text-valued data columns.
fn check_csv(name: &str, expected: &[&str], rows: &[&str]) {
    assert_eq!(rows.len(), expected.len(), "{name} row count");
    assert_eq!(rows[0], expected[0], "{name} header");
    let width = expected[1].split(',').count();
    for row in 1..expected.len() {
        let values = |text: &str| {
            text.split(',')
                .map(|field| {
                    field.parse::<f64>().unwrap_or_else(|_| {
                        panic!("{name} data row {row} invalid number {field:?}")
                    })
                })
                .collect::<Vec<_>>()
        };
        let targets = values(expected[row]);
        let actual = values(rows[row]);
        assert_eq!(targets.len(), width, "{name} expected data row {row} width");
        assert_eq!(actual.len(), width, "{name} data row {row} width");
        for (col, (value, target)) in actual.into_iter().zip(targets).enumerate() {
            let column = col + 1;
            assert!(
                target.is_finite(),
                "{name} data row {row}, column {column} has non-finite target {target}"
            );
            let tolerance = 1e-12 + 1e-8 * target.abs();
            assert!(
                value.is_finite() && (value - target).abs() <= tolerance,
                "{name} data row {row}, column {column}: expected {target} ± {tolerance:e}, got {value}"
            );
        }
    }
}
