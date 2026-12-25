//! Couplings that are valid in pairs but impossible together. Strict import
//! refuses them, the default mode still runs and warns.
use spice_core::{
    engine::SimulationSession,
    parser::{netlist_warnings, IncludeSources},
    SpicError,
};
use std::{
    io::Write,
    process::{Command, Stdio},
};

/// Coils L1, L2 and so on, each with a resistor. The K cards start on the
/// line after 2 + 2 * coils.
fn deck(coils: usize, cards: &str) -> String {
    let mut deck = String::from("* t\nI1 0 n1 1m\n");
    for coil in 1..=coils {
        deck.push_str(&format!(
            "L{coil} n{coil} 0 {coil}m\nR{coil} n{coil} 0 1k\n"
        ));
    }
    deck + cards + "\n.tran 1u 10u\n"
}

fn refusal(deck: &str) -> Option<String> {
    match SimulationSession::from_netlist_strict(deck, "t.cir") {
        Ok(_) => None,
        Err(SpicError::Parse(message)) => Some(message),
        Err(error) => panic!("{error}\n{deck}"),
    }
}

/// Strict import gives the first warning of the default mode as its error.
#[track_caller]
fn check(deck: &str, expected: &[&str]) {
    SimulationSession::from_netlist(deck).unwrap();
    assert_eq!(netlist_warnings(deck, "t.cir"), expected, "{deck}");
    assert_eq!(
        refusal(deck).as_deref(),
        expected.first().copied(),
        "{deck}"
    );
}

/// A K card for each pair of coils.
fn all_pairs(coils: usize, coefficient: impl Fn(usize, usize) -> String) -> String {
    let pairs = (1..=coils).flat_map(|a| (a + 1..=coils).map(move |b| (a, b)));
    let cards = pairs.map(|(a, b)| format!("K{a}_{b} L{a} L{b} {}", coefficient(a, b)));
    cards.collect::<Vec<_>>().join("\n")
}

#[test]
fn an_impossible_set_is_refused_at_its_last_card() {
    for cards in [
        "K1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3\n+ -.9",
        "K1 L1 L2 .9\nK2 L2 L3 .9\nk3 l3 l1\n+ {0 -\n+ .9}",
        ".param k=.9\nK1 L1 L2 {k}\nK2 L2 L3 {k}\nK3 L1 L3 {-k}",
    ] {
        let name = if cards.contains("k3") { "k3" } else { "K3" };
        let expected = format!(
            "t.cir:12: the couplings 'K1', 'K2' and '{name}' of the coils 'L1', 'L2' and 'L3' \
             are impossible together, with the others '{name}' must be between 0.62 and 1"
        );
        check(&deck(3, cards), &[&expected]);
    }
}

#[test]
fn a_pair_without_a_card_counts_as_zero() {
    check(
        &deck(3, "K1 L1 L2 .9\nK2 L2 L3 .9"),
        &[
            "t.cir:10: the couplings 'K1' and 'K2' of the coils 'L1', 'L2' and 'L3' are \
           impossible together, without a K card 'L1' and 'L3' have the coupling 0, but it must \
           be between 0.62 and 1",
        ],
    );
    check(
        &deck(3, "K1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 0"),
        &[
            "t.cir:11: the couplings 'K1', 'K2' and 'K3' of the coils 'L1', 'L2' and 'L3' are \
           impossible together, with the others 'K3' must be between 0.62 and 1",
        ],
    );
    check(
        &deck(4, "K1 L1 L2 .7\nK2 L2 L3 .7\nK3 L3 L4 .7"),
        &[
            "t.cir:13: the couplings 'K1', 'K2' and 'K3' of the coils 'L1', 'L2', 'L3' and 'L4' \
           are impossible together, 3 pairs of these coils have no K card, which means 0",
        ],
    );
}

#[test]
fn possible_couplings_are_accepted_up_to_the_limit() {
    let is_reversed = |coil: usize| coil == 2 || coil == 5;
    let mut accepted = vec![
        all_pairs(6, |_, _| "1".into()),
        all_pairs(6, |_, _| "0.9999999999".into()),
        all_pairs(6, |a, b| {
            if is_reversed(a) == is_reversed(b) {
                "1".into()
            } else {
                "-1".into()
            }
        }),
        // Three coils at 120 degrees, and four with the same negative value.
        all_pairs(3, |_, _| "-.5".into()),
        all_pairs(4, |_, _| "{-1/3}".into()),
        // Values with 15 decimals.
        "K1 L1 L2 1\nK2 L2 L3 1\nK3 L1 L3 .999999999999999".into(),
        "K1 L1 L2 .707106781186548\nK2 L2 L3 .707106781186548".into(),
        "K1 L1 L2 {sqrt(.5)}\nK2 L2 L3 {sqrt(.5)}".into(),
        "K1 L1 L2 .998592\nK2 L2 L3 .993567\nK3 L1 L3 .997932".into(),
    ];
    for (a, b) in [
        (".9", ".8"),
        ("1", ".3"),
        (".1", "-.7"),
        ("1", "-.9999999999"),
    ] {
        accepted.push(format!(
            ".param a={a} b={{{b}}}\nK1 L1 L2 {{a}}\nK2 L2 L3 {{b}}\nK3 L1 L3 {{a*b}}"
        ));
    }
    for cards in accepted {
        check(&deck(6, &cards), &[]);
    }
}

/// These have fewer decimals than the values that were meant. The runs of the
/// second and third one grow to more than 1e30 V.
#[test]
fn rounded_coefficients_need_more_decimals() {
    let limited = |cards: &str, limit: &str| {
        let message = refusal(&deck(3, cards)).unwrap();
        let end = ". A small change makes them possible, so write 16 decimals or an expression \
                   such as {sqrt(.5)}";
        assert!(message.ends_with(&format!("{limit}{end}")), "{message}");
        assert_eq!(netlist_warnings(&deck(3, cards), "t.cir"), [message]);
    };
    let three = |a: &str, b: &str, c: &str| format!("K1 L1 L2 {a}\nK2 L2 L3 {b}\nK3 L1 L3 {c}");
    limited(&three("1", "1", ".99999999999999"), "'K3' must be 1");
    limited(&three("1", "1", ".9999999999"), "'K3' must be 1");
    limited(
        "K1 L1 L2 .7071067812\nK2 L2 L3 .7071067812",
        "but it must be between 0.000001 and 1",
    );
    limited(
        "K1 L1 L2 .71\nK2 L2 L3 .71",
        "but it must be between 0.0082 and 1",
    );
    limited(&three("1", "-.3", "-.30001"), "'K3' must be -0.3");
    limited(
        &three(".999", ".994", ".998"),
        "'K3' must be between 0.988116 and 0.997896",
    );
    let third = "-.5000000001";
    limited(
        &three(third, third, third),
        "'K3' must be between -0.499999 and 1",
    );
    // Far from any possible values, the advice would not help.
    let message = refusal(&deck(3, &three(".9", ".9", ".3"))).unwrap();
    assert!(message.ends_with("must be between 0.62 and 1"), "{message}");
}

/// The first four coils are possible, whatever the order of their cards.
#[test]
fn the_order_of_the_cards_does_not_matter() {
    let cards = all_pairs(4, |_, _| ".9".into());
    let mut cards: Vec<_> = cards.lines().rev().collect();
    cards.push("K9 L4 L5 .9");
    check(
        &deck(5, &cards.join("\n")),
        &[
            "t.cir:19: the couplings 'K1_4' and 'K9' of the coils 'L1', 'L4' and 'L5' are \
           impossible together, without a K card 'L1' and 'L5' have the coupling 0, but it must \
           be between 0.62 and 1",
        ],
    );
}

#[test]
fn only_the_cards_of_the_set_are_named() {
    // Each group of coils has its own message. L4 and L8 belong to no set, and
    // the last group is possible.
    let cards = "K34 L3 L4 .1\nK1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 -.9\n\
                 K5 L5 L6 .8\nK6 L6 L7 .8\nK7 L5 L7 0\nK8 L7 L8 .2\n\
                 K9 L9 L10 .9\nK10 L10 L11 .9\nK11 L9 L11 .9";
    check(
        &deck(11, cards),
        &[
            "t.cir:28: the couplings 'K1', 'K2' and 'K3' of the coils 'L1', 'L2' and 'L3' are \
             impossible together, with the others 'K3' must be between 0.62 and 1",
            "t.cir:31: the couplings 'K5', 'K6' and 'K7' of the coils 'L5', 'L6' and 'L7' are \
             impossible together, with the others 'K7' must be between 0.28 and 1",
        ],
    );
    // No three of these are impossible.
    let four = "K5 L1 L5 .1\nK6 L2 L5 .1\n".to_owned() + &all_pairs(4, |_, _| "-.4".into());
    check(
        &deck(5, &four),
        &[
            "t.cir:20: the couplings 'K1_2', 'K1_3', 'K1_4', 'K2_3', 'K2_4' and 'K3_4' of the \
           coils 'L1', 'L2', 'L3' and 'L4' are impossible together",
        ],
    );
}

/// L4 to L7 are impossible too, and the search meets them first.
#[test]
fn the_first_three_coils_are_named_before_other_sets() {
    let others = [(4, 5), (4, 6), (4, 7), (5, 6), (5, 7), (6, 7)]
        .map(|(a, b)| format!("K{a}_{b} L{a} L{b} -.4"))
        .join("\n");
    for others in [&others, "K6 L4 L5 .9\nK7 L5 L6 .9\nK8 L6 L7 .1"] {
        let cards = format!("{others}\nK1 L1 L2 .9\nK2 L2 L3 .9\nK34 L3 L4 .1");
        let line = 18 + others.lines().count();
        let expected = format!(
            "t.cir:{line}: the couplings 'K1' and 'K2' of the coils 'L1', 'L2' and 'L3' are \
             impossible together, without a K card 'L1' and 'L3' have the coupling 0, but it \
             must be between 0.62 and 1"
        );
        check(&deck(7, &cards), &[&expected]);
    }
}

/// No three of them are impossible, L1, L3 and L4 only if the coupling of L2
/// and L4 were that of L3 and L4.
#[test]
fn four_coils_with_missing_cards_are_named() {
    check(
        &deck(4, "K1 L1 L2 .1\nK2 L1 L3 .7\nK3 L1 L4 .7\nK4 L2 L4 -.5"),
        &[
            "t.cir:14: the couplings 'K1', 'K2', 'K3' and 'K4' of the coils 'L1', 'L2', 'L3' and \
           'L4' are impossible together, 2 pairs of these coils have no K card, which means 0",
        ],
    );
}

/// Its coils have the same names, but no call uses them.
#[test]
fn a_definition_with_the_same_names_is_not_blamed() {
    let cards = ".subckt spare a\nL1 a 0 1m\nL3 b 0 1m\nK3 L1 L3 .5\n.ends\n\
                 K1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 -.9";
    check(
        &deck(3, cards),
        &[
            "t.cir:16: the couplings 'K1', 'K2' and 'K3' of the coils 'L1', 'L2' and 'L3' are \
           impossible together, with the others 'K3' must be between 0.62 and 1",
        ],
    );
}

#[test]
fn a_large_set_is_listed_in_part() {
    let message = refusal(&deck(5, &all_pairs(5, |_, _| "-.3".into()))).unwrap();
    assert!(
        message.contains("'K3_4', 'K3_5' and 'K4_5' of the coils"),
        "{message}"
    );
    let message = refusal(&deck(12, &all_pairs(12, |_, _| "-.1001".into()))).unwrap();
    assert!(
        message.contains(" and 45 more of the coils 'L"),
        "{message}"
    );
    assert!(
        message.contains(" and 1 more are impossible together"),
        "{message}"
    );
}

#[test]
fn an_included_card_names_its_source() {
    let mut includes = IncludeSources::new();
    includes
        .insert(
            "k.inc",
            "* couplings\nK1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 -.9\n",
        )
        .unwrap();
    let deck = deck(3, ".include k.inc");
    let session = SimulationSession::from_netlist_strict_with_includes(&deck, "t.cir", &includes);
    let error = session.err().unwrap().to_string();
    assert!(
        error.contains("k.inc:4: the couplings 'K1', 'K2' and 'K3'"),
        "{error}"
    );
    assert!(error.ends_with("(included from t.cir:9)"), "{error}");
}

/// These cards already had an error of their own.
#[test]
fn a_card_that_is_wrong_by_itself_keeps_its_message() {
    let set = "K1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 -.9\n";
    for (card, reason) in [
        ("K4 L1 L9 .5", "unknown inductor 'L9'"),
        ("K4 L1 L1 .5", "cannot couple to itself"),
        ("K4 L3 L1 .5", "duplicate coupling"),
    ] {
        let deck = deck(3, &format!("{set}{card}"));
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir");
        let error = error.err().unwrap().to_string();
        assert!(
            error.contains("t.cir:12: ") && error.contains(reason),
            "{error}"
        );
    }
}

/// The default mode reports only this fault too.
#[test]
fn an_incomplete_coil_comes_before_an_impossible_set() {
    let deck = deck(4, "K1 L1 L2 .9\nK2 L2 L3 .9").replace("L4 n4 0", "L4 0");
    for error in [
        SimulationSession::from_netlist_strict(&deck, "t.cir").err(),
        SimulationSession::from_netlist_named(&deck, "t.cir").err(),
    ] {
        let error = error.unwrap().to_string();
        assert!(
            error.contains("t.cir:9: 'L4' expects at least 4 fields"),
            "{error}"
        );
    }
}

/// So one check at import is enough. A sweep that learns to change a K card
/// needs a check of each step.
#[test]
fn no_step_changes_a_coefficient() {
    let cards = ".param k=.5\nK1 L1 L2 {k}\nK2 L2 L3 .9\nK3 L1 L3 .5";
    let deck = deck(3, cards).replace(".tran 1u 10u", ".op\n.step param k -.9 .9 .9");
    let error = SimulationSession::from_netlist_strict(&deck, "t.cir")
        .and_then(|mut session| session.run(spice_core::engine::AnalysisRequest::Infer))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("does not support component 'K1'"), "{error}");
}

/// Exit code, output and errors of the command.
fn run(deck: &str, options: &[&str]) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(options)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = command.stdin.take().unwrap();
    input.write_all(deck.as_bytes()).unwrap();
    drop(input);
    let output = command.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn the_command_warns_and_runs_unless_it_is_strict() {
    let deck = deck(3, "K1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 -.9");
    let run = |options: &[&str]| run(&deck, options);
    let (code, csv, warning) = run(&[]);
    assert_eq!(code, Some(0), "{warning}");
    assert!(csv.lines().count() > 2, "{csv}");
    assert!(
        warning.starts_with("spicecraft: warning: <stdin>:11: the couplings 'K1', 'K2' and 'K3'"),
        "{warning}"
    );
    assert_eq!(warning.lines().count(), 1, "{warning}");
    let (code, csv, error) = run(&["--strict"]);
    assert_eq!((code, csv.as_str()), (Some(1), ""));
    assert!(
        error.starts_with("spicecraft: Parse error: <stdin>:11: the couplings 'K1', 'K2' and 'K3'"),
        "{error}"
    );
}

/// The circuit and the voltage in the changelog. The default mode still runs it.
#[test]
fn a_run_with_impossible_couplings_gives_any_voltage() {
    let deck = "* t\nV1 in 0 PULSE(0 1 0 1n 1n 1 2)\nR0 in a 10\n\
                L1 a 0 1m\nL2 b 0 1m\nL3 c 0 1m\nR2 b 0 1k\nR3 c 0 1k\n\
                K1 L1 L2 .9\nK2 L2 L3 .9\nK3 L1 L3 -.9\n.tran 1u 50u\n";
    let (code, csv, _) = run(deck, &[]);
    assert_eq!(code, Some(0));
    let last = csv.trim_end().rsplit(',').next().unwrap();
    assert!(last.parse::<f64>().unwrap() > 1e12, "{last}");
}

/// The last coil of this star needs more work than the limit.
#[test]
fn a_check_that_is_too_much_work_is_not_silent() {
    let star = |coefficient: &str| {
        let mut deck = String::from("* t\nI1 0 n 1m\nL1 n 0 1m\n");
        for coil in 2..=64_000 {
            deck.push_str(&format!(
                "L{coil} n 0 1m\nK{coil} L1 L{coil} {coefficient}\n"
            ));
        }
        refusal(&(deck + ".op\n"))
    };
    // Weak couplings need no factorization.
    assert_eq!(star(".003"), None);
    assert_eq!(
        star(".005").unwrap(),
        "t.cir:128001: the check for impossible couplings is not complete, the 64000 coupled \
         coils with 'L1' are too many and later ones are not checked"
    );
}
