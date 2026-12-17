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

#[test]
fn invalid_supply_specs_keep_the_source_name_and_error() {
    for source in [
        "V1 in 0 DC",
        "I1 in 0 AC",
        "V1 in 0 DC 5 AC",
        "I1 in 0 DC {missing}",
        "V1 in 0 AC 1e999",
        "I1 in 0 1m bogus",
        "V1 in 0 SIN(0 1)",
        "V1 in 0 SIN(1e308 1e308 1k 1u 0 90)",
        "V1 in 0 PWL(0 3 1m)",
        "I1 in 0 PULSE(0 1",
    ] {
        let deck = format!("* bad source\n{source}\nR1 in 0 1k\n");
        let error = parse_netlist(&deck).err().expect(source);
        assert!(error.to_string().contains(&source[..2]), "{error}");

        let nested = format!("* bad source\n.SUBCKT src in\n{source}\n.ENDS\nX1 in src\n");
        let error = parse_netlist(&nested).err().expect(source);
        assert!(
            error.to_string().contains(&format!("X1.{}", &source[..2])),
            "{error}"
        );
    }
}

#[test]
fn dc_ac_and_waveform_are_independent_regardless_of_order() {
    for args in [
        "DC 4 AC 2 45 SIN(0 1 1k)",
        "SIN(0 1 1k) AC 2 45 DC 4",
        "4 SIN(0 1 1k) AC 2 45",
    ] {
        let circuit = parse_netlist(&format!("V1 out 0 {args} ; comment")).unwrap();
        let source = circuit.elements()[0]
            .as_any()
            .downcast_ref::<VoltageSource>()
            .unwrap();
        assert_eq!(
            (source.value, source.ac_magnitude, source.ac_phase),
            (4., 2., 45.)
        );
        assert_eq!(source.waveform.as_ref().unwrap().value_at(0.00025), 1.);
    }
}

#[test]
fn implicit_pwl_bias_uses_the_first_voltage_instead_of_the_timestamp() {
    let circuit = parse_netlist("V1 out 0 AC 2 PWL(0 4 1m 5)").unwrap();
    let source = circuit.elements()[0]
        .as_any()
        .downcast_ref::<VoltageSource>()
        .unwrap();
    assert_eq!(source.value, 4.);
    assert_eq!(source.ac_magnitude, 2.);
}

#[test]
fn sine_bias_tracks_elapsed_time_for_zero_and_negative_delays() {
    let circuit =
        parse_netlist("V1 now 0 AC 3 45 SIN(2 3 1k 0 1k 30)\nI1 0 early SIN(2 3 1k -100u 1k 30)")
            .unwrap();
    let v = circuit.elements()[0]
        .as_any()
        .downcast_ref::<VoltageSource>()
        .unwrap();
    let i = circuit.elements()[1]
        .as_any()
        .downcast_ref::<CurrentSource>()
        .unwrap();
    assert_eq!((v.ac_magnitude, v.ac_phase), (3., 45.));
    assert!((v.value - 3.5).abs() < 1e-14);
    let expected = 2. + 3. * (-0.1_f64).exp() * 66_f64.to_radians().sin();
    assert!((i.value - expected).abs() < 1e-14);
}
