//! Every import error names the source, the line and the wrong field.
use spice_core::{
    engine::{AnalysisRequest, SimulationSession},
    parser::IncludeSources,
    SpicError,
};
use std::{collections::BTreeSet, fs, path::Path};

const DECK: &str = "bench.cir";

fn message(error: SpicError) -> String {
    match error {
        SpicError::Parse(message)
        | SpicError::Circuit(message)
        | SpicError::Analysis(message)
        | SpicError::NodeNotFound(message) => message,
        other => other.to_string(),
    }
}

/// Import and run a deck in one mode. The default mode has no includes.
fn failure(deck: &str, strict: bool) -> Option<SpicError> {
    let session = match strict {
        true => SimulationSession::from_netlist_strict(deck, DECK),
        false => SimulationSession::from_netlist_named(deck, DECK),
    };
    let run = |mut session: SimulationSession| session.run(AnalysisRequest::Infer);
    session.and_then(run).err()
}

/// Both modes refuse the deck at the same line.
fn refused(deck: &str) -> [String; 2] {
    [true, false].map(|strict| {
        let error = failure(deck, strict).unwrap_or_else(|| panic!("{strict} runs\n{deck}"));
        message(error)
    })
}

fn line_of<'a>(message: &'a str, source: &str) -> Option<(usize, &'a str)> {
    let rest = message.strip_prefix(source)?.strip_prefix(':')?;
    let (line, detail) = rest.split_once(": ")?;
    Some((line.parse().ok()?, detail))
}

/// The names in a text, without numbers.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.starts_with(|c: char| c.is_ascii_alphabetic()))
}

#[test]
fn the_wrong_field_is_named_with_its_line() {
    let base = "* t\nV1 a 0 1\nR9 a 0 1k\n";
    for (cards, line, detail) in [
        // The examples of the report.
        (
            "R1 a 0 1,000",
            4,
            "invalid passive value '1,000' for 'R1': expected a finite scalar or parameter \
             expression",
        ),
        (
            ".param p=2 q={p * r}",
            4,
            "invalid .PARAM q='{p * r}': unknown global parameter 'R'",
        ),
        (
            ".tran 10m",
            4,
            ".TRAN requires a time step and stop time in '.tran 10m'",
        ),
        (
            "E1 b 0 a 0 foo\nR1 b 0 1",
            4,
            "invalid gain 'foo' for 'E1': unknown global parameter 'FOO'",
        ),
        (
            ".subckt s p\nR1 p 0 1\n.ends\nX1 a 0 s",
            7,
            "subcircuit 's' instance 'X1' expects 1 pins, got 2",
        ),
        // A field on a continuation line has the line of its own.
        (
            "R1 a 0\n* note\n+ 1,000",
            6,
            "invalid passive value '1,000' for 'R1': expected a finite scalar or parameter \
             expression",
        ),
        (
            ".param p=2 q={p *\n+ r}",
            5,
            "invalid .PARAM q='{p * r}': unknown global parameter 'R'",
        ),
        (
            ".tran 1u\n+ -1m",
            5,
            ".TRAN step and stop time must be positive, got a stop of '-1m'",
        ),
        (
            ".ac dec\n+ 2.5\n+ 1 10",
            5,
            ".AC requires a positive integer point count, got '2.5'",
        ),
        (
            ".noise V(a) V1 dec 1 10\n+ 0.5",
            5,
            "invalid .NOISE frequency bounds, got a stop of '0.5'",
        ),
        (
            ".temp\n+ -300",
            5,
            ".TEMP '-300' must be finite and above absolute zero",
        ),
        (".ic V(a)=1\n+ V(q)=2", 5, "unknown .IC node 'q'"),
        (
            "D1 a 0 Dx\n.model Dx D(N=2 IS=1p\n+ BV=1 IBV=1n\n+ IS=-1p)",
            7,
            "invalid diode parameters in model 'Dx' for 'D1' (BV=1, IBV=0.000000001, NBV=2), \
             check IS=-0.000000000001",
        ),
        ("R1 a 0", 4, "'R1' expects at least 4 fields, got 3"),
        // These cards only fail when the analysis runs.
        (".dc Vq 0 1\n+ 1", 4, "DC target 'Vq' not found"),
        (".tf V(q)\n+ V1", 4, "Node 'q' not found"),
        (
            "H1 h 0\n+ Vq 1\nR1 h 0 1",
            5,
            "controlled source 'H1' references unknown branch 'VQ'",
        ),
        (
            ".param r=1\nR1 a 0 {r}\n.step param r 1\n+ 2 1,0",
            7,
            ".STEP increment must be a finite, representable decimal literal with at most 1024 \
             bytes, got '1,0'",
        ),
    ] {
        for message in refused(&format!("{base}{cards}\n.end\n")) {
            assert_eq!(message, format!("{DECK}:{line}: {detail}"), "{cards}");
        }
    }
}

#[test]
fn a_definition_names_the_instance_that_failed() {
    let deck = "* t
V1 a 0 1
X1 a outer v=0
.subckt outer p v=1
R1 p 0 1k
X2 p
+ inner v={v}
.ends
.subckt inner p v=1
.param w={1/v}
R1 p 0
+ {w}
D1 p 0 Dx
.model Dx D(N=2
+ IS={v})
F1 0 p Vsense 1
Vsense p 0 0
.ends
";
    for (from, to, expected) in [
        (
            "",
            "",
            "10: .SUBCKT inner: subcircuit instance 'X1.X2': invalid parameter W='{1/v}'",
        ),
        (
            ".param w={1/v}",
            ".param w=1",
            "15: .SUBCKT inner: invalid diode parameters in model 'Dx' for 'X1.X2.D1', check IS=0",
        ),
        (
            "v={v}",
            "u={v}",
            "7: .SUBCKT outer: subcircuit 'inner' has no parameter 'u'",
        ),
        (
            "p\n+ inner",
            "p 0\n+ inner",
            "7: .SUBCKT outer: subcircuit 'inner' instance 'X1.X2' expects 1 pins, got 2",
        ),
        ("outer v=0", "outer v=0 p", "3: invalid parameter v='0 p'"),
        (
            "outer v=0\n",
            "outer v=1 0 0\n",
            "3: invalid parameter v='1 0 0'",
        ),
        (
            "outer p v=1",
            "outer p\n+ p v=1",
            "3: subcircuit 'outer' instance 'X1' expects 2 pins, got 1",
        ),
    ] {
        let deck = deck.replacen(from, to, 1);
        for message in refused(&deck) {
            // The default mode also names the call.
            let message = message.replace("subcircuit instance 'X1': ", "").replace(
                "subcircuit instance 'X1.X2': subcircuit 'i",
                "subcircuit 'i",
            );
            let expected = expected.to_string();
            assert!(
                message.starts_with(&format!("{DECK}:{expected}")),
                "{message}\n{expected}"
            );
        }
    }

    // A message without the path gets it at the end.
    let deck = "* t\nV1 a 0 1\nX1 a s\n.subckt s p r=1\nQ1 p p 0 Qx\n\
                .model Qx NPN(BF=100\n+ CJE={-r})\n.ends\n";
    for message in refused(deck) {
        assert_eq!(
            message,
            "bench.cir:7: .SUBCKT s: BJT CJE must be finite and nonnegative in model 'Qx', \
             check CJE=-1 (instance X1.Q1)"
        );
    }
}

#[test]
fn an_included_card_names_its_source_and_every_caller() {
    let refused = |deck: &str, parts: &[(&str, &str)]| {
        let mut includes = IncludeSources::new();
        for (name, text) in parts {
            includes.insert(name, *text).unwrap();
        }
        let session = SimulationSession::from_netlist_strict_with_includes(deck, DECK, &includes);
        let run = |mut session: SimulationSession| session.run(AnalysisRequest::Infer);
        message(session.and_then(run).err().unwrap())
    };
    let library = ("lib/top.inc", "* top\n\n.include cell.inc\n");
    for (cell, expected) in [
        (
            ".subckt cell p\nR1 p 0\n+ 1,000\n.ends\n",
            "lib/cell.inc:3: .SUBCKT cell: component 'X1.R1': Parse error: invalid passive value \
             '1,000' for 'R1': expected a finite scalar or parameter expression (included from lib/top.inc:3, bench.cir:3)",
        ),
        (
            ".subckt cell p\nD1 p 0 Dx\n.ends\n.model Dx D(N=1\n+ RS=-1)\n",
            "lib/cell.inc:5: invalid diode parameters in model 'Dx' for 'X1.D1', check RS=-1 \
             (included from lib/top.inc:3, bench.cir:3)",
        ),
        (
            ".param x=1\n+ y=z\n",
            "lib/cell.inc:2: invalid .PARAM y='z': unknown global parameter 'Z' \
             (included from lib/top.inc:3, bench.cir:3)",
        ),
    ] {
        let deck = "V1 a 0 1\nX1 a cell\n.include lib/top.inc\n.op\n";
        let actual = refused(deck, &[library, ("lib/cell.inc", cell)]);
        assert_eq!(actual, expected);
    }
}

#[test]
fn a_deck_without_a_name_gives_the_line() {
    let error = SimulationSession::from_netlist("V1 a 0 1\nR1 a 0\n+ foo\n").err();
    assert_eq!(
        error.unwrap().to_string(),
        "Parse error: line 3: invalid passive value 'foo' for 'R1': unknown global parameter 'FOO'"
    );
    // A message with a line keeps its text.
    let error = SimulationSession::from_netlist("V1 a 0 1\n.if (1)\n").err();
    assert_eq!(
        error.unwrap().to_string(),
        "Parse error: unsupported directive '.IF' on line 2"
    );
    // Dropping the source text keeps the lines.
    let prepared = spice_core::parser::parse_prepared_netlist("V1 a 0 1\nR1 a 0\n+ 0 IC=2\n");
    assert!(prepared.is_err());
    let prepared =
        spice_core::parser::parse_prepared_netlist("V1 a 0 1\nX1 a\n+ s\n.subckt s\n.ends\n");
    let session = SimulationSession::from_prepared(prepared.unwrap().without_source_text());
    assert_eq!(
        message(session.err().unwrap()),
        "line 3: subcircuit 's' instance 'X1' expects 0 pins, got 1"
    );
}

/// Damage each field of each card in the decks that DIALECT.md runs.
#[test]
fn every_damaged_field_of_the_dialect_decks_has_a_file_and_a_line() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dialect/v1");
    let mut decks: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "cir"))
        .collect();
    decks.sort();
    let mut tried = BTreeSet::new();
    let mut located = [0, 0];
    let mut accepted = [0, 0];
    for path in decks {
        let text = fs::read_to_string(&path).unwrap();
        let text = text.trim_start_matches('\u{feff}');
        if text.contains("* REJECT ") {
            continue;
        }
        let cards: Vec<_> = text.lines().filter(|line| !line.starts_with('*')).collect();
        for (at, card) in cards.iter().enumerate() {
            let fields: Vec<_> = card.split_whitespace().collect();
            if fields.is_empty() || fields[0].eq_ignore_ascii_case(".end") {
                continue;
            }
            // Write each field of the card on a line of its own.
            let damage = |field: usize, new: Option<&str>| {
                let mut fields = fields.clone();
                match new {
                    Some(new) => fields[field] = new,
                    None => drop(fields.remove(field)),
                }
                let mut deck = String::from("* damaged\n");
                for (index, card) in cards.iter().enumerate() {
                    if index == at {
                        deck.push_str(&fields.join("\n+ "));
                    } else {
                        deck.push_str(card);
                    }
                    deck.push('\n');
                }
                deck
            };
            let kind = match card.strip_prefix('.') {
                Some(_) => fields[0].to_ascii_lowercase(),
                None => card[..1].to_ascii_uppercase(),
            };
            for (field, old) in fields.iter().enumerate().skip(1) {
                for new in [
                    Some("1,000"),
                    Some("foo"),
                    Some("@"),
                    Some("-1"),
                    Some("0"),
                    None,
                ] {
                    // One card of each kind and shape is enough.
                    let shape = (kind.clone(), field, fields.len(), new);
                    if old == &new.unwrap_or_default() || !tried.insert(shape) {
                        continue;
                    }
                    let deck = damage(field, new);
                    for strict in [true, false] {
                        let Some(error) = failure(&deck, strict) else {
                            accepted[usize::from(strict)] += 1;
                            continue;
                        };
                        // These describe a state of the whole circuit.
                        if matches!(
                            error,
                            SpicError::ConvergenceFailed { .. }
                                | SpicError::SingularMatrix
                                | SpicError::Solver(_)
                        ) {
                            continue;
                        }
                        let message = message(error);
                        let Some((line, detail)) = line_of(&message, DECK) else {
                            panic!("no line in '{message}'\n{deck}");
                        };
                        let first = at + 2;
                        let last = first + fields.len() - 1;
                        let wrong = new.unwrap_or(old);
                        // Two cards can disagree, such as a call and a definition.
                        // Then the one that is reported shares a name with the other.
                        let reported = deck.lines().nth(line - 1).unwrap();
                        let shares_a_name = words(detail).chain(words(reported)).any(|word| {
                            card.split_whitespace().skip(1).any(|field| {
                                words(field).any(|name| name.eq_ignore_ascii_case(word))
                            })
                        });
                        assert!(
                            (first..=last).contains(&line) || shares_a_name,
                            "'{message}' is not about line {}\n{deck}",
                            first + field
                        );
                        if (first..=last).contains(&line)
                            && detail.contains(&format!("'{wrong}'"))
                            && ["1,000", "@"].contains(&wrong)
                        {
                            assert_eq!(line, first + field, "'{message}'\n{deck}");
                        }
                        located[usize::from(strict)] += 1;
                    }
                }
            }
        }
    }
    println!("located {located:?}, accepted {accepted:?} (default, strict)");
    assert!(located.iter().all(|&count| count > 600), "{located:?}");
}
