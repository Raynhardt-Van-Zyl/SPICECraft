use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, DCSweepAnalysis, TransientAnalysis},
    circuit::elements::{Resistor, VoltageSource},
    parser::{parse_netlist, parse_netlist_full, AnalysisDirective},
};

#[test]
fn test_rc_circuit_dc() {
    let netlist = r#"
* Simple RC Low-Pass Filter Circuit
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let dc = DCAnalysis::new();
    let result = dc.run(&circuit).unwrap();

    println!("DC Result: {:?}", result);

    assert!(
        result.len() >= 2,
        "Should have 2 unknown nodes (node 1 and 2, excluding ground)"
    );
    assert!(
        (result[0] - 5.0).abs() < 0.001,
        "Node 1 (input) voltage should be ~5V"
    );
    assert!(
        (result[1] - 5.0).abs() < 0.001,
        "Node 2 (output) voltage should be ~5V (capacitor charged)"
    );
}

#[test]
fn test_inductor_is_dc_short() {
    let netlist = r#"
V1 in 0 DC 1
R1 in out 1k
L1 out 0 1m
.OP
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    assert!(
        result[out_idx].abs() < 1e-6,
        "DC inductor should short output to ground, got {}",
        result[out_idx]
    );
}

#[test]
fn test_capacitor_is_dc_open() {
    let netlist = r#"
V1 in 0 DC 1
R1 in out 1k
C1 out 0 1u
.OP
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    assert!(
        (result[out_idx] - 1.0).abs() < 1e-6,
        "DC capacitor should be open so output follows source, got {}",
        result[out_idx]
    );
}

#[test]
fn test_rc_circuit_ac() {
    let netlist = r#"
* Simple RC Low-Pass Filter Circuit
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let ac = ACAnalysis::new(10.0, 1e6, 10);
    let results = ac.run(&circuit).unwrap();

    println!("AC Results: {} points", results.len());
    assert!(results.len() == 10);
}

#[test]
fn test_ac_inductor_exposes_branch_current() {
    let netlist = r#"
V1 in 0 AC 1
L1 in 0 0.15915494309189535
.AC LIN 1 1 1
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let results = ACAnalysis::new(1.0, 1.0, 1)
        .with_sweep_mode(spice_core::analysis::ACSweepMode::Linear)
        .run(&circuit)
        .unwrap();

    let inductor_current = results[0]
        .branch_currents
        .get("l1")
        .expect("AC result should expose inductor branch current");

    assert!(
        (inductor_current.norm() - 1.0).abs() < 1e-9,
        "1 ohm inductive reactance at 1 V AC should draw 1 A magnitude, got {inductor_current}"
    );
}

#[test]
fn test_ac_mutual_inductor_couples_secondary() {
    let netlist = r#"
V1 primary 0 AC 1
K1 L1 L2 0.9
L1 primary 0 0.15915494309189535
L2 secondary 0 0.15915494309189535
Rload secondary 0 1
.AC LIN 1 1 1
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let results = ACAnalysis::new(1.0, 1.0, 1)
        .with_sweep_mode(spice_core::analysis::ACSweepMode::Linear)
        .run(&circuit)
        .unwrap();
    let secondary_idx = circuit.get_node_index("secondary").unwrap() - 1;
    let secondary_voltage = results[0].voltages[secondary_idx];
    let secondary_current = results[0]
        .branch_currents
        .get("l2")
        .expect("AC result should expose coupled secondary inductor current");

    assert!(
        secondary_voltage.norm() > 0.1,
        "mutual coupling should drive the secondary node, got {secondary_voltage}"
    );
    assert!(
        secondary_current.norm() > 0.1,
        "mutual coupling should drive secondary branch current, got {secondary_current}"
    );
}

#[test]
fn test_transient_mutual_inductor_couples_secondary() {
    let netlist = r#"
V1 primary 0 PULSE(0 1 0 1u 1u 20u 40u)
K1 L1 L2 0.9
L1 primary 0 1m
L2 secondary 0 1m
Rload secondary 0 10
.TRAN 1u 20u
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = TransientAnalysis::new(20e-6, 1e-6).run(&circuit).unwrap();
    let secondary_idx = circuit.get_node_index("secondary").unwrap() - 1;
    let max_secondary = result
        .voltages
        .iter()
        .map(|point| point[secondary_idx].abs())
        .fold(0.0_f64, f64::max);

    assert!(
        max_secondary > 1e-4,
        "mutual coupling should create a secondary transient voltage, max was {max_secondary}"
    );
}

#[test]
fn test_ac_source_magnitude_is_parsed() {
    let netlist = r#"
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5 AC 0.25 45
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let source = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<VoltageSource>())
        .expect("voltage source should parse");

    assert!((source.value - 5.0).abs() < 1e-12);
    assert!((source.ac_magnitude - 0.25).abs() < 1e-12);
    assert!((source.ac_phase - 45.0).abs() < 1e-12);
}

#[test]
fn test_legacy_ac_line_applies_to_first_source() {
    let netlist = r#"
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
AC 1 30 1
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let source = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<VoltageSource>())
        .expect("voltage source should parse");

    assert!((source.ac_magnitude - 1.0).abs() < 1e-12);
    assert!((source.ac_phase - 30.0).abs() < 1e-12);
}

#[test]
fn test_analysis_directives_are_structured() {
    let netlist = r#"
V1 input 0 DC 1 AC 1
R1 input 0 1k
.AC DEC 20 10 1MEG
.TRAN 1u 1m
"#;

    let parsed = parse_netlist_full(netlist).unwrap();

    assert!(matches!(
        parsed.analyses.first(),
        Some(AnalysisDirective::Ac {
            points: 20,
            start,
            stop,
            ..
        }) if (*start - 10.0).abs() < 1e-12 && (*stop - 1e6).abs() < 1e-6
    ));
    assert!(matches!(
        parsed.analyses.get(1),
        Some(AnalysisDirective::Tran { step, stop })
            if (*step - 1e-6).abs() < 1e-15 && (*stop - 1e-3).abs() < 1e-12
    ));
}

#[test]
fn test_rc_circuit_transient() {
    let netlist = r#"
* Simple RC Low-Pass Filter Circuit
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let trans = TransientAnalysis::new(1e-3, 1e-6);
    let result = trans.run(&circuit).unwrap();

    println!("Transient: {} time points", result.time_points.len());
    assert!(!result.time_points.is_empty());
}

#[test]
fn test_rc_transient_charges_capacitor_over_time() {
    let netlist = r#"
V1 input 0 DC 5
R1 input output 1k
C1 output 0 1u
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let trans = TransientAnalysis::new(1e-3, 1e-6);
    let result = trans.run(&circuit).unwrap();
    let output_idx = circuit.get_node_index("output").unwrap();
    let output = result.node_voltage(output_idx);

    let first_output = output.first().map(|(_, value)| *value).unwrap_or(1.0);
    let last_output = output.last().map(|(_, value)| *value).unwrap_or(0.0);

    assert!(first_output.abs() < 1e-12);
    assert!(
        last_output > 2.5,
        "capacitor output should charge toward the source, got {last_output}"
    );
    assert!(
        last_output < 5.01,
        "capacitor output should not overshoot the 5V source, got {last_output}"
    );
}

#[test]
fn test_transient_min_timestep_tracks_requested_step() {
    let trans = TransientAnalysis::new(1e-3, 1e-6);
    assert!((trans.timestep_controller.min_timestep - 1e-9).abs() < 1e-18);
}

#[test]
fn test_legacy_passive_extra_zero_uses_last_value() {
    let netlist = r#"
RE emitter 0 0 4.7k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let resistor = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Resistor>())
        .expect("resistor should parse");

    assert!((resistor.value - 4700.0).abs() < 1e-12);
}

#[test]
fn test_dc_sweep() {
    let netlist = r#"
* DC Sweep Test Circuit
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;

    let mut circuit = parse_netlist(netlist).unwrap();
    let sweep = DCSweepAnalysis::new();

    let result = sweep.sweep_1d(&mut circuit, "V1", 0.0, 10.0, 11).unwrap();

    println!("DC Sweep: {} points", result.source_values.len());
    assert_eq!(result.source_values.len(), 11);
    assert_eq!(result.node_voltages.len(), 11);

    for (i, voltage) in result.source_values.iter().enumerate() {
        let expected = i as f64;
        assert!(
            (voltage - expected).abs() < 0.001,
            "Sweep point {} should be {}",
            i,
            expected
        );
    }

    for voltage in result.node_voltages.iter() {
        assert!(voltage.len() >= 2);
        assert!(
            (voltage[0] - voltage[1]).abs() < 0.001,
            "Input and output should be equal for DC"
        );
    }
}

#[test]
fn test_floating_capacitor_node_is_gmin_referenced() {
    let netlist = r#"
V1 input 0 DC 1
C1 input floating 1u
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();

    assert_eq!(result.len(), circuit.node_count() - 1);
}
