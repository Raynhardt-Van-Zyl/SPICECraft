use spice_core::{
    analysis::{DCAnalysis, TransientAnalysis},
    circuit::elements::{BJTPolarity, BSIM3Model, Diode, Mosfet, MosfetPolarity, BJT, BSIM3},
    parser::parse_netlist,
};

#[test]
fn test_switching_inductor_diode_transient_reaches_stop_time() {
    let netlist = r#"
VIN in 0 DC 12
SW in node1 SWITCH
L1 node1 node2 100u
D1 node2 out DMODEL
C1 out 0 100u
RLOAD out 0 100
VSW sw_ctrl 0 PULSE(0 5 0 1u 1u 5u 10u)
.MODEL SWITCH SW Ron=0.1 Roff=1Meg
.MODEL DMODEL D
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let trans = TransientAnalysis::new(50e-6, 100e-9);
    let result = trans.run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap();
    let output = result.node_voltage(out_idx);
    let (_, last_output) = output.last().copied().unwrap();
    let last_time = result.time_points.last().copied().unwrap_or(0.0);

    assert!((last_time - 50e-6).abs() < 1e-12);
    assert!(last_output.is_finite());
}

#[test]
fn test_bjt_circuit() {
    let netlist = r#"
* Simple BJT Test Circuit
R1 vcc base 10k
R2 base 0 10k
Q1 collector base emitter 0 Q2N2222
V1 vcc 0 DC 5
"#;

    let circuit = parse_netlist(netlist).unwrap();
    println!(
        "BJT Circuit: {} nodes, {} elements",
        circuit.node_count(),
        circuit.elements().len()
    );

    assert!(circuit.node_count() >= 3);
    assert!(!circuit.elements().is_empty());
}

#[test]
fn test_jfet_circuit() {
    let netlist = r#"
* Simple JFET Test Circuit
R1 vdd drain 1k
J1 drain gate 0 0 NJFET
Vgs gate 0 DC -2
Vdd vdd 0 DC 10
"#;

    let circuit = parse_netlist(netlist).unwrap();
    println!(
        "JFET Circuit: {} nodes, {} elements",
        circuit.node_count(),
        circuit.elements().len()
    );

    assert!(circuit.node_count() >= 3);
    assert!(!circuit.elements().is_empty());
}

#[test]
fn test_bsim3_circuit() {
    let netlist = r#"
* Simple BSIM3 Test Circuit
M1 drain gate 0 0 NMOS W=1e-5 L=1e-6
Vdd drain 0 DC 2.5
Vgs gate 0 DC 1.0
"#;

    let circuit = parse_netlist(netlist).unwrap();
    println!(
        "BSIM3 Circuit: {} nodes, {} elements",
        circuit.node_count(),
        circuit.elements().len()
    );

    assert!(circuit.node_count() >= 2);
    assert!(!circuit.elements().is_empty());
}

#[test]
fn test_cmos_inverter_dc_is_not_singular() {
    let netlist = r#"
VDD vdd 0 DC 5
VIN in 0 DC 2.5
M1 out in 0 0 CMOSP W=10u L=1u
M2 out in vdd vdd CMOSN W=5u L=1u
.MODEL CMOSN NMOS VTO=0.7 KP=20u
.MODEL CMOSP PMOS VTO=-0.7 KP=10u
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();

    assert_eq!(result.len(), circuit.node_count() - 1);
}

#[test]
fn test_mosfet_model_and_instance_geometry_are_parsed() {
    let netlist = r#"
M1 out in vdd vdd PM W=10u L=2u
.MODEL PM PMOS VTO=-0.8 KP=12u LAMBDA=0.02
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let mosfet = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Mosfet>())
        .expect("mosfet should parse");

    assert_eq!(mosfet.model.polarity, MosfetPolarity::Pmos);
    assert!((mosfet.model.vt0 + 0.8).abs() < 1e-12);
    assert!((mosfet.model.kp - 12e-6).abs() < 1e-18);
    assert!((mosfet.model.lambda - 0.02).abs() < 1e-12);
    assert!((mosfet.model.width - 10e-6).abs() < 1e-18);
    assert!((mosfet.model.length - 2e-6).abs() < 1e-18);
}

#[test]
fn test_diode_model_parameters_are_parsed() {
    let netlist = r#"
D1 out 0 DMODEL
.MODEL DMODEL D IS=2e-12 N=1.8 RS=5
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let diode = circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Diode>())
        .expect("diode should parse");

    assert!((diode.is - 2e-12).abs() < 1e-18);
    assert!((diode.n - 1.8).abs() < 1e-12);
    assert!((diode.rs - 5.0).abs() < 1e-12);
}

#[test]
fn test_bjt_model_parameters_and_substrate_are_parsed() {
    let netlist = r#"
Q1 collector base emitter sub Q2N2222
Q2 c2 b2 e2 0 0 Q2N2222
Q3 c3 b3 e3 Q2N2905
.MODEL Q2N2222 NPN(IS=2e-14 BF=150 BR=3 CJE=2p CJC=1p TF=0.2n TR=8n VAF=75 VAR=20 TNOM=30)
.MODEL Q2N2905 PNP(IS=3e-14 BF=90)
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let bjts: Vec<&BJT> = circuit
        .elements()
        .iter()
        .filter_map(|element| element.as_any().downcast_ref::<BJT>())
        .collect();

    assert_eq!(bjts.len(), 3);
    assert_eq!(bjts[0].node_sub, circuit.get_node_index("sub").unwrap());
    assert_eq!(bjts[1].node_sub, circuit.get_node_index("0").unwrap());
    assert_eq!(bjts[0].model.polarity, BJTPolarity::Npn);
    assert_eq!(bjts[2].model.polarity, BJTPolarity::Pnp);
    assert!((bjts[0].model.is - 2e-14).abs() < 1e-20);
    assert!((bjts[0].model.bf - 150.0).abs() < 1e-12);
    assert!((bjts[0].model.br - 3.0).abs() < 1e-12);
    assert!((bjts[0].model.cje - 2e-12).abs() < 1e-18);
    assert!((bjts[0].model.cjc - 1e-12).abs() < 1e-18);
    assert!((bjts[0].model.tf - 0.2e-9).abs() < 1e-18);
    assert!((bjts[0].model.tr - 8e-9).abs() < 1e-18);
    assert!((bjts[0].model.vaf - 75.0).abs() < 1e-12);
    assert!((bjts[0].model.var - 20.0).abs() < 1e-12);
    assert!((bjts[0].model.tnom - 30.0).abs() < 1e-12);
}

#[test]
fn test_widlar_current_source_dc_operating_point_is_connected() {
    let netlist = r#"
* Widlar Current Source
VCC vcc 0 DC 10
IREF vcc ref DC 1m
Q1 ref ref 0 0 2N2222
Q2 out ref emit 0 2N2222
RE emit 0 47
RL vcc out 10k
.MODEL 2N2222 NPN(IS=1e-14 BF=100)
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let ref_voltage = result[circuit.get_node_index("ref").unwrap() - 1];
    let emit_voltage = result[circuit.get_node_index("emit").unwrap() - 1];
    let out_voltage = result[circuit.get_node_index("out").unwrap() - 1];

    // ngspice 46 reports approximately ref=0.6547465 V, emit=0.0208763 V,
    // and out=5.6022178 V for this connected topology.
    assert!((ref_voltage - 0.6547).abs() < 0.005, "ref={ref_voltage}");
    assert!(
        (emit_voltage - 0.02088).abs() < 0.001,
        "emit={emit_voltage}"
    );
    assert!((out_voltage - 5.6022).abs() < 0.02, "out={out_voltage}");
}

#[test]
fn test_series_pass_regulator_dc_operating_point_is_connected() {
    let netlist = r#"
* Series Pass Voltage Regulator
VIN in 0 DC 12
VREF base 0 DC 5.1
Q1 in base out 0 2N2222
RLOAD out 0 1k
.MODEL 2N2222 NPN(IS=1e-14 BF=100)
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let base_voltage = result[circuit.get_node_index("base").unwrap() - 1];
    let out_voltage = result[circuit.get_node_index("out").unwrap() - 1];

    // ngspice 46 reports approximately base=5.1 V and out=4.4067781 V.
    assert!((base_voltage - 5.1).abs() < 1e-9, "base={base_voltage}");
    assert!((out_voltage - 4.4068).abs() < 0.005, "out={out_voltage}");
}

#[test]
fn test_forward_diode_clamps_positive_voltage() {
    let netlist = r#"
VIN in 0 DC 15
R1 in out 1k
D1 out 0 DMODEL
.MODEL DMODEL D
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    assert!(result[out_idx] > 0.0);
}

#[test]
fn test_bsim3_ids_calculation() {
    let mut bsim3 = BSIM3::new("M1", 1, 2, 0, 0);
    bsim3.model = BSIM3Model {
        vth0: 0.4,
        u0: 200.0,
        tox: 1e-8,
        ..Default::default()
    };

    let (ids, gm, gds) = bsim3.ids(1.0, 0.8, 0.0, 0.8);

    println!("BSIM3 Ids: {}, gm: {}, gds: {}", ids, gm, gds);

    assert!(ids >= 0.0, "Ids should be positive for NMOS with Vgs > Vth");
    assert!(gm >= 0.0, "Transconductance should be positive");
}
