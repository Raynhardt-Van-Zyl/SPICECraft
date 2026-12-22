use spice_core::{
    analysis::TransientAnalysis,
    circuit::{
        elements::{Resistor, SourceWaveform, VoltageSource},
        CurrentControlledSwitch, VoltageControlledSwitch,
    },
    parser::parse_netlist,
};

#[test]
fn test_voltage_controlled_switch_transient_uses_control_voltage() {
    let netlist = r#"
VDD supply 0 DC 5
VCTRL ctrl 0 PULSE(0 5 1u 0 0 5u 10u)
S1 supply out ctrl 0 SWMOD
RLOAD out 0 1k
.MODEL SWMOD SW Ron=10 Roff=1Meg Vt=2.5
"#;

    let circuit = parse_netlist(netlist).unwrap();
    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<VoltageControlledSwitch>()));

    let trans = TransientAnalysis::new(4e-6, 0.5e-6);
    let result = trans.run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap();
    let output = result.node_voltage(out_idx);
    let first_output = output.first().map(|(_, value)| *value).unwrap_or(1.0);
    let last_output = output.last().map(|(_, value)| *value).unwrap_or(0.0);

    assert!(first_output.abs() < 1e-3);
    assert!(
        last_output > 4.0,
        "switch should close after control pulse rises, got {last_output}"
    );
}

#[test]
fn test_current_controlled_switch_transient_uses_voltage_source_current() {
    let netlist = r#"
VDD supply 0 DC 5
VDRIVE drive 0 PULSE(0 1 1u 0 0 5u 10u)
RDRIVE drive sense 1k
VSENSE sense 0 0
W1 supply out VSENSE WIMOD
RLOAD out 0 1k
.MODEL WIMOD CSW Ron=10 Roff=1Meg IT=0.5m
"#;

    let circuit = parse_netlist(netlist).unwrap();
    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<CurrentControlledSwitch>()));

    let trans = TransientAnalysis::new(4e-6, 0.5e-6);
    let result = trans.run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap();
    let output = result.node_voltage(out_idx);
    let first_output = output.first().map(|(_, value)| *value).unwrap_or(1.0);
    let last_output = output.last().map(|(_, value)| *value).unwrap_or(0.0);

    assert!(first_output.abs() < 1e-3);
    assert!(
        last_output > 4.0,
        "current-controlled switch should close after sensed current rises, got {last_output}"
    );
}

#[test]
fn test_sin_source_waveform_is_parsed() {
    let netlist = r#"
V1 input 0 SIN(0 2 1k 1u 0 90)
R1 input 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let source = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<VoltageSource>())
        .expect("voltage source should parse");

    let waveform = source.waveform.as_ref().expect("SIN waveform should parse");
    assert!(matches!(
        waveform,
        SourceWaveform::Sin {
            offset,
            amplitude,
            frequency,
            delay,
            phase_deg,
            ..
        } if (*offset - 0.0).abs() < 1e-12
            && (*amplitude - 2.0).abs() < 1e-12
            && (*frequency - 1000.0).abs() < 1e-12
            && (*delay - 1e-6).abs() < 1e-15
            && (*phase_deg - 90.0).abs() < 1e-12
    ));
    assert!((waveform.value_at(1e-6) - 2.0).abs() < 1e-12);
}

#[test]
fn test_pulse_source_waveform_is_used_in_transient() {
    let netlist = r#"
V1 input 0 PULSE(0 5 1u 0 0 2u 4u)
R1 input 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let trans = TransientAnalysis::new(5e-6, 1e-6);
    let result = trans.run(&circuit).unwrap();

    let input_idx = circuit.get_node_index("input").unwrap() - 1;
    let max_input = result
        .voltages
        .iter()
        .map(|values| values[input_idx])
        .fold(f64::NEG_INFINITY, f64::max);

    assert!(
        max_input > 4.9,
        "pulse source should drive transient input high, got {max_input}"
    );
}

#[test]
fn test_pwl_source_waveform_is_used_in_transient() {
    let netlist = r#"
V1 input 0 PWL(0 0 1u 0 2u 5 4u 5)
R1 input output 1k
C1 output 0 1n
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let source = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<VoltageSource>())
        .expect("voltage source should parse");
    assert!(matches!(source.waveform, Some(SourceWaveform::Pwl { .. })));

    let transient = TransientAnalysis::new(4e-6, 0.5e-6);
    let result = transient.run(&circuit).unwrap();
    let input_idx = circuit.get_node_index("input").unwrap() - 1;
    let first_input = result
        .voltages
        .first()
        .map(|values| values[input_idx])
        .unwrap_or(1.0);
    let last_input = result
        .voltages
        .last()
        .map(|values| values[input_idx])
        .unwrap_or(0.0);

    assert!(first_input.abs() < 1e-9);
    assert!((last_input - 5.0).abs() < 1e-6);
}

#[test]
fn test_pulse_breakpoints_prevent_large_timestep_misses() {
    let netlist = r#"
V1 input 0 PULSE(0 5 1u 0 0 1u 4u)
R1 input 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let trans = TransientAnalysis::new(5e-6, 10e-6);
    let result = trans.run(&circuit).unwrap();

    let input_idx = circuit.get_node_index("input").unwrap() - 1;
    let max_input = result
        .voltages
        .iter()
        .map(|values| values[input_idx])
        .fold(f64::NEG_INFINITY, f64::max);

    assert!(
        max_input > 4.9,
        "breakpoints should prevent missing the pulse high interval, got {max_input}"
    );
}

#[test]
fn test_simple_switch_model_parses_as_static_ron() {
    let netlist = r#"
SW in out SWITCH
.MODEL SWITCH SW Ron=0.1 Roff=1Meg
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let resistor = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Resistor>())
        .expect("simple switch should parse as a static resistor");

    assert!((resistor.value - 0.1).abs() < 1e-12);
}
