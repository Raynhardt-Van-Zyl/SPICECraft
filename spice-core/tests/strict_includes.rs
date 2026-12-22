//! Strict decks may name texts that the caller supplied. They never name files.
use spice_core::{
    engine::{AnalysisRequest, SimulationSession},
    export::write_csv,
    parser::{
        parse_prepared_netlist_strict, parse_prepared_netlist_strict_with_includes, IncludeSources,
    },
    SpicError,
};

const DECK: &str = "bench.cir";

fn sources(texts: &[(&str, &str)]) -> IncludeSources {
    let mut sources = IncludeSources::new();
    for (name, text) in texts {
        sources.insert(name, *text).unwrap();
    }
    sources
}

fn message<T>(result: Result<T, SpicError>) -> String {
    match result {
        Err(SpicError::Parse(message)) => message,
        Err(error) => panic!("expected a parse error, got {error}"),
        Ok(_) => panic!("expected a strict parse error"),
    }
}

/// Both entry points refuse the deck with the same text.
fn refusal(deck: &str, includes: &IncludeSources) -> String {
    let prepared = message(parse_prepared_netlist_strict_with_includes(
        deck, DECK, includes,
    ));
    let session = message(SimulationSession::from_netlist_strict_with_includes(
        deck, DECK, includes,
    ));
    assert_eq!(prepared, session);
    prepared
}

fn csv(mut session: SimulationSession) -> String {
    let output = session.run(AnalysisRequest::Infer).unwrap();
    let mut bytes = Vec::new();
    write_csv(&mut bytes, &output).unwrap();
    String::from_utf8(bytes).unwrap()
}

/// Run a split deck with its source discarded, and check that it cannot be
/// told apart from the equivalent flat deck.
fn assert_matches_flat(deck: &str, includes: &IncludeSources, flat: &str) -> String {
    let split = parse_prepared_netlist_strict_with_includes(deck, DECK, includes).unwrap();
    let whole = parse_prepared_netlist_strict(flat, DECK).unwrap();
    assert_eq!(split.document().source_text, whole.document().source_text);
    let expected = csv(SimulationSession::from_prepared(whole).unwrap());
    let actual = csv(SimulationSession::from_prepared(split.without_source_text()).unwrap());
    assert_eq!(actual, expected);
    let direct = SimulationSession::from_netlist_strict_with_includes(deck, DECK, includes);
    assert_eq!(csv(direct.unwrap()), expected);
    actual
}

#[test]
fn nested_relative_references_match_a_self_contained_clamp() {
    let includes = sources(&[
        (
            "parts/clamp.inc",
            "* clamp\n.INC \"sub dir/../../common/./diodes.inc\" ; shared\n.subckt clamp k\nD1 0 k Z\n.ends",
        ),
        ("common/diodes.inc", ".model Z D(IS=1e-14 BV=5.1\r\n* knee\r\n+ IBV=1m)\r\n"),
        ("unused.inc", ".model Unused Unknown"),
    ]);
    let deck = "* bench\nV1 in 0 10\n.InClUdE 'parts/clamp.inc'\nR1 in y 1k\nX1 y clamp\n.op\n.end\n.include late.inc\n";
    let flat = "* bench\nV1 in 0 10\n* clamp\n.model Z D(IS=1e-14 BV=5.1\n* knee\n+ IBV=1m)\n\
                .subckt clamp k\nD1 0 k Z\n.ends\nR1 in y 1k\nX1 y clamp\n.op\n.end\n";
    let text = assert_matches_flat(deck, &includes, flat);
    // The value qualified against ngspice 44.2 in #93.
    let row = text.lines().nth(1).unwrap();
    let clamp: f64 = row.split(',').nth(1).unwrap().parse().unwrap();
    assert!((clamp - 5.140888698).abs() < 1e-6, "{text}");
}

#[test]
fn parameter_and_temperature_trials_replay_without_the_sources() {
    let includes = sources(&[
        (
            "values.inc",
            ".param RVAL=1k scale=2\n.param load={RVAL*scale}",
        ),
        (
            "lib/r.inc",
            ".inc ../values.inc\n.model RT R(TC1=.01 TNOM=27)",
        ),
    ]);
    let body = "V1 in 0 6\nR1 in out {RVAL}\nR2 out 0 {load} RT\n";
    let models = ".param RVAL=1k scale=2\n.param load={RVAL*scale}\n.model RT R(TC1=.01 TNOM=27)\n";
    let mut outputs = Vec::new();
    for step in [
        ".step param RVAL 1k 3k 1k",
        ".step param scale list 4 1 4",
        ".step temp 27 127 50",
    ] {
        outputs.push(assert_matches_flat(
            &format!("* trials\n.include lib/r.inc\n{body}{step}\n.op\n"),
            &includes,
            &format!("* trials\n{models}{body}{step}\n.op\n"),
        ));
    }
    // At 127 °C the lower resistor doubles, so 6 V divides by 1k and 4k.
    let hot = outputs[2].lines().last().unwrap();
    let out: f64 = hot.rsplit(',').next().unwrap().parse().unwrap();
    assert!((out - 4.8).abs() < 1e-7, "{hot}");
}

#[test]
fn moving_any_run_of_lines_into_an_include_preserves_the_deck_or_fails_on_a_continuation() {
    let lines = [
        "* bench",
        "V1 in 0",
        "* the value follows",
        "+ PWL(0 0",
        "",
        "+ 1u 1)",
        "R1 in out 1k",
        ".model DX D(IS=1p",
        "+ N=1)",
        "D1 out 0 DX",
        ".op",
    ];
    let flat = lines.join("\n");
    let expected = parse_prepared_netlist_strict(&flat, DECK).unwrap();
    let continues = |rest: &[&str]| {
        rest.iter()
            .find(|line| !line.is_empty() && !line.starts_with('*'))
            .is_some_and(|line| line.starts_with('+'))
    };
    let (mut moved, mut refused) = (0, 0);
    for start in 0..lines.len() {
        for end in start + 1..=lines.len() {
            let mut outer = lines[..start].to_vec();
            outer.push(".include part.inc");
            outer.extend(&lines[end..]);
            let (deck, part) = (outer.join("\n"), lines[start..end].join("\n"));
            let includes = sources(&[("part.inc", &part)]);
            if continues(&lines[start..end]) || continues(&lines[end..]) {
                let error = refusal(&deck, &includes);
                assert!(
                    error.contains("cannot cross an include boundary"),
                    "{error}"
                );
                refused += 1;
            } else {
                let split = parse_prepared_netlist_strict_with_includes(&deck, DECK, &includes);
                let split = split.unwrap();
                let (split, expected) = (split.document(), expected.document());
                assert_eq!(split.source_text, expected.source_text);
                assert_eq!(split.components, expected.components);
                assert_eq!(split.models, expected.models);
                moved += 1;
            }
        }
    }
    assert!(
        moved > 20 && refused > 20,
        "{moved} moved, {refused} refused"
    );
}

#[test]
fn unavailable_and_malformed_names_fail_at_the_card_without_reading_the_host() {
    // Cargo runs this test next to a real Cargo.toml.
    assert!(std::path::Path::new("Cargo.toml").exists());
    let empty = IncludeSources::new();
    for (card, reason) in [
        ("Cargo.toml", "include source 'Cargo.toml' was not supplied"),
        ("a/../b.inc", "include source 'b.inc' was not supplied"),
        ("../x.inc", "include name '../x.inc' leaves the source root"),
        (
            "a/../../x",
            "include name 'a/../../x' leaves the source root",
        ),
        ("/etc/x", "is not a relative path with '/' separators"),
        ("C:/x.inc", "is not a relative path with '/' separators"),
        ("a\\x.inc", "is not a relative path with '/' separators"),
        ("a//x.inc", "has an empty path component"),
        ("a/", "has an empty path component"),
        ("a/..", "does not name a source"),
        ("'a b", "has mismatched quotes"),
        ("\"", "has mismatched quotes"),
        ("\"a\" b\"", "has mismatched quotes"),
        ("\"a;b", "has mismatched quotes"),
        ("\"a\"b", "has mismatched quotes"),
        ("a;b.inc", "include source 'a' was not supplied"),
        ("''", "has an empty path component"),
        ("a b", "takes one source name"),
        ("a\"b", "takes one source name"),
        ("a'b", "takes one source name"),
        ("", "needs a source name"),
        ("; a.inc", "needs a source name"),
    ] {
        let error = refusal(&format!("* x\n\n  .include {card}\n.op"), &empty);
        assert!(error.starts_with("bench.cir:3: "), "{error}");
        assert!(error.contains(reason), "{card}: {error}");
        assert!(!error.contains("included from"), "{error}");
    }
    // A name is an exact spelling even where the host folds case.
    let error = refusal(".inc A.inc", &sources(&[("a.inc", "")]));
    assert_eq!(
        error,
        "bench.cir:1: include source 'A.inc' was not supplied"
    );
    // The original entry points still refuse every external reference.
    assert_eq!(
        message(parse_prepared_netlist_strict(".inc a.inc", DECK)),
        "bench.cir:1: external file access disabled for '.inc a.inc'"
    );
}

#[test]
fn quotes_protect_a_semicolon_in_a_name_but_not_after_it() {
    let parts = sources(&[("p/a;b.inc", "V1 a 0 1")]);
    for card in [
        "\"p/a;b.inc\"",
        "'p/a;b.inc'",
        "'p/a;b.inc';note",
        "\"p/a;b.inc\" ; a \"quoted\" note",
    ] {
        assert_matches_flat(
            &format!("R1 a 0 1k\n.inc {card}\n.op"),
            &parts,
            "R1 a 0 1k\nV1 a 0 1\n.op",
        );
    }
}

#[test]
fn a_collection_refuses_invalid_and_repeated_names() {
    let mut includes = IncludeSources::new();
    for name in ["", "/a", "../a", ".", "a/", "a\nb", "c:a", "a\\b"] {
        let error = message(includes.insert(name, "R1 a 0 1"));
        assert!(error.starts_with("include source '"), "{error}");
    }
    includes.insert("a/./b.inc", "").unwrap();
    assert_eq!(
        message(includes.insert("x/../a/b.inc", "")),
        "include source 'a/b.inc' is already defined"
    );
    includes.insert("A/b.inc", "").unwrap();
}

#[test]
fn card_errors_name_the_included_line_and_every_caller() {
    let includes = sources(&[
        ("lib/top.inc", "* top\n.include parts/z.inc\nR9 x 0 1k\n"),
        ("lib/parts/z.inc", "\n.model Z D(IS=1p\n* note\n+ TCV=1m)\n"),
    ]);
    let error = refusal("V1 x 0 1\n\n.include lib/top.inc\n.op", &includes);
    assert!(
        error.starts_with("lib/parts/z.inc:4: .MODEL 'Z': "),
        "{error}"
    );
    assert!(
        error.ends_with(" (included from lib/top.inc:2, bench.cir:3)"),
        "{error}"
    );
    // Later lines keep their own numbers on both sides of an include.
    let error = refusal(
        ".inc r.inc\nD1 x 0 Absent",
        &sources(&[("r.inc", "\n\n\n")]),
    );
    assert!(error.starts_with("bench.cir:2: "), "{error}");
    let nested = sources(&[("a", ".inc b\nD1 x 0 Absent"), ("b", "* b\n* b")]);
    let error = refusal("V1 x 0 1\n.inc a", &nested);
    assert!(error.starts_with("a:2: "), "{error}");

    // A repeated declaration may start in another source.
    let error = refusal("R1 a 0 1\n.inc r", &sources(&[("r", "\nr1 b 0 1")]));
    assert_eq!(
        error,
        "r:2: duplicate device 'r1' first declared at bench.cir:1 (included from bench.cir:2)"
    );
    let error = refusal(".inc r\n.inc r", &sources(&[("r", "R1 b 0 1")]));
    assert_eq!(
        error,
        "r:1: duplicate device 'R1' first declared at r:1 (included from bench.cir:2)"
    );
    let error = refusal(".ends\n", &IncludeSources::new());
    assert_eq!(error, "bench.cir:1: unmatched '.ends'");
}

#[test]
fn continuation_errors_use_authored_line_numbers() {
    let includes = sources(&[
        ("pad", "*\n*\n*\n*"),
        ("orphan", ".subckt s a\nR1 a 0 1\n.ends\n+ 2"),
        ("start", "* a comment is not a card\n+ 1k"),
        ("note", "; nor is this\n+ 1k"),
    ]);
    assert_eq!(
        refusal(".inc pad\nR1 a 0\n+ ; none", &includes),
        "bench.cir:3: empty continuation on line 3"
    );
    assert_eq!(
        refusal(".inc pad\n.inc orphan", &includes),
        "orphan:4: orphan continuation '+' on line 4 without a preceding card (included from bench.cir:2)"
    );
    assert_eq!(
        refusal("R1 a 0\n.inc start", &includes),
        "start:2: continuation '+' cannot cross an include boundary (included from bench.cir:2)"
    );
    assert!(refusal("R1 a 0\n.inc note", &includes)
        .starts_with("note:2: continuation '+' cannot cross an include boundary"));
    // Neither the include card nor the card before it can be extended.
    assert_eq!(
        refusal("R1 a 0\n.inc pad\n\n+ 1k", &includes),
        "bench.cir:4: continuation '+' cannot cross an include boundary"
    );
}

#[test]
fn definitions_and_the_deck_end_stay_within_one_source() {
    for (deck, part, expected) in [
        (
            ".subckt s a\n.inc p",
            "R1 a 0 1\n.ends",
            "p:2: .SUBCKT s: '.ends' cannot close a definition opened at bench.cir:1 (included from bench.cir:2)",
        ),
        (
            ".inc p\nR1 a 0 1\n.ends s",
            "*\n.subckt s a",
            "bench.cir:3: .SUBCKT s: '.ends' cannot close a definition opened at p:2",
        ),
        (
            ".inc p\nR1 a 0 1",
            ".subckt s a",
            "p:1: .SUBCKT s missing .ENDS (included from bench.cir:1)",
        ),
        (
            ".inc p",
            "* p\n .EnD ; stop",
            "p:2: an included source cannot end the deck with .END (included from bench.cir:1)",
        ),
        (
            ".inc p",
            ".end;stop",
            "p:1: an included source cannot end the deck with .END (included from bench.cir:1)",
        ),
        (
            ".subckt s a\n.inc p\n.ends",
            ".param x=1",
            "p:1: .SUBCKT s: unsupported directive '.param' inside a subcircuit (included from bench.cir:2)",
        ),
        (
            ".inc p",
            ".lib other.lib tt",
            "p:1: external file access disabled for '.lib other.lib tt' (included from bench.cir:1)",
        ),
        (
            ".inc p",
            ".if (1)",
            "p:1: unsupported directive '.if' in strict mode (included from bench.cir:1)",
        ),
        (
            ".inc p",
            ".control\n.endc",
            "p:1: unsupported directive '.control' in strict mode (included from bench.cir:1)",
        ),
    ] {
        assert_eq!(refusal(deck, &sources(&[("p", part)])), expected);
    }
}

#[test]
fn a_text_can_supply_the_same_local_model_to_separate_definitions() {
    let includes = sources(&[("rt", ".model RT R(TC1=.01 TNOM=27)")]);
    let deck = |card: &str| {
        format!(
            "* cells\n.temp 127\nI1 0 a 1m\nI2 0 b 1m\n.subckt one p\n{card}\nR1 p 0 1k RT\n.ends\n\
             .subckt two p\nR1 p 0 2k RT\n{card}\n.ends\nX1 a one\nX2 b two\n.op"
        )
    };
    let flat = deck(".model RT R(TC1=.01 TNOM=27)");
    let text = assert_matches_flat(&deck(".include rt"), &includes, &flat);
    let row: Vec<f64> = text
        .lines()
        .nth(1)
        .unwrap()
        .split(',')
        .map(|v| v.parse().unwrap())
        .collect();
    assert!(
        (row[0] - 2.).abs() < 1e-7 && (row[1] - 4.).abs() < 1e-7,
        "{text}"
    );
}

#[test]
fn cycles_and_every_expansion_limit_are_reported() {
    let cycle = sources(&[("a", ".inc d/b"), ("d/b", "*\n.inc c"), ("d/c", ".inc b")]);
    assert_eq!(
        refusal(".inc a", &cycle),
        "d/c:1: include cycle d/b -> d/c -> d/b (included from d/b:2, a:1, bench.cir:1)"
    );
    let own = sources(&[("a", ".inc a")]);
    assert!(refusal(".inc a", &own).contains("include cycle a -> a"));

    // Accept exactly the documented depth, count and line total.
    let chain = |depth: usize| {
        let mut includes = sources(&[(&format!("s{depth}"), "R1 a 0 1")]);
        for i in 1..depth {
            includes
                .insert(&format!("s{i}"), format!(".inc s{}", i + 1))
                .unwrap();
        }
        includes
    };
    let deepest = chain(IncludeSources::MAX_DEPTH);
    assert!(parse_prepared_netlist_strict_with_includes(".inc s1", DECK, &deepest).is_ok());
    let error = refusal(".inc s1", &chain(IncludeSources::MAX_DEPTH + 1));
    assert!(
        error.starts_with("s16:1: includes nest more than 16"),
        "{error}"
    );

    let blank = sources(&[("e", "")]);
    let repeated = |n: usize| format!("R1 a 0 1\n{}", ".inc e\n".repeat(n));
    let most = repeated(IncludeSources::MAX_INCLUDES);
    assert!(parse_prepared_netlist_strict_with_includes(&most, DECK, &blank).is_ok());
    let error = refusal(&repeated(IncludeSources::MAX_INCLUDES + 1), &blank);
    assert!(
        error.starts_with("bench.cir:1026: deck expands more than 1024 includes"),
        "{error}"
    );

    // Doubling at each level reaches the count limit long before 2^16 texts.
    let mut doubling = IncludeSources::new();
    for i in 0..15 {
        let next = i + 1;
        doubling
            .insert(&format!("s{i}"), format!(".inc s{next}\n.inc s{next}"))
            .unwrap();
    }
    doubling.insert("s15", "").unwrap();
    assert!(refusal(".inc s0", &doubling).contains("more than 1024 includes"));

    let half = "*\n".repeat(IncludeSources::MAX_LINES / 2);
    let error = refusal(
        "R1 a 0 1\n.inc a\n.inc a\n.inc b",
        &sources(&[("a", &half), ("b", "*")]),
    );
    assert_eq!(
        error,
        "b:1: included text exceeds 1000000 lines (included from bench.cir:4)"
    );
    let wide = format!("*{}", "x".repeat(IncludeSources::MAX_BYTES - 1));
    let includes = sources(&[("wide", &wide), ("b", "*")]);
    let deck = "R1 a 0 1\n.inc wide";
    assert!(parse_prepared_netlist_strict_with_includes(deck, DECK, &includes).is_ok());
    assert_eq!(
        refusal(&format!("{deck}\n.inc b"), &includes),
        "b:1: included text exceeds 16777216 bytes (included from bench.cir:3)"
    );
}
