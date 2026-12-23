use spice_core::{
    engine::{AnalysisRequest, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document},
};

#[test]
fn prose_before_a_divider_is_metadata_across_parser_paths() {
    for title in [
        "Behavioral feedback via a sense source",
        "Failed solve preserves source value",
        "Failed solve preserves source value.",
        "Voltage divider with equal arms",
        "Resistive divider with equal arms",
        "Filter stage 1",
        "GND bounce",
        "RC to GND",
    ] {
        let deck = format!(
            "\n* Header\n; Comment\n  {title}  \nVIN in 0 10\nRUP in out 1k\nRDOWN out 0 1k\n"
        );
        let document = parse_netlist_document(&deck).unwrap();
        assert_eq!(document.title, title);
        assert_eq!(document.components.len(), 3);
        assert_eq!(document.components[0].name, "VIN");

        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        assert_eq!(session.circuit().name, title);
        assert_eq!(session.circuit().elements().len(), 3);
        session.run(AnalysisRequest::OperatingPoint).unwrap();

        let legacy = assemble_document_with_source_fallback(&NetlistDocument::new(deck)).unwrap();
        assert_eq!(legacy.circuit.elements().len(), 3, "{title}");
    }
}

#[test]
fn titleless_element_syntax_keeps_the_first_component() {
    for first in [
        "Bgain out ref V = {gain * V(in)}",
        "Bload out ref i={V(in)}",
        "Bsrc out ref DC gain",
        "Bexpr out ref V(in) + gain",
        "Bsrc out ref ABS (1)",
        "Fgain out ref Vsense gain",
        "Hgain out ref Vsense {gain}",
        "Egain out ref in ref -1.2e3",
        "Ggain out ref in ref 1m",
        "Rload out ref gain",
        "Cload out ref .1u",
        "Vin positive negative AC 1",
        "Isrc out ref PULSE(0 1 0 1u 1u 1m 2m)",
        "Qamp collector base emitter NPN",
        "Dload out ref DMODEL",
    ] {
        let deck = format!("* A comment\n; More comments\n{first}\n.PARAM GAIN=2\nVsense in 0 3\n");
        let document = parse_netlist_document(&deck).unwrap();
        assert_eq!(document.title, "untitled", "{first}");
        assert_eq!(document.components[0].source_line, first);
        let session = SimulationSession::from_netlist(&deck).unwrap();
        assert_eq!(session.circuit().elements().len(), 2, "{first}");
    }
}

#[test]
fn malformed_behavioral_cards_still_report_errors() {
    for first in [
        "B1 out 0 bogus",
        "Bbad out ref V={missing}",
        "Bbad out ref I = {1+}",
        "Bbad out ref DC",
        "Bbad out ref missing + V(out)",
        "Bbad out ref sin (1 + )",
        "B1 out 0",
        "Bbad out 0",
    ] {
        let deck = format!("{first}\nR1 out 0 1k\n");
        let document = parse_netlist_document(&deck).unwrap();
        assert_eq!(document.title, "untitled", "{first}");
        assert!(parse_netlist(&deck).is_err(), "{first}");
        assert!(SimulationSession::from_netlist(&deck).is_err(), "{first}");
    }
}

#[test]
fn explicit_title_disambiguates_text_that_is_also_a_valid_component() {
    let card = "Fgain out ref Vsense 2";
    let deck = format!(".title {card}\n{card}\nVsense in 0 3\n");
    let circuit = parse_netlist(&deck).unwrap();
    assert_eq!(circuit.name, card);
    assert_eq!(circuit.elements().len(), 2);
}
