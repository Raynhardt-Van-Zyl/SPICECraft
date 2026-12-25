//! The default mode must name every input that it ignores or guesses.
use spice_core::{
    analysis::DCAnalysis,
    engine::SimulationSession,
    parser::{netlist_warnings, parse_prepared_netlist_strict},
    SpicError,
};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[test]
fn every_ignored_card_field_and_guess_is_named_once() {
    let deck = "Resistor in series 5
V1 v 0 5
R1 v c 1k
V2 b 0 .8
Q1 c b 0 QM 2
M1 v b 0 0 MM W=10u TEMP=125 NRD=3
D1 v c DUNDEF
.model QM NPN(IS=1e-15 BF=100 RB=1k
+ RE=10 RC=10)
.model MM NMOS(VTO=1 TOX=1n)
.options reltol=1e-4
.include \"lib.inc\"
.op
.tran 1u 1m
.ac dec 1 1 10
R7 v 0 10a
R7 v 0 {2^3^2}
X1 cell v 0
.subckt cell p n
R1 p n 1k
D1 p n LOCAL
.ends other
.end
R9 v 0 1k
.control
run
print v(c)
.endc
";
    SimulationSession::from_netlist(deck).unwrap();
    let mut warnings = netlist_warnings(deck, "a.cir");
    warnings.sort_by_key(|warning| warning.split(':').nth(1).unwrap().parse::<usize>().unwrap());
    let expected = [
        "1: 'Resistor in series 5' is read as a card, start a title with .TITLE or '*'",
        "5: unsupported option '2' on 'Q1', the default mode reads it as the model instead of 'QM'",
        "6: unsupported option 'TEMP' on 'M1'",
        "6: unsupported option 'NRD' on 'M1'",
        "7: 'D1' references undefined model 'DUNDEF'",
        "8: .MODEL 'QM': unsupported NPN model parameter 'RB'",
        "9: .MODEL 'QM': unsupported NPN model parameter 'RC'",
        "9: .MODEL 'QM': unsupported NPN model parameter 'RE'",
        "10: .MODEL 'MM': unsupported NMOS model parameter 'TOX'",
        "11: unsupported directive '.options'",
        "12: external file access disabled for '.include \"lib.inc\"'",
        "14: only one analysis can run, '.tran' follows '.op' on line 13",
        "15: only one analysis can run, '.ac' follows '.op' on line 13",
        "16: unclear suffix in '10a', ngspice reads 'a' as 1e-18, remove it or write the exponent",
        "17: duplicate device 'R7' first declared on line 16",
        "17: unclear power '2^3^2', add parentheses to show the order",
        "18: 'X1' references undefined subcircuit '0', 'cell' must follow the nodes",
        "21: .SUBCKT cell: 'D1' references undefined model 'LOCAL'",
        "22: .SUBCKT cell: mismatched '.ends other'",
        "24: the default mode reads the cards after .END",
        "25: unsupported directive '.control'",
    ];
    let warnings: Vec<_> = warnings
        .iter()
        .map(|w| w.trim_start_matches("a.cir:"))
        .collect();
    assert_eq!(warnings, expected);
}

/// The default mode also reads the models of a control block and drops a model
/// without a name if the deck has parameters.
#[test]
fn every_model_keeps_its_line() {
    let deck = "* t
.param r=1k
V1 a 0 1
.control
.model
.model DA D(IS=1p EXTRA=1)
.endc
.model
.model DB D(IS=1p OTHER=1)
R1 a b {r}
D1 b 0 DB
D2 b 0 DA
";
    SimulationSession::from_netlist(deck).unwrap();
    let expected = [
        "a:4: unsupported directive '.control'",
        "a:8: .MODEL needs a name and device type",
        "a:6: .MODEL 'DA': unsupported D model parameter 'EXTRA'",
        "a:9: .MODEL 'DB': unsupported D model parameter 'OTHER'",
    ];
    assert_eq!(netlist_warnings(deck, "a"), expected);
}

#[test]
fn one_fault_gives_one_warning() {
    let warnings = |cards: &str| netlist_warnings(&format!("* t\nV1 a 0 1\n{cards}"), "a");
    // The model of a BJT can follow a substrate node, also one with its name.
    assert_eq!(
        warnings("Q1 a b 0 s NOPE\nR1 b 0 1k\n"),
        ["a:3: 'Q1' references undefined model 'NOPE'"]
    );
    let model = ".model QM NPN(IS=1f)\n";
    let none: [&str; 0] = [];
    assert_eq!(
        warnings(&format!("Q1 a b 0 QM QM\nR1 QM b 1k\n{model}")),
        none
    );
    // The default mode takes the last word as the model. Inside a definition
    // it takes the one after the substrate.
    let note = "the default mode reads it as the model instead of 'QM'";
    for (card, options, outside, inside) in [
        ("Q1 a b 0 0 QM 2", vec!["2"], Some(0), None),
        ("Q1 a b 0 QM area=2", vec!["area=2"], Some(0), Some(0)),
        ("Q1 a b 0 QM 2 OFF", vec!["2", "OFF"], Some(1), Some(0)),
        ("Q1 a b 0 QM QM 2", vec!["2"], Some(0), None),
        ("Q1 a b 0 QN QM 2", vec!["2"], Some(0), None),
    ] {
        let models = format!("{model}.model QN NPN(IS=2f)\n");
        for (place, noted) in [("", outside), (".SUBCKT cell: ", inside)] {
            let deck = if place.is_empty() {
                format!("{card}\nR1 b QM 1k\n{models}")
            } else {
                format!(
                    ".subckt cell a b\n{card}\nR1 b QM 1k\n.ends\nX1 a b cell\nR2 b 0 1k\n{models}"
                )
            };
            let line = if place.is_empty() { 3 } else { 4 };
            let warnings = warnings(&deck);
            assert_eq!(warnings.len(), options.len(), "{deck}{warnings:?}");
            for (i, (warning, option)) in warnings.iter().zip(&options).enumerate() {
                let start = format!("a:{line}: {place}unsupported option '{option}' on 'Q1'");
                assert!(warning.starts_with(&start), "{deck}{warning}");
                assert_eq!(warning.contains(note), noted == Some(i), "{deck}{warning}");
            }
        }
    }
    assert_eq!(
        warnings("D1 a 0 DM OFF\n.model DM D\n"),
        ["a:3: unsupported option 'OFF' on 'D1'"]
    );
    assert_eq!(
        warnings(".op foo\n"),
        ["a:3: unsupported operand 'foo' on '.op'"]
    );
    // This one also stops the default mode.
    let unread = warnings("D1 a 0 DM\n.model DM D(IS=1f foo)\n");
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(unread[0].starts_with("a:4: "), "{unread:?}");
    // An unsupported field may be the missing one of the pair.
    assert_eq!(
        warnings("D1 a 0 DM\n.model DM D(IBV=1m BVX=5)\n"),
        ["a:4: .MODEL 'DM': unsupported D model parameter 'BVX'"]
    );
    // The definition cannot check a field that its caller sets.
    let cell = ".subckt c p v=5\nD1 p 0 DM\n.model DM D(BV={v} IBV=1m)\n.ends\n";
    assert_eq!(warnings(&format!("X1 a c v=6\n{cell}")), none);
    assert!(warnings("D1 a 0 DM\n.model DM D(IBV=1m)\n")[0].contains("IBV"));
}

fn decks(directory: &str) -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(directory);
    let files = fs::read_dir(path).unwrap().map(|file| file.unwrap().path());
    files
        .filter(|path| path.extension().is_some_and(|extension| extension == "cir"))
        .map(|path| {
            (
                path.display().to_string(),
                fs::read_to_string(&path).unwrap(),
            )
        })
        .collect()
}

/// The warnings and the strict checks must not drift apart.
#[test]
fn a_deck_has_warnings_only_if_strict_import_refuses_it() {
    let mut refused = 0;
    for (path, deck) in [decks("tests/dialect/v1"), decks("examples")].concat() {
        let warnings = netlist_warnings(&deck, "a");
        match parse_prepared_netlist_strict(&deck, "a") {
            // Strict import stops at .END instead of reading on.
            Ok(_) => assert!(
                warnings.iter().all(|warning| warning.contains(".END")),
                "{path}: {warnings:?}"
            ),
            Err(SpicError::Parse(message)) => {
                refused += 1;
                let is_first_line = message.contains("ambiguous first card");
                assert!(!warnings.is_empty(), "{path}");
                assert!(
                    is_first_line || warnings.contains(&message),
                    "{path}: {warnings:?}"
                );
            }
            Err(error) => panic!("{path}: {error}"),
        }
    }
    assert!(refused > 15, "{refused}");
}

#[test]
fn a_plain_title_needs_no_warning() {
    let rest = "V1 a 0 1\nR1 a 0 1k\n.end\n\n* notes\n";
    for title in [
        "RC low pass filter",
        "Diode clamp test circuit",
        "555 timer",
        "* t",
        ".title R1 a 0 1",
    ] {
        assert!(
            netlist_warnings(&format!("{title}\n{rest}"), "a").is_empty(),
            "{title}"
        );
    }
    let warnings = netlist_warnings(&format!("D1 clamp test\n{rest}"), "a");
    assert_eq!(
        warnings,
        ["a:1: 'D1 clamp test' is read as the title, not as a card"]
    );
}

/// A comment above it already is the title, so any device line is a card.
#[test]
fn a_card_that_becomes_the_title_after_a_comment_is_named() {
    for card in ["VDD vdd 5", "Zfet out g 0 IRFZ44", "U1 out 0 5"] {
        let deck = format!("* supply\n{card}\nR1 vdd out 1k\nR2 out 0 1k\n");
        assert_eq!(
            netlist_warnings(&deck, "a"),
            [format!("a:2: '{card}' is read as the title, not as a card")]
        );
    }
}

/// Values that depend on a call are only known for its instance.
#[test]
fn a_model_field_with_a_parameter_is_named_once_with_its_line() {
    let deck = "* t
V1 a 0 1
R1 a b 1k
X1 b qa r=1
X2 b qa r=2
X3 b qp
X4 b dd v=1
X5 b dd
.subckt qa c r=5
Q1 c c 0 QA
.model QA NPN(IS=1f RB={r} VJS=1
+ RE={r/100})
.ends
.subckt qp c r=5
.model OTHER D(IS=1f)
Q1 c c 0 QA
.model QA NPN(IS=1f ITF={r})
.ends
.subckt dd c v=0
D1 c 0 DM
.model DM D(IS=1f BV={v} IBV=-1)
.ends
";
    let expected = [
        (
            "11: .SUBCKT qa: .MODEL 'QA': unsupported NPN model parameter 'VJS'",
            "",
        ),
        (
            "11: .SUBCKT qa: .MODEL 'QA': unsupported NPN model parameter 'RB'",
            " (instance X1)",
        ),
        (
            "12: .SUBCKT qa: .MODEL 'QA': unsupported NPN model parameter 'RE'",
            " (instance X1)",
        ),
        (
            "17: .SUBCKT qp: .MODEL 'QA': unsupported NPN model parameter 'ITF'",
            " (instance X3)",
        ),
        (
            "21: .SUBCKT dd: .MODEL 'DM': diode parameter IBV must be finite and positive",
            " (instance X4)",
        ),
        (
            "21: .SUBCKT dd: .MODEL 'DM': diode parameter BV must be finite and positive",
            " (instance X5)",
        ),
    ];
    let expected: Vec<_> = expected.iter().map(|(a, b)| format!("a:{a}{b}")).collect();
    let warnings = netlist_warnings(deck, "a");
    assert_eq!(warnings, expected, "{warnings:#?}");
}

/// The default mode keeps the result of these decks. ngspice 44.2 ignores ITH.
#[test]
fn impossible_switches_are_named_and_still_solved() {
    let deck = |model: &str| {
        format!(
            "* t\nV1 in 0 1\nR1 in out 1k\nVs s 0 1\nRs s 0 100\nW1 out 0 Vs M\n\
             .model M CSW(IT=-1\n+ {model})\n"
        )
    };
    for (model, on, reason) in [
        ("RON=0", 0., "CSW model needs a positive RON, got RON=0"),
        (
            "RON=-3k ROFF=1",
            // Every resistance is at least 1 pΩ.
            0.,
            "CSW model needs a positive RON, got RON=-3000",
        ),
        (
            "RON=3k ROFF=1k",
            3e3,
            "CSW model needs ROFF of at least RON, got ROFF=1000 and RON=3000",
        ),
        (
            "RON=1k ITH=-1",
            1e3,
            "unsupported CSW model parameter 'ITH', use IT",
        ),
    ] {
        let deck = deck(model);
        let expected = format!("a.cir:8: .MODEL 'M': {reason}");
        assert_eq!(netlist_warnings(&deck, "a.cir"), [expected.as_str()]);
        let error = parse_prepared_netlist_strict(&deck, "a.cir").unwrap_err();
        assert_eq!(error.to_string(), format!("Parse error: {expected}"));
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        let out = session.circuit().get_node_index("out").unwrap();
        let divided = on / (1e3 + on);
        assert!((voltages[out - 1] - divided).abs() < 1e-6, "{model}");
    }
}

/// The same bad field in another definition or model is another fault.
#[test]
fn a_field_is_named_for_each_definition_and_model() {
    let deck = "* t
V1 a 0 1
X1 a c
X2 a d
X3 a d v=2
.subckt c p v=1
Q1 p p 0 QM
.model QM NPN(RB={v})
.ends
.subckt d p v=1
Q1 p p 0 QM
Q2 p p 0 QN
.model QM NPN(RB={v})
.model QN NPN(RB={v})
.ends
";
    let expected = [
        ("8: .SUBCKT c: .MODEL 'QM'", "X1"),
        ("13: .SUBCKT d: .MODEL 'QM'", "X2"),
        ("14: .SUBCKT d: .MODEL 'QN'", "X2"),
    ]
    .map(|(place, call)| {
        format!("a:{place}: unsupported NPN model parameter 'RB' (instance {call})")
    });
    let warnings = netlist_warnings(deck, "a");
    assert_eq!(warnings, expected, "{warnings:#?}");
}

#[test]
fn every_call_with_a_floating_ground_pin_is_named() {
    let deck = "* t
V1 a 0 5
R1 a b 1k
X1 a b c1
X2 b a c1
X3 b 0 c1
.subckt c1 p GND
R1 p GND 1k
.ends
";
    let warnings = netlist_warnings(deck, "a");
    let start = "connects its pin 'GND' to";
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].starts_with(&format!("a:4: subcircuit instance 'X1' {start} 'b'")));
    assert!(warnings[1].starts_with(&format!("a:5: subcircuit instance 'X2' {start} 'a'")));
}

/// Without parameters, a card without a name also stops the default mode.
#[test]
fn a_model_card_without_a_name_keeps_its_line() {
    let rest = "D1 a 0 DX\nR1 a 0 1\n.op\n";
    for (body, place) in [
        (".model\n", "t:3: "),
        (".model\n.model DX D(IS=1n)\n", "t:3: "),
        (".subckt c a\n.model ; todo\n.ends\n", "t:4: .SUBCKT c: "),
    ] {
        let deck = format!("* t\nV1 a 0 1\n{body}{rest}");
        let message = ".MODEL needs a name and device type";
        assert!(SimulationSession::from_netlist(&deck).is_err());
        let warnings = netlist_warnings(&deck, "t");
        assert_eq!(warnings[0], format!("{place}{message}"));
        // Then the import stops at the same card.
        assert_eq!(warnings.len(), 2);
        assert!(warnings[1].starts_with(&warnings[0]), "{warnings:?}");
    }
    // The default mode also reads the models of a control block.
    for (before, after) in [
        ("", ""),
        (".model DX D(IS=1n)\n", ""),
        ("", ".model DX D\n"),
    ] {
        let block = format!("{before}.control\n.model\n.endc\n{after}");
        let deck = format!("* t\nV1 a 0 1\n{block}{rest}");
        let warnings = netlist_warnings(&deck, "t");
        let line = 1 + deck.lines().position(|line| line == ".model").unwrap();
        let expected = format!("t:{line}: .MODEL needs a name and device type: '.model'");
        assert_eq!(warnings.last().unwrap(), &expected);
    }
}

/// A check must not end with the first problem that it finds.
#[test]
fn the_checks_continue_after_each_problem() {
    let cases: [(&str, &[&str]); 11] = [
        (".param z=10a\nD1 a 0 NOPE\n", &["unclear suffix", "'NOPE'"]),
        (".ends\nD1 a 0 NOPE\n", &["unmatched '.ends'", "'NOPE'"]),
        (
            ".subckt\nD1 a 0 NOPE\n",
            &["missing .SUBCKT name", "'NOPE'"],
        ),
        (
            "D1 a 0 NOPE\n.subckt c p\nR1 p 0 1\n",
            &[".SUBCKT c missing .ENDS", "'NOPE'"],
        ),
        (
            ".model DM D\n.model DM D(BVX=1)\n",
            &["duplicate .MODEL 'DM'", "'BVX'"],
        ),
        (".subckt c p x=1 y\nD1 p 0 NOPE\n.ends\n", &["y", "'NOPE'"]),
        (
            ".subckt c p\n.op\nD1 p 0 NOPE\n.ends\n",
            &["directive '.op' inside a subcircuit", "'NOPE'"],
        ),
        (
            "D1 a 0 NOPE 10a\n",
            &["unclear suffix", "option '10a'", "'NOPE'"],
        ),
        (
            "Q1 a a 0 NOPE 2 3\n",
            &["option '2'", "option '3'", "'NOPE'"],
        ),
        (
            "M1 a a 0 0 NOPE TEMP=1\n",
            &["undefined model 'NOPE'", "option 'TEMP'"],
        ),
        ("X1 a 0 nosub\n", &["undefined subcircuit 'nosub'"]),
    ];
    for (cards, expected) in cases {
        let warnings = netlist_warnings(&format!("* t\nV1 a 0 1\n{cards}"), "a");
        assert_eq!(warnings.len(), expected.len(), "{cards}: {warnings:#?}");
        for (warning, part) in warnings.iter().zip(expected) {
            assert!(warning.contains(part), "{cards}: {warning}");
        }
    }
    // The name of a missing definition gets a hint only if it is elsewhere.
    let plain = netlist_warnings("* t\nX1 a 0 nosub\n", "a");
    assert!(
        plain[0].ends_with("undefined subcircuit 'nosub'"),
        "{plain:?}"
    );
    // An error of the default mode is the last entry.
    assert_eq!(netlist_warnings("+ 1k\nR1 a 0 1\n", "a").len(), 1);
}

#[test]
fn the_command_prints_warnings_beside_an_unchanged_result() {
    let deck = "* t\nV1 a 0 1\nR1 a 0 1k\n.options gmin=1\n.op\n";
    let run = |flags: &[&str], deck: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
            .args(flags)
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
        let output = child.wait_with_output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (
            output.status.success(),
            text(output.stdout),
            text(output.stderr),
        )
    };
    let (success, rows, messages) = run(&[], deck);
    assert!(success);
    assert_eq!(
        messages,
        "spicecraft: warning: <stdin>:4: unsupported directive '.options'\n"
    );
    let clean = run(&[], &deck.replace(".options gmin=1\n", ""));
    assert_eq!(clean, (true, rows, String::new()));
    // Strict mode stops instead, and an import error needs no warnings.
    assert_eq!(run(&["--strict"], deck).1, "");
    let (success, _, messages) = run(&[], &deck.replace(".op", ".if (1)"));
    assert!(!success && !messages.contains("warning"), "{messages}");
}

#[test]
fn a_closed_standard_error_does_not_stop_the_run() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    let deck = "* t\nV1 a 0 5\nR1 a 0 1k\n.options gmin=1\n.op\n";
    let mut input = child.stdin.take().unwrap();
    input.write_all(deck.as_bytes()).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "a\n5e0\n");
}
