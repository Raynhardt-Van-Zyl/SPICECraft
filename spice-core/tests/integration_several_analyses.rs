//! Several analyses of one deck. Each result must equal the result of a deck
//! with only that analysis, whatever ran before it.
use spice_core::{
    engine::{real_node_value, AnalysisRequest, DeckRun, RunOutput, SimulationSession},
    export::write_csv,
    parser::parse_netlist_full,
    SpicError,
};
use std::ops::ControlFlow::{Break, Continue};

// A diode, a switch with a hold band, stored charge and an initial voltage.
// A sweep of the supply, of a resistor or of the temperature that did not
// restore its target would change every later result.
const SHARED: &str = "* Shared circuit
V1 in 0 DC 1.5 AC 1 SIN(1.5 1 200k)
R1 in out 1k TC1=2m
D1 out 0 DM
C1 out 0 1n
Rs sw in 2k
S1 sw 0 out 0 SM
.ic V(out)=0.1
.model DM D(IS=1e-14 TT=5n)
.model SM SW(RON=1k ROFF=1Meg VT=.6 VH=.1)
";
const LINEAR: &str = "* Shared linear circuit
V1 in 0 DC 1 AC 1 DISTOF1 1
R1 in out 1k TC1=2m
C1 out 0 1n
.ic V(out)=0.1
";

const CARDS: [&str; 12] = [
    ".op",
    ".dc V1 3 0 -.5",
    ".dc R1 500 2k 500",
    ".dc temp -40 125 55",
    ".dc V1 0 3 1 temp 0 100 50",
    ".dc temp 0 100 50 R1 1k 2k 1k",
    ".ac dec 3 1k 1Meg",
    ".tran 20n 2u",
    ".tran 20n 1u uic",
    ".tf V(out) V1",
    ".sens V(out)",
    ".sens I(V1)",
];
const LINEAR_CARDS: [&str; 7] = [
    ".noise V(out) V1 dec 2 1k 100k",
    ".disto lin 2 1k 2k",
    ".pz in 0 out 0 vol pz",
    ".dc temp 0 100 50",
    ".sens V(out)",
    ".tran 20n 1u uic",
    ".ac lin 3 1k 2k",
];

fn session(deck: &str) -> SimulationSession {
    SimulationSession::from_netlist(deck).unwrap_or_else(|error| panic!("{error}\n{deck}"))
}

// The CSV recovers each exported f64 exactly.
fn csv(output: &RunOutput) -> String {
    let mut bytes = Vec::new();
    write_csv(&mut bytes, output).unwrap();
    String::from_utf8(bytes).unwrap()
}

fn text(result: &spice_core::Result<RunOutput>) -> String {
    match result {
        Ok(output) => csv(output),
        Err(error) => format!("failed: {error}"),
    }
}

fn alone(circuit: &str, cards: &str) -> String {
    text(&session(&format!("{circuit}{cards}\n")).run(AnalysisRequest::Infer))
}

fn check_together(circuit: &str, cards: &[&str], expected: &[&String]) {
    let runs = session(&format!("{circuit}{}\n", cards.join("\n")))
        .run_all()
        .unwrap();
    assert_eq!(runs.len(), cards.len());
    for (index, run) in runs.iter().enumerate() {
        let name = cards[index].split(' ').next().unwrap().to_uppercase();
        assert_eq!(run.analysis.number(), index + 1);
        assert_eq!(run.analysis.count(), cards.len());
        assert_eq!(run.analysis.directive(), name);
        assert_eq!(
            &text(&run.result),
            expected[index],
            "{} in {cards:?}",
            index + 1
        );
    }
}

#[test]
fn every_ordered_pair_equals_the_analyses_alone() {
    for (circuit, cards) in [(SHARED, &CARDS[..]), (LINEAR, &LINEAR_CARDS[..])] {
        let expected: Vec<_> = cards.iter().map(|card| alone(circuit, card)).collect();
        for (card, text) in cards.iter().zip(&expected) {
            assert!(!text.starts_with("failed"), "{card}: {text}");
        }
        for first in 0..cards.len() {
            for second in 0..cards.len() {
                check_together(
                    circuit,
                    &[cards[first], cards[second]],
                    &[&expected[first], &expected[second]],
                );
            }
        }
        let mut all: Vec<_> = cards.iter().copied().zip(&expected).collect();
        for _ in 0..2 {
            let (cards, expected): (Vec<_>, Vec<_>) = all.iter().copied().unzip();
            check_together(circuit, &cards, &expected);
            all.reverse();
        }
    }
}

#[test]
fn a_failure_after_changing_the_circuit_leaves_the_later_analyses_alone() {
    // Each sweep solves some points before the resistance is zero.
    for failing in [
        ".dc R1 -1k 1k 500",
        ".dc temp 0 50 50 R1 -1k 1k 1k",
        ".dc R1 -1k 1k 1k temp 0 50 50",
    ] {
        let failure = alone(LINEAR, failing);
        assert!(failure.starts_with("failed"), "{failing}: {failure}");
        for card in [".op", ".tran 20n 1u", ".ac lin 3 1k 2k"] {
            let expected = alone(LINEAR, card);
            check_together(
                LINEAR,
                &[card, failing, card],
                &[&expected, &failure, &expected],
            );
        }
    }
}

#[test]
fn one_deck_gives_the_bias_the_response_and_the_charging_curve() {
    // R C = 1 µs. The output follows 1 - exp(-t / RC) from a discharged
    // capacitor and 1 / (1 + j ω RC) from a source of 1 V.
    let deck = "* RC\nV1 in 0 DC 2 AC 1\nR1 in out 1k\nC1 out 0 1n\n\
                .op\n.ac lin 1 159154.943091895 1Meg\n.tran 1n 3u 0 2n uic\n.end\n";
    let mut session = session(deck);
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let runs = session.run_all().unwrap();
    let [bias, response, charge] = runs.as_slice() else {
        panic!("expected three results")
    };
    let Ok(RunOutput::OperatingPoint { voltages, .. }) = &bias.result else {
        panic!("expected an operating point")
    };
    let value = real_node_value(session.circuit(), voltages, "out").unwrap();
    assert!((value - 2.).abs() < 1e-8);
    let Ok(RunOutput::Ac { results, .. }) = &response.result else {
        panic!("expected a frequency response")
    };
    let value = results[0].voltages[out];
    assert!((value.re - 0.5).abs() < 1e-8 && (value.im + 0.5).abs() < 1e-8);
    let Ok(RunOutput::Transient { result, .. }) = &charge.result else {
        panic!("expected a transient")
    };
    assert_eq!(result.time_points.last(), Some(&3e-6));
    for (time, voltages) in result.time_points.iter().zip(&result.voltages) {
        let expected = -2. * (-time / 1e-6).exp_m1();
        assert!((voltages[out] - expected).abs() < 2e-3, "{time}");
    }
}

#[test]
fn each_report_goes_to_every_analysis_of_its_type() {
    let circuit = "* Reports\nV1 in 0 DC 1 AC 1 PWL(0 -1 1u 1)\nR1 in out 1k\nR2 out 0 1k\n";
    let deck = format!(
        "{circuit}.meas tran top MAX V(out)\n.op\n.tran 10n 2u\n.meas dc end FIND V(out) AT=4\n\
         .ac lin 2 1k 2k\n.dc V1 0 4 1\n.tran 10n 1u\n.measure ac gain MIN VM(out)\n\
         .meas tran low MIN V(out)\n"
    );
    let runs = session(&deck).run_all().unwrap();
    let names: Vec<_> = runs.iter().map(|run| run.analysis.to_string()).collect();
    assert_eq!(
        names,
        [
            "analysis 1 of 5 (.OP)",
            "analysis 2 of 5 (.TRAN)",
            "analysis 3 of 5 (.AC)",
            "analysis 4 of 5 (.DC)",
            "analysis 5 of 5 (.TRAN)"
        ]
    );
    let counts: Vec<_> = runs.iter().map(|run| run.analysis.cards().len()).collect();
    assert_eq!(counts, [1, 3, 2, 2, 3]);
    let check = |run: &DeckRun, expected: &[(&str, f64)]| {
        let Ok(RunOutput::Measurements { results, .. }) = &run.result else {
            panic!("expected measurements from {}", run.analysis)
        };
        assert_eq!(results.len(), expected.len());
        for (result, (name, value)) in results.iter().zip(expected) {
            assert_eq!(&result.name, name);
            assert!(
                (result.value - value).abs() < 1e-8,
                "{name}: {}",
                result.value
            );
        }
    };
    check(&runs[1], &[("top", 0.5), ("low", -0.5)]);
    check(&runs[2], &[("gain", 0.5)]);
    check(&runs[3], &[("end", 2.)]);
    check(&runs[4], &[("top", 0.5), ("low", -0.5)]);

    let deck = format!("{circuit}.op\n.four 1Meg V(out)\n.tran 10n 2u\n.ac lin 2 1k 2k\n");
    let runs = session(&deck).run_all().unwrap();
    let spectrum = alone(circuit, ".tran 10n 2u\n.four 1Meg V(out)");
    assert!(spectrum.starts_with("Harmonic,"));
    assert_eq!(text(&runs[1].result), spectrum);

    // Without the card, both sweeps would use the node 'out'.
    let cards = [".disto lin 2 1k 2k", ".op", ".disto dec 2 1k 100k"];
    let print = ".print disto V(in)";
    for deck in [
        format!("{LINEAR}{print}\n{}\n", cards.join("\n")),
        format!("{LINEAR}{}\n{print}\n", cards.join("\n")),
    ] {
        let mut strict = SimulationSession::from_netlist_strict(&deck, "disto.cir").unwrap();
        for runs in [session(&deck).run_all().unwrap(), strict.run_all().unwrap()] {
            assert_eq!(runs.len(), 3);
            for index in [0, 2] {
                let expected = alone(LINEAR, &format!("{}\n{print}", cards[index]));
                assert_ne!(expected, alone(LINEAR, cards[index]));
                assert_eq!(text(&runs[index].result), expected);
            }
        }
    }
}

#[test]
fn the_default_import_runs_a_card_after_the_end() {
    let deck = format!("{LINEAR}.op\n.end\n.tf V(out) V1\n");
    let runs = session(&deck).run_all().unwrap();
    let names: Vec<_> = runs.iter().map(|run| run.analysis.directive()).collect();
    assert_eq!(names, [".OP", ".TF"]);
    let mut strict = SimulationSession::from_netlist_strict(&deck, "end.cir").unwrap();
    assert_eq!(strict.run_all().unwrap().len(), 1);
}

#[test]
fn a_report_without_its_analysis_stops_the_deck() {
    for (cards, message) in [
        (
            ".op\n.ac lin 2 1 2\n.meas tran x MAX V(out)",
            ".MEAS 'x' needs .TRAN",
        ),
        (
            ".op\n.tran 1n 1u\n.meas ac x MAX V(out)",
            ".MEAS 'x' needs .AC",
        ),
        (
            ".op\n.tran 1n 1u\n.meas dc x MAX V(out)",
            ".MEAS 'x' needs .DC",
        ),
        (".op\n.ac lin 2 1 2\n.four 1Meg V(out)", ".FOUR needs .TRAN"),
        (
            ".op\n.tran 1n 1u\n.meas noise x MAX V(out)",
            "only TRAN, AC and DC",
        ),
    ] {
        let error = session(&format!("{LINEAR}{cards}\n"))
            .run_all()
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn decks_with_one_analysis_or_a_step_give_one_result() {
    let step = "* Step\n.param r=1k\nV1 in 0 1\nR1 in out {r}\nR2 out 0 1k\n";
    for (deck, name) in [
        (format!("{step}.step param r 1k 2k 1k\n.op\n"), ".STEP"),
        (format!("{step}.op\n.step temp 0 20 10\n"), ".STEP"),
        (step.to_string(), ".OP"),
        (
            format!("{step}.dc V1 0 1 1\n.meas dc x MAX V(out)\n"),
            ".DC",
        ),
    ] {
        let runs = session(&deck).run_all().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].analysis.directive(), name);
        let inferred = session(&deck).run(AnalysisRequest::Infer).unwrap();
        assert_eq!(csv(runs[0].result.as_ref().unwrap()), csv(&inferred));
    }
    // The default import accepts a step beside another analysis. Then the
    // only result is the refusal to step it.
    let deck = format!("{step}.op\n.ac lin 2 1 2\n.step param r 1k 2k 1k\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let runs = session.run_all().unwrap();
    assert_eq!(runs.len(), 1);
    let error = runs[0].result.as_ref().unwrap_err().to_string();
    assert!(error.contains("operating-point analysis only"), "{error}");
}

#[test]
fn a_visit_shows_one_analysis_at_a_time_and_restores_the_deck() {
    let deck = format!("{LINEAR}.op\n.dc V1 0 2 1\n.ac lin 2 1k 2k\n");
    let mut session = session(&deck);
    let mut seen = Vec::new();
    let flow = session
        .visit_analyses(|analysis, session| {
            assert_eq!(session.analyses().len(), 1);
            session.run(AnalysisRequest::Infer)?;
            seen.push(analysis.number());
            Ok(if seen.len() == 2 {
                Break(())
            } else {
                Continue(())
            })
        })
        .unwrap();
    assert_eq!((flow, seen), (Break(()), vec![1, 2]));
    assert_eq!(session.analyses().len(), 3);

    let error = session.visit_analyses(|_, _| Err(SpicError::SingularMatrix));
    assert!(matches!(error, Err(SpicError::SingularMatrix)));
    assert_eq!(session.analyses().len(), 3);
    assert_eq!(session.run_all().unwrap().len(), 3);

    // Sessions without a prepared netlist run every analysis too.
    let mut parsed = SimulationSession::from_parsed(parse_netlist_full(&deck).unwrap()).unwrap();
    for (run, expected) in parsed
        .run_all()
        .unwrap()
        .iter()
        .zip(session.run_all().unwrap())
    {
        assert_eq!(text(&run.result), text(&expected.result));
    }
}

#[test]
fn a_malformed_card_stops_a_deck_of_the_default_import() {
    // The parser keeps this error for later, since the deck has a parameter.
    let deck = "* t\n.param r=1k\nV1 a 0 1\nR1 a 0 {r}\n.op\n.tran 1n\n.dc V1 0 1 1\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let error = session.run_all().unwrap_err().to_string();
    assert!(error.to_uppercase().contains("TRAN"), "{error}");
}
