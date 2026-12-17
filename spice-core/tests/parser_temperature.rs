use spice_core::{
    analysis::{noise::KB, DCAnalysis},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_netlist_full, parse_prepared_netlist},
    SpicError,
};

const CELL: &str = ".TITLE Current-driven diode
I1 0 out 1m
X1 out cell
.SUBCKT cell n
D1 n 0 DM
.ENDS
.MODEL DM D(IS=1e-14 N=1 TNOM=27)
";

fn check_bias(circuit: &Circuit, celsius: f64) {
    assert_eq!(circuit.ambient_temperature_c(), Some(celsius));
    let vt_nom = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
    let ratio = (celsius + 273.15) / 300.15;
    let is = 1e-14 * ratio.powi(3) * (1.11 / vt_nom * (1. - 1. / ratio)).exp();
    let expected = vt_nom * ratio * (1e-3 / is).ln_1p();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let actual = DCAnalysis::new().run(circuit).unwrap()[out];
    assert!((actual - expected).abs() < 2e-6, "{actual} vs {expected}");
}

#[test]
fn ambient_is_a_typed_setting_across_all_assembly_paths() {
    let deck = format!("{CELL}.temp {{BASE + 5}} ; degrees Celsius\n.PARAM BASE=80\n.OP\n");
    let mut document = parse_netlist_document(&deck).unwrap();
    assert_eq!(document.temperature_c, Some(85.0));
    document.source_text.clear();
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    for session in [
        SimulationSession::from_document(&document).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(&deck).unwrap()).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_netlist(&deck).unwrap(),
    ] {
        check_bias(session.circuit(), 85.);
    }
    document.temperature_c = Some(-40.);
    check_bias(&assemble_document(&document).unwrap().circuit, -40.);
    document.temperature_c = Some(f64::NAN);
    assert!(assemble_document(&document).is_err());
}

#[test]
fn legacy_flat_decks_keep_their_temperature_and_respect_typed_overrides() {
    let mut document = NetlistDocument::new("I1 0 out 1m\nD1 out 0\n.TEMP 45\n");
    let assembly = assemble_document_with_source_fallback(&document).unwrap();
    check_bias(&assembly.circuit, 45.);
    document.temperature_c = Some(60.);
    let edited = assemble_document_with_source_fallback(&document).unwrap();
    check_bias(&edited.circuit, 60.);
}

#[test]
fn selected_kelvin_temperature_drives_output_noise() {
    let mut session = SimulationSession::from_netlist(
        "I1 0 out 1m\nR1 out 0 1k\n.NOISE V(out) I1 DEC 1 1 100\n.TEMP -40\n",
    )
    .unwrap();
    let RunOutput::Noise { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected output voltage noise");
    };
    let expected = (4.0 * KB * 233.15 * 1000.0).sqrt();
    assert_eq!(results.len(), 3);
    for point in results {
        assert!((point.total_noise / expected - 1.0).abs() < 1e-8);
    }
}

#[test]
fn invalid_temperature_cards_cannot_fall_back_to_nominal() {
    for card in [
        ".TEMP",
        ".TEMP; comment",
        ".TEMP -273.15",
        ".TEMP -274",
        ".TEMP NaN",
        ".TEMP {missing}",
        ".TEMP V(out)",
        ".TEMP TIME",
        ".TEMP 25 -40",
        ".TEMP 25 85",
        ".TEMP 25\n.TEMP 25",
        ".SUBCKT local x\n.TEMP 30\n.ENDS",
    ] {
        let deck = format!("{CELL}{card}\n");
        assert!(
            matches!(parse_netlist(&deck), Err(SpicError::Parse(message)) if message.contains(".TEMP")),
            "{card}"
        );
    }
    assert_eq!(parse_netlist(CELL).unwrap().ambient_temperature_c(), None);
}

#[test]
fn parameter_sweeps_must_not_freeze_a_temperature_expression() {
    let run = |temp: &str| {
        let deck =
            format!("V1 in 0 1\nR1 in 0 {{N}}\n.PARAM N=10\n.STEP PARAM N 10 20 5\n.TEMP {temp}\n");
        SimulationSession::from_netlist(&deck)
            .unwrap()
            .run(AnalysisRequest::Infer)
    };
    assert!(matches!(
        run("25").unwrap(),
        RunOutput::ParameterSweep { .. }
    ));
    assert!(matches!(run("{N}"), Err(SpicError::Analysis(message)) if message.contains(".TEMP")));
}
