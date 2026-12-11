use spice_core::circuit::elements::{CurrentSource, SourceWaveform, VoltageSource};
use spice_core::parser::parse_netlist;

#[test]
fn parser_reads_voltage_source_dc_ac_and_pulse_forms() {
    let circuit = parse_netlist(
        r#"
V1 in 0 DC 5 AC 2 45
V2 pulse 0 PULSE(0 3 1u 1u 1u 2u 10u)
"#,
    )
    .unwrap();

    let sources: Vec<&VoltageSource> = circuit
        .elements()
        .iter()
        .filter_map(|e| e.as_any().downcast_ref::<VoltageSource>())
        .collect();

    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].value, 5.0);
    assert_eq!(sources[0].ac_magnitude, 2.0);
    assert_eq!(sources[0].ac_phase, 45.0);
    assert!(
        matches!(sources[1].waveform, Some(SourceWaveform::Pulse { pulsed, .. }) if pulsed == 3.0)
    );
}

#[test]
fn parser_reads_current_source_dc_value() {
    let circuit = parse_netlist("I1 in 0 DC 1m").unwrap();
    let source = circuit.elements()[0]
        .as_any()
        .downcast_ref::<CurrentSource>()
        .unwrap();
    assert_eq!(source.value, 1e-3);
}
