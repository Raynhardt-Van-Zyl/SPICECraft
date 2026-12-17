use spice_core::{
    analysis::DCAnalysis,
    circuit::elements::Mosfet,
    netlist::assemble_document,
    parser::{parse_netlist, parse_netlist_document},
};

const MOS: &str = "Vdd supply 0 5
Vg gate 0 1.7
R1 supply out 10k
M1 out gate 0 0 NM W=1u L=1u
.MODEL NM NMOS(TNOM=-100 PHI=.5 VTO=.7 KP=100u)
";

#[test]
fn cold_mosfet_bias_uses_the_selected_temperature_and_preserves_tnom() {
    let mut document = parse_netlist_document(&format!("{MOS}.TEMP -100\n")).unwrap();
    document.source_text.clear();
    let mut circuit = assemble_document(&document).unwrap().circuit;
    let out = circuit.get_node_index("out").unwrap() - 1;
    let bias = DCAnalysis::new().run(&circuit).unwrap();
    // At TNOM, ID = KP/2 * (VGS - VTO)^2 = 50 µA in saturation.
    assert!((bias[out] - 4.5).abs() < 1e-6);
    // The scaled surface potential is negative at room temperature.
    assert!(circuit.set_temperature(27.).is_err());
    assert_eq!(circuit.ambient_temperature_c(), Some(-100.));
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), bias);

    document.temperature_c = Some(-90.);
    let warmer = assemble_document(&document).unwrap().circuit;
    circuit.set_temperature(-90.).unwrap();
    let mos = warmer
        .elements()
        .iter()
        .find_map(|element| element.as_any().downcast_ref::<Mosfet>())
        .unwrap();
    assert_eq!(warmer.ambient_temperature_c(), Some(-90.));
    assert_eq!(mos.model.temperature_c, -90.);
    assert_eq!(mos.model.tnom, -100.);
    let adjusted = DCAnalysis::new().run(&warmer).unwrap();
    assert!((adjusted[out] - bias[out]).abs() > 1e-3);
    assert_eq!(adjusted, DCAnalysis::new().run(&circuit).unwrap());
}

#[test]
fn semiconductor_validation_uses_the_final_ambient_including_the_default() {
    // Each model has positive channel or depletion potential at -100 °C,
    // but extrapolation of that same potential to 27 °C is invalid.
    for (deck, device, model) in [
        (MOS, "M1", "NM"),
        (
            "D1 x 0 DM\n.MODEL DM D(TNOM=-100 CJO=1p VJ=.5)\n",
            "D1",
            "DM",
        ),
        (
            "Q1 x x 0 QM\n.MODEL QM NPN(TNOM=-100 CJE=1p VJE=.5)\n",
            "Q1",
            "QM",
        ),
        (
            "J1 x 0 0 JM\n.MODEL JM NJF(TNOM=-100 CGS=1p PB=.5)\n",
            "J1",
            "JM",
        ),
    ] {
        for ambient in [-100., -90.] {
            let circuit = parse_netlist(&format!(".TEMP {ambient}\n{deck}")).unwrap();
            let element = circuit
                .elements()
                .iter()
                .find(|element| element.get_name() == device)
                .unwrap();
            assert_eq!(circuit.ambient_temperature_c(), Some(ambient));
            assert_eq!(element.get_temperature(), ambient);
        }

        for setting in ["", ".TEMP 27\n"] {
            let Err(error) = parse_netlist(&format!("{deck}{setting}")) else {
                panic!("accepted out-of-range model {model} with {setting:?}");
            };
            assert!(error.to_string().contains(model), "{error}");
        }
    }
}
