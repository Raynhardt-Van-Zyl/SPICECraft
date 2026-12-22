mod common;

use common::{component, dc_voltage_source, model_spec, pulse_voltage_source, switch_model};
use spice_core::{
    analysis::{DCAnalysis, TransientAnalysis},
    circuit::{
        elements::{
            BJTPolarity, Diode, LosslessTransmissionLine, LossyTransmissionLine, Mosfet,
            MosfetPolarity, MutualInductor, BJT, JFET,
        },
        CurrentControlledSwitch, VoltageControlledSwitch,
    },
    netlist::{
        assemble_document, assemble_document_with_source_fallback, AnalysisSpec, ComponentKind,
        ComponentPayload, ComponentSpec, ControlSpec, NetlistDocument, SourceSignal,
        SubcircuitSpec, SwitchControlSpec,
    },
    parser::{parse_netlist_document, AcSweep},
};
use std::collections::HashMap;

#[test]
fn parser_builds_native_netlist_document_without_requiring_circuit_access() {
    let document = parse_netlist_document(
        ".title Native RC\n.PARAM RLOAD=1k\nV1 in 0 DC 5\nR1 in out {RLOAD}\nC1 out 0 1u\n.MODEL SWMOD SW RON=10 ROFF=1Meg VT=2.5\n.AC LIN 3 1 10\n.END\n",
    )
    .expect("document should parse");

    assert_eq!(document.title, "Native RC");
    assert_eq!(document.parameters.scalars.get("RLOAD"), Some(&1000.0));
    assert_eq!(document.components.len(), 3);
    assert_eq!(document.components[0].kind, ComponentKind::VoltageSource);
    assert_eq!(document.components[0].pins, vec!["in", "0"]);
    assert!(matches!(
        document.components[0].payload,
        ComponentPayload::IndependentSource { ref signal }
            if (signal.dc_value - 5.0).abs() < f64::EPSILON
    ));
    assert_eq!(document.components[1].kind, ComponentKind::Resistor);
    assert!(matches!(
        document.components[1].payload,
        ComponentPayload::Passive { value } if (value - 1000.0).abs() < f64::EPSILON
    ));
    assert_eq!(document.models.len(), 1);
    assert_eq!(document.models[0].name, "SWMOD");
    assert_eq!(document.models[0].parameters.get("RON"), Some(&10.0));
    assert_eq!(document.models[0].parameters.get("ROFF"), Some(&1e6));
    assert_eq!(document.models[0].parameters.get("VT"), Some(&2.5));
    assert!(matches!(
        document.analyses.first(),
        Some(AnalysisSpec::AcSweep {
            sweep: AcSweep::Linear,
            points: 3,
            start,
            stop,
        }) if (*start - 1.0).abs() < f64::EPSILON && (*stop - 10.0).abs() < f64::EPSILON
    ));
}

#[test]
fn normal_assembly_does_not_fallback_to_source_text() {
    let mut document = NetlistDocument::new("Fallback Source\nV1 in 0 DC 1\nR1 in 0 1k\n.END\n");
    document.components = vec![ComponentSpec {
        name: "Z1".to_string(),
        kind: ComponentKind::Unknown('Z'),
        pins: vec!["in".to_string(), "0".to_string()],
        payload: ComponentPayload::Raw,
        raw_fields: vec!["in".to_string(), "0".to_string(), "1k".to_string()],
        source_line: "Z1 in 0 1k".to_string(),
    }];

    let normal_error = match assemble_document(&document) {
        Ok(_) => panic!("normal assembly should not fallback"),
        Err(error) => error,
    };
    assert!(
        normal_error
            .to_string()
            .contains("typed document contains component kinds"),
        "unexpected normal assembly error: {normal_error}"
    );

    let fallback = assemble_document_with_source_fallback(&document)
        .expect("explicit source-text fallback should still work");
    assert_eq!(fallback.circuit.elements().len(), 2);
}

#[test]
fn source_fallback_preserves_missing_nested_definition_error() {
    for extra in ["", "Rbad out 0", "Z1 out 0 1", "D1 in 0"] {
        let source = format!(
            ".TITLE Missing child\nV1 in 0 1\nX1 in Wrapper\n.SUBCKT Wrapper pin\n\
             R1 pin 0 1k\nXchild pin Missing\n.ENDS\n{extra}\n.END\n",
        );
        let parsed = parse_netlist_document(&source).unwrap();
        for document in [parsed, NetlistDocument::new(source)] {
            let Err(spice_core::SpicError::Circuit(message)) =
                assemble_document_with_source_fallback(&document)
            else {
                panic!("an undefined child must not produce a partial circuit");
            };
            assert!(message.contains("X1.Xchild"), "{message}");
            assert!(message.contains("'Missing'"), "{message}");
            assert!(message.contains("not defined"), "{message}");
        }
    }
}

#[test]
fn source_fallback_retains_legacy_devices_but_rejects_dropped_cards() {
    let source = ".TITLE Legacy diode\nV1 in 0 1\nD1 in 0\n";
    let document = parse_netlist_document(source).unwrap();
    assert!(assemble_document(&document).is_err());
    let result = assemble_document_with_source_fallback(&document).unwrap();
    assert_eq!(result.circuit.elements().len(), 2);
    assert!(result.circuit.elements()[1].as_any().is::<Diode>());
    let hierarchical = NetlistDocument::new(format!(
        "{source}X1 in Load\n.SUBCKT Load pin\nR1 pin 0 1k\n.ENDS\n"
    ));
    let result = assemble_document_with_source_fallback(&hierarchical).unwrap();
    assert_eq!(result.circuit.elements().len(), 3);
    assert_eq!(result.circuit.elements()[2].get_name(), "X1.R1");
    for invalid in ["Rbad out 0", "Z1 out 0 1"] {
        let document = NetlistDocument::new(format!("{source}{invalid}\n"));
        assert!(assemble_document_with_source_fallback(&document).is_err());
    }
}

#[test]
fn source_fallback_validates_raw_switch_pins() {
    let mut document = parse_netlist_document(
        ".TITLE Switch\nS1 in out SWMOD\n.MODEL SWMOD SW RON=10 ROFF=1Meg VT=2.5\n",
    )
    .unwrap();
    document.components[0].pins.pop();
    assert!(assemble_document_with_source_fallback(&document).is_err());
}

#[test]
fn source_fallback_does_not_replace_an_invalid_edit_with_the_original_deck() {
    let mut document = parse_netlist_document(".TITLE Edited\nR1 in 0 1k\n.END\n").unwrap();
    document.components[0].pins.pop();

    let Err(spice_core::SpicError::Circuit(message)) =
        assemble_document_with_source_fallback(&document)
    else {
        panic!("the missing pin must be reported even if the source is valid");
    };
    assert!(message.contains("requires two pins"), "{message}");
}

#[test]
fn assembler_lowers_native_document_to_executable_circuit() {
    let document =
        parse_netlist_document("Native Assembly\nV1 in 0 DC 10\nR1 in out 1k\nR2 out 0 1k\n.OP\n")
            .expect("document should parse");

    let assembly = assemble_document(&document).expect("document should assemble");

    assert_eq!(assembly.circuit.node_name(1), Some("in"));
    assert_eq!(assembly.circuit.node_name(2), Some("out"));
    assert_eq!(assembly.circuit.elements().len(), 3);
    assert!(matches!(
        assembly.analyses.first(),
        Some(AnalysisSpec::OperatingPoint)
    ));
}

#[test]
fn assembler_lowers_typed_document_without_source_text_for_passives_and_sources() {
    let mut document = NetlistDocument::new("");
    document.title = "Typed Voltage Divider".to_string();
    document.components = vec![
        component(
            "V1",
            ComponentKind::VoltageSource,
            ["in", "0"],
            ComponentPayload::IndependentSource {
                signal: SourceSignal {
                    dc_value: 10.0,
                    ac_magnitude: 0.0,
                    ac_phase: 0.0,
                    disto_f1: None,
                    waveform: None,
                },
            },
        ),
        component(
            "R1",
            ComponentKind::Resistor,
            ["in", "out"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
        component(
            "R2",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let assembly = assemble_document(&document).expect("typed document should assemble");
    let voltages = DCAnalysis::new()
        .run(&assembly.circuit)
        .expect("typed assembled circuit should simulate");
    let out_index = assembly
        .circuit
        .get_node_index("out")
        .expect("out node should exist");

    assert_eq!(assembly.circuit.name, "Typed Voltage Divider");
    assert_eq!(assembly.circuit.elements().len(), 3);
    assert!(
        (voltages[out_index - 1] - 5.0).abs() < 1e-6,
        "expected out=5V, got voltages={voltages:?}, out_index={out_index}"
    );
}

#[test]
fn assembler_lowers_basic_typed_subcircuit_instance_without_source_text() {
    let mut document = NetlistDocument::new("");
    document.subcircuits = vec![SubcircuitSpec::from_body_lines(
        "DIVIDER",
        vec!["in".to_string(), "out".to_string()],
        vec!["R1 in out 1k".to_string(), "R2 out 0 1k".to_string()],
    )];
    document.components = vec![
        dc_voltage_source("VIN", ["vin", "0"], 1.0),
        ComponentSpec {
            name: "X1".to_string(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec!["vin".to_string(), "vout".to_string()],
            payload: ComponentPayload::Raw,
            raw_fields: vec![
                "X1".to_string(),
                "vin".to_string(),
                "vout".to_string(),
                "DIVIDER".to_string(),
            ],
            source_line: "X1 vin vout DIVIDER".to_string(),
        },
    ];

    let assembly = assemble_document(&document).expect("typed subcircuit should assemble");
    let voltages = DCAnalysis::new()
        .run(&assembly.circuit)
        .expect("typed subcircuit should simulate");
    let vout = assembly
        .circuit
        .get_node_index("vout")
        .expect("vout should exist");

    assert_eq!(assembly.circuit.elements().len(), 3);
    assert!(
        (voltages[vout - 1] - 0.5).abs() < 1e-6,
        "expected vout=0.5V, got {voltages:?}"
    );
}

#[test]
fn assembler_lowers_typed_subcircuit_bjt_without_source_text() {
    let mut document = NetlistDocument::new("");
    document.models = vec![model_spec("2N2222", "NPN", [("BF", 100.0)])];
    document.subcircuits = vec![SubcircuitSpec::from_body_lines(
        "NOR",
        vec![
            "a".to_string(),
            "b".to_string(),
            "y".to_string(),
            "vdd".to_string(),
        ],
        vec![
            "R1 vdd y 10k".to_string(),
            "Q1 y a 0 0 2N2222".to_string(),
            "Q2 y b 0 0 2N2222".to_string(),
        ],
    )];
    document.components = vec![
        dc_voltage_source("VDD", ["vdd", "0"], 5.0),
        dc_voltage_source("VA", ["a", "0"], 0.0),
        dc_voltage_source("VB", ["b", "0"], 0.0),
        ComponentSpec {
            name: "X1".to_string(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec![
                "a".to_string(),
                "b".to_string(),
                "out".to_string(),
                "vdd".to_string(),
            ],
            payload: ComponentPayload::Raw,
            raw_fields: vec![
                "X1".to_string(),
                "a".to_string(),
                "b".to_string(),
                "out".to_string(),
                "vdd".to_string(),
                "NOR".to_string(),
            ],
            source_line: "X1 a b out vdd NOR".to_string(),
        },
    ];

    let assembly = assemble_document(&document).expect("typed BJT subcircuit should assemble");
    let bjt_count = assembly
        .circuit
        .elements()
        .iter()
        .filter(|element| element.as_any().is::<BJT>())
        .count();

    assert_eq!(bjt_count, 2);
    assert!(assembly.circuit.get_node_index("out").is_some());
}

#[test]
fn assembler_lowers_typed_subcircuit_mosfets_without_source_text() {
    let mut document = NetlistDocument::new("");
    document.models = vec![
        model_spec("CMOSN", "NMOS", [("VTO", 0.7), ("KP", 20e-6)]),
        model_spec("CMOSP", "PMOS", [("VTO", -0.7), ("KP", 10e-6)]),
    ];
    document.subcircuits = vec![SubcircuitSpec::from_body_lines(
        "INV",
        vec!["a".to_string(), "y".to_string(), "vdd".to_string()],
        vec![
            "M1 y a 0 0 CMOSN W=5u L=1u".to_string(),
            "M2 y a vdd vdd CMOSP W=10u L=1u".to_string(),
        ],
    )];
    document.components = vec![
        dc_voltage_source("VDD", ["vdd", "0"], 5.0),
        dc_voltage_source("VIN", ["in", "0"], 0.0),
        ComponentSpec {
            name: "X1".to_string(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec!["in".to_string(), "out".to_string(), "vdd".to_string()],
            payload: ComponentPayload::Raw,
            raw_fields: vec![
                "X1".to_string(),
                "in".to_string(),
                "out".to_string(),
                "vdd".to_string(),
                "INV".to_string(),
            ],
            source_line: "X1 in out vdd INV".to_string(),
        },
    ];

    let assembly = assemble_document(&document).expect("typed MOS subcircuit should assemble");
    let mosfet_count = assembly
        .circuit
        .elements()
        .iter()
        .filter(|element| element.as_any().is::<Mosfet>())
        .count();

    assert_eq!(mosfet_count, 2);
    assert!(assembly.circuit.get_node_index("out").is_some());
}

#[test]
fn undefined_typed_subcircuit_returns_owner_error_without_source_fallback() {
    let mut document = NetlistDocument::new("");
    document.components = vec![ComponentSpec {
        name: "X1".to_string(),
        kind: ComponentKind::SubcircuitInstance,
        pins: vec!["a".to_string(), "b".to_string()],
        payload: ComponentPayload::Raw,
        raw_fields: vec![
            "X1".to_string(),
            "a".to_string(),
            "b".to_string(),
            "MISSING".to_string(),
        ],
        source_line: "X1 a b MISSING".to_string(),
    }];

    let error = match assemble_document(&document) {
        Ok(_) => panic!("missing subcircuit should be explicit"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("subcircuit 'MISSING'"),
        "unexpected error: {error}"
    );
}

#[test]
fn assembler_lowers_typed_voltage_controlled_sources_without_source_text() {
    let mut vcvs_document = NetlistDocument::new("");
    vcvs_document.components = vec![
        dc_voltage_source("VIN", ["in", "0"], 1.25),
        component(
            "E1",
            ComponentKind::VoltageControlledVoltageSource,
            ["out", "0"],
            ComponentPayload::ControlledSource {
                control: ControlSpec::Voltage {
                    positive: "in".to_string(),
                    negative: "0".to_string(),
                },
                gain: 4.0,
            },
        ),
        component(
            "RLOAD",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let vcvs_assembly = assemble_document(&vcvs_document).expect("VCVS document should assemble");
    let vcvs_result = DCAnalysis::new()
        .run(&vcvs_assembly.circuit)
        .expect("VCVS circuit should simulate");
    let vcvs_out = vcvs_assembly.circuit.get_node_index("out").unwrap() - 1;
    assert!((vcvs_result[vcvs_out] - 5.0).abs() < 1e-6);

    let mut vccs_document = NetlistDocument::new("");
    vccs_document.components = vec![
        dc_voltage_source("VIN", ["ctrl", "0"], 2.0),
        component(
            "G1",
            ComponentKind::VoltageControlledCurrentSource,
            ["out", "0"],
            ComponentPayload::ControlledSource {
                control: ControlSpec::Voltage {
                    positive: "ctrl".to_string(),
                    negative: "0".to_string(),
                },
                gain: 0.001,
            },
        ),
        component(
            "RLOAD",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let vccs_assembly = assemble_document(&vccs_document).expect("VCCS document should assemble");
    let vccs_result = DCAnalysis::new()
        .run(&vccs_assembly.circuit)
        .expect("VCCS circuit should simulate");
    let vccs_out = vccs_assembly.circuit.get_node_index("out").unwrap() - 1;
    assert!((vccs_result[vccs_out] + 2.0).abs() < 1e-6);
}

#[test]
fn assembler_lowers_typed_current_controlled_sources_without_source_text() {
    let mut cccs_document = NetlistDocument::new("");
    cccs_document.components = vec![
        dc_voltage_source("VS", ["sense", "0"], 1.0),
        component(
            "RS",
            ComponentKind::Resistor,
            ["sense", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
        component(
            "F1",
            ComponentKind::CurrentControlledCurrentSource,
            ["out", "0"],
            ComponentPayload::ControlledSource {
                control: ControlSpec::Current {
                    source: "VS".to_string(),
                },
                gain: 3.0,
            },
        ),
        component(
            "RLOAD",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let cccs_assembly = assemble_document(&cccs_document).expect("CCCS document should assemble");
    let cccs_result = DCAnalysis::new()
        .run(&cccs_assembly.circuit)
        .expect("CCCS circuit should simulate");
    let cccs_out = cccs_assembly.circuit.get_node_index("out").unwrap() - 1;
    // I(VS) = -1 mA, so the F load voltage is -1k * 3 * I(VS).
    assert!((cccs_result[cccs_out] - 3.0).abs() < 1e-3);

    let mut ccvs_document = NetlistDocument::new("");
    ccvs_document.components = vec![
        dc_voltage_source("VS", ["sense", "0"], 1.0),
        component(
            "RS",
            ComponentKind::Resistor,
            ["sense", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
        component(
            "H1",
            ComponentKind::CurrentControlledVoltageSource,
            ["out", "0"],
            ComponentPayload::ControlledSource {
                control: ControlSpec::Current {
                    source: "VS".to_string(),
                },
                gain: 2_000.0,
            },
        ),
        component(
            "RLOAD",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let ccvs_assembly = assemble_document(&ccvs_document).expect("CCVS document should assemble");
    let ccvs_result = DCAnalysis::new()
        .run(&ccvs_assembly.circuit)
        .expect("CCVS circuit should simulate");
    let ccvs_out = ccvs_assembly.circuit.get_node_index("out").unwrap() - 1;
    // H sets its own voltage to 2k * I(VS).
    assert!((ccvs_result[ccvs_out] + 2.0).abs() < 1e-3);
}

#[test]
fn assembler_lowers_typed_switches_without_source_text() {
    let mut voltage_switch_document = NetlistDocument::new("");
    voltage_switch_document.models = vec![switch_model("SWMOD", "SW", 10.0, 1e6, 2.5)];
    voltage_switch_document.components = vec![
        dc_voltage_source("VDD", ["supply", "0"], 5.0),
        pulse_voltage_source("VCTRL", ["ctrl", "0"], 0.0, 5.0),
        component(
            "S1",
            ComponentKind::VoltageControlledSwitch,
            ["supply", "out"],
            ComponentPayload::Switch {
                model: "SWMOD".to_string(),
                control: SwitchControlSpec::Voltage {
                    positive: "ctrl".to_string(),
                    negative: "0".to_string(),
                },
            },
        ),
        component(
            "RLOAD",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let voltage_switch_assembly = assemble_document(&voltage_switch_document)
        .expect("voltage switch document should assemble");
    assert!(voltage_switch_assembly
        .circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<VoltageControlledSwitch>()));
    let voltage_switch_result = TransientAnalysis::new(4e-6, 0.5e-6)
        .run(&voltage_switch_assembly.circuit)
        .expect("voltage switch circuit should simulate");
    let voltage_switch_out = voltage_switch_assembly
        .circuit
        .get_node_index("out")
        .unwrap();
    let voltage_switch_output = voltage_switch_result.node_voltage(voltage_switch_out);
    assert!(voltage_switch_output.first().unwrap().1.abs() < 1e-3);
    assert!(voltage_switch_output.last().unwrap().1 > 4.0);

    let mut current_switch_document = NetlistDocument::new("");
    current_switch_document.models = vec![switch_model("WIMOD", "CSW", 10.0, 1e6, 0.0005)];
    current_switch_document.components = vec![
        dc_voltage_source("VDD", ["supply", "0"], 5.0),
        pulse_voltage_source("VDRIVE", ["drive", "0"], 0.0, 1.0),
        dc_voltage_source("VSENSE", ["sense", "0"], 0.0),
        component(
            "RDRIVE",
            ComponentKind::Resistor,
            ["drive", "sense"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
        component(
            "W1",
            ComponentKind::CurrentControlledSwitch,
            ["supply", "out"],
            ComponentPayload::Switch {
                model: "WIMOD".to_string(),
                control: SwitchControlSpec::Current {
                    source: "VSENSE".to_string(),
                },
            },
        ),
        component(
            "RLOAD",
            ComponentKind::Resistor,
            ["out", "0"],
            ComponentPayload::Passive { value: 1_000.0 },
        ),
    ];

    let current_switch_assembly = assemble_document(&current_switch_document)
        .expect("current switch document should assemble");
    assert!(current_switch_assembly
        .circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<CurrentControlledSwitch>()));
    let current_switch_result = TransientAnalysis::new(4e-6, 0.5e-6)
        .run(&current_switch_assembly.circuit)
        .expect("current switch circuit should simulate");
    let current_switch_out = current_switch_assembly
        .circuit
        .get_node_index("out")
        .unwrap();
    let current_switch_output = current_switch_result.node_voltage(current_switch_out);
    assert!(current_switch_output.first().unwrap().1.abs() < 1e-3);
    assert!(current_switch_output.last().unwrap().1 > 4.0);
}

#[test]
fn assembler_lowers_typed_semiconductors_without_source_text() {
    let mut document = NetlistDocument::new("");
    document.models = vec![
        model_spec(
            "DM",
            "D",
            [("IS", 2e-12), ("N", 1.5), ("RS", 3.0), ("VT", 0.026)],
        ),
        model_spec("PM", "PMOS", [("VTO", -0.9), ("KP", 11e-6)]),
        model_spec("QN", "NPN", [("IS", 3e-15), ("BF", 120.0)]),
        model_spec("JF", "NJF", []),
    ];
    document.components = vec![
        component(
            "D1",
            ComponentKind::Diode,
            ["out", "0"],
            ComponentPayload::Diode {
                model: Some("DM".to_string()),
            },
        ),
        component(
            "M1",
            ComponentKind::Mosfet,
            ["d", "g", "s", "b"],
            ComponentPayload::Mosfet {
                model: "PM".to_string(),
                parameters: HashMap::from([("W".to_string(), 8e-6), ("L".to_string(), 2e-6)]),
            },
        ),
        component(
            "Q1",
            ComponentKind::Bjt,
            ["c", "b", "e"],
            ComponentPayload::Bjt {
                substrate: "0".to_string(),
                model: Some("QN".to_string()),
            },
        ),
        component(
            "J1",
            ComponentKind::Jfet,
            ["jd", "jg", "js"],
            ComponentPayload::Jfet {
                model: Some("JF".to_string()),
            },
        ),
    ];

    let assembly = assemble_document(&document).expect("semiconductor document should assemble");
    let diode = assembly
        .circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Diode>())
        .expect("diode should assemble");
    let mosfet = assembly
        .circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Mosfet>())
        .expect("MOSFET should assemble");
    let bjt = assembly
        .circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<BJT>())
        .expect("BJT should assemble");

    assert_eq!(assembly.circuit.elements().len(), 4);
    assert_eq!(diode.is, 2e-12);
    assert_eq!(diode.n, 1.5);
    assert_eq!(diode.rs, 3.0);
    assert_eq!(mosfet.model.polarity, MosfetPolarity::Pmos);
    assert_eq!(mosfet.model.vt0, -0.9);
    assert_eq!(mosfet.model.width, 8e-6);
    assert_eq!(mosfet.model.length, 2e-6);
    assert_eq!(bjt.model.polarity, BJTPolarity::Npn);
    assert_eq!(bjt.model.is, 3e-15);
    assert_eq!(bjt.model.bf, 120.0);
    assert!(assembly
        .circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<JFET>()));
}

#[test]
fn parser_builds_typed_lossy_transmission_payload() {
    let document = parse_netlist_document(
        ".TITLE Typed Lossy Line\n.PARAM RL=10\nO1 in 0 out 0 R={RL} L=1u G=1n C=1p LEN=2\n",
    )
    .expect("document should parse");

    assert_eq!(document.components.len(), 1);
    assert!(matches!(
        document.components[0].payload,
        ComponentPayload::LossyTransmissionLine {
            resistance,
            inductance,
            conductance,
            capacitance,
            delay,
            length,
        } if (resistance - 10.0).abs() < f64::EPSILON
            && (inductance - 1e-6).abs() < f64::EPSILON
            && (conductance - 1e-9).abs() < f64::EPSILON
            && (capacitance - 1e-12).abs() < f64::EPSILON
            && delay == 0.0
            && (length - 2.0).abs() < f64::EPSILON
    ));
}

#[test]
fn assembler_lowers_typed_transmission_and_mutual_elements_without_source_text() {
    let mut document = NetlistDocument::new("");
    document.components = vec![
        component(
            "L1",
            ComponentKind::Inductor,
            ["a", "b"],
            ComponentPayload::Passive { value: 1e-3 },
        ),
        component(
            "L2",
            ComponentKind::Inductor,
            ["c", "d"],
            ComponentPayload::Passive { value: 4e-3 },
        ),
        component(
            "T1",
            ComponentKind::LosslessTransmissionLine,
            ["p1", "0", "p2", "0"],
            ComponentPayload::TransmissionLine {
                characteristic_impedance: Some(50.0),
                delay: Some(2e-9),
            },
        ),
        component(
            "O1",
            ComponentKind::LossyTransmissionLine,
            ["op1", "0", "op2", "0"],
            ComponentPayload::LossyTransmissionLine {
                resistance: 10.0,
                inductance: 1e-6,
                conductance: 1e-9,
                capacitance: 1e-12,
                delay: 0.0,
                length: 2.0,
            },
        ),
        component(
            "K1",
            ComponentKind::MutualInductor,
            [],
            ComponentPayload::MutualInductor {
                primary: "L1".to_string(),
                secondary: "L2".to_string(),
                coupling: 0.5,
            },
        ),
    ];

    let assembly = assemble_document(&document).expect("typed document should assemble");
    let lossless = assembly
        .circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<LosslessTransmissionLine>())
        .expect("lossless line should assemble");
    let lossy = assembly
        .circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<LossyTransmissionLine>())
        .expect("lossy line should assemble");
    let mutual = assembly
        .circuit
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<MutualInductor>())
        .expect("mutual inductor should assemble");

    assert_eq!(assembly.circuit.elements().len(), 5);
    assert_eq!(lossless.z0, 50.0);
    assert_eq!(lossless.td, 2e-9);
    assert_eq!(lossy.r, 10.0);
    assert_eq!(lossy.length, 2.0);
    assert_eq!(mutual.coupling_factor, 0.5);
    assert_eq!(mutual.mutual_inductance, Some(1e-3));
}
