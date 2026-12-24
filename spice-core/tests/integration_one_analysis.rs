//! Cards that a run would ignore: a second analysis beside `.STEP`, `.IF`
//! and `.GLOBAL`. See integration_several_analyses.rs for the accepted ones.
use spice_core::{
    engine::{AnalysisRequest, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{
        parse_netlist, parse_netlist_document, parse_prepared_netlist,
        parse_prepared_netlist_strict, IncludeSources,
    },
};

const FILE: &str = "one.cir";
const RC: &str = "* t\nV1 in 0 DC 1 AC 1 DISTOF1 1\nR1 in out 1k\nC1 out 0 1n\n";

fn refusal(deck: &str) -> String {
    let session = SimulationSession::from_netlist_strict(deck, FILE);
    let error = session.err().unwrap_or_else(|| panic!("accepted\n{deck}"));
    error.to_string()
}

const ANALYSES: [&str; 11] = [
    ".op",
    ".dc V1 0 1 1",
    ".ac lin 2 1 2",
    ".tran 1n 1u",
    ".trans 1n 1u",
    ".tf V(out) V1",
    ".noise V(out) V1 lin 2 1 2",
    ".disto lin 2 1 2",
    ".sens V(out)",
    ".pz in 0 out 0 vol pz",
    ".OP",
];

#[test]
fn strict_import_refuses_a_second_analysis_only_with_a_step() {
    for card in ANALYSES {
        let name = card.split(' ').next().unwrap();
        for (cards, pair) in [
            (
                format!("{card}\n* x\n.tran 1n\n+ 1u\n"),
                format!("'.tran' follows '{name}'"),
            ),
            (
                format!(".tran 1n 1u\n* x\n{card}\n"),
                format!("'{name}' follows '.tran'"),
            ),
        ] {
            let deck = format!("{RC}{cards}");
            let mut session = SimulationSession::from_netlist_strict(&deck, FILE)
                .unwrap_or_else(|error| panic!("{card}: {error}"));
            // A request for one analysis must not ignore the other silently.
            let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
            assert!(error.contains("2 analyses") && error.contains("run_all"));
            assert_eq!(session.run_all().unwrap().len(), 2);

            let step = ".step temp 0 20 10\n";
            for deck in [format!("{deck}{step}"), format!("{deck}* x\n{step}.op\n")] {
                assert_eq!(
                    refusal(&deck),
                    format!(
                        "Parse error: {FILE}:7: only one analysis can run with .STEP, \
                         {pair} on line 5"
                    )
                );
            }
        }
        // A third card does not change the pair that the message names.
        let deck = format!("{RC}{card}\n.tran 1n 1u\n.op\n.step temp 0 20 10\n");
        assert!(refusal(&deck).contains(&format!("{FILE}:6: ")));
        assert!(refusal(&deck).contains(&format!("'.tran' follows '{name}' on line 5")));

        // The first analysis is the inferred one after compatibility import.
        let mut session = SimulationSession::from_netlist(&format!("{RC}.op\n{card}\n")).unwrap();
        assert_eq!(session.run(AnalysisRequest::Infer).unwrap().kind(), "dc");
    }
}

#[test]
fn a_bare_document_has_no_strict_mark() {
    // The refusal belongs to the prepared netlist. Its document is plain data
    // for either mode, and run_all still runs every card.
    let prepared = parse_prepared_netlist_strict(&format!("{RC}.op\n.tran 1n 1u\n"), FILE);
    let prepared = prepared.unwrap();
    let mut session = SimulationSession::from_document(prepared.document()).unwrap();
    assert_eq!(session.run(AnalysisRequest::Infer).unwrap().kind(), "dc");
    assert_eq!(session.run_all().unwrap().len(), 2);
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    assert!(session.run(AnalysisRequest::Infer).is_err());
}

#[test]
fn steps_and_reports_may_accompany_one_analysis() {
    let step = ".param r=1k\nV1 in 0 1\nR1 in out {r}\nR2 out 0 1k\n.step param r 1k 2k 1k\n";
    for deck in [
        format!("{step}.op\n"),
        format!(".op\n{step}"),
        step.to_string(),
        format!("{RC}.tran 1n 1u\n.meas tran a max V(out)\n.measure tran b min V(out)\n"),
        format!("{RC}.four 1meg V(out)\n.tran 1n 2u\n"),
        format!("{RC}.disto lin 2 1 2\n.print disto V(out)\n"),
    ] {
        let mut session = SimulationSession::from_netlist_strict(&deck, FILE).unwrap();
        session.run(AnalysisRequest::Infer).unwrap();
    }
}

#[test]
fn a_second_analysis_beside_a_step_names_both_places() {
    let mut includes = IncludeSources::new();
    includes.insert("run", "* x\n.ac lin 2 1 2\n").unwrap();
    let deck = format!("{RC}.op\n.inc run\n.step temp 0 20 10\n");
    let session = SimulationSession::from_netlist_strict_with_includes(&deck, FILE, &includes);
    let error = session.err().unwrap().to_string();
    assert!(
        error.starts_with(
            "Parse error: run:2: only one analysis can run with .STEP, '.ac' follows '.op'"
        ),
        "{error}"
    );
    assert!(error.contains("one.cir:5"), "{error}");
}

#[test]
fn every_import_refuses_conditional_and_global_cards() {
    for card in [
        ".if (r>1)",
        ".IF (r>1)",
        ".elseif (r>1)",
        ".else",
        ".endif",
        ".global vdd",
        ".Global vdd",
        ".if(r>1)",
    ] {
        let name = &card[..card.find([' ', '(']).unwrap_or(card.len())];
        for (deck, line) in [
            (format!("* t\nV1 a 0\n+ 1\n{card}\nR1 a 0 1\n.op\n"), 4),
            (
                format!("* t\nV1 a 0 1\nR1 a 0 1\n.subckt cell a\n{card}\n.ends\n"),
                5,
            ),
        ] {
            let expected = format!(
                "Parse error: unsupported directive '{}' on line {line}",
                name.to_uppercase()
            );
            let source = NetlistDocument::new(deck.clone());
            for error in [
                SimulationSession::from_netlist(&deck).err(),
                parse_netlist(&deck).err(),
                parse_netlist_document(&deck).err(),
                parse_prepared_netlist(&deck).err(),
            ] {
                assert_eq!(error.unwrap().to_string(), expected);
            }
            let error = assemble_document_with_source_fallback(&source)
                .err()
                .unwrap();
            assert!(error.to_string().contains(&expected), "{error}");
            assert!(refusal(&deck).contains(&format!("{FILE}:{line}: ")));
        }
    }
    // A continued card is named by its first line.
    let error = parse_netlist("* t\nV1 a 0 1\nR1 a 0 1\n.if (1\n* x\n+ >0)\n.op\n");
    assert!(error.err().unwrap().to_string().ends_with("on line 4"));
    // Text in a comment, a title or a control block is no card.
    let deck = "* .if (1)\n.title .global x\nV1 a 0 1\nR1 a 0 1 ; .if\n.control\n.if\n.endc\n.op\n";
    assert!(parse_netlist(deck).is_ok());
}
