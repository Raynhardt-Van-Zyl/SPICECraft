//! The default mode must name every input that it ignores or guesses.
use spice_core::{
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
        "1: the first line 'Resistor in series 5' is read as a card, start a title with .TITLE or '*'",
        "5: unsupported option '2' on 'Q1'",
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
        ["a:1: the first line 'D1 clamp test' is read as the title"]
    );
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
