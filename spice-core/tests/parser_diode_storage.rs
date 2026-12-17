use spice_core::{
    circuit::elements::Diode,
    engine::SimulationSession,
    parser::{parse_netlist, parse_prepared_netlist},
};

#[test]
fn nested_devices_retain_nominal_parameters_and_aliases_without_source_text() {
    for model in [
        "CJO={storage} VJ=.7 M=.42",
        "CJ0={storage} PB=.7 MJ=.42",
        "CJ={storage} VJ=.7 MJ=.42",
    ] {
        let deck = format!(
            ".PARAM storage=5p\nX1 a load\n.SUBCKT load p\nD1 p 0 DM\n.ENDS\n\
             .MODEL DM D({model} FC=.25 TT=7n RS=4)\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let session = SimulationSession::from_prepared(prepared).unwrap();
        let device = session.circuit().elements()[0]
            .as_any()
            .downcast_ref::<Diode>()
            .unwrap();
        assert_eq!(device.name, "X1.D1");
        assert_eq!((device.cjo, device.vj, device.m), (5e-12, 0.7, 0.42));
        assert_eq!((device.fc, device.tt, device.rs), (0.25, 7e-9, 4.));
    }
}

#[test]
fn storage_defaults_to_off_and_out_of_range_models_are_rejected() {
    let d = Diode::new("D", 1, 0);
    assert_eq!((d.cjo, d.tt, d.vj, d.m, d.fc), (0., 0., 1., 0.5, 0.5));
    let parse = |params: &str| parse_netlist(&format!("D1 a 0 DM\n.MODEL DM D({params})\n"));
    parse("CJO=1p TT=0 M=1 FC=0").unwrap();
    for params in [
        "CJO=-1p",
        "CJ0=-1n",
        "CJ=-5n",
        "TT=-1p",
        "VJ=0",
        "PB=-1",
        "M=-1",
        "MJ=1.01",
        "FC=-0.1",
        "FC=1",
        "CJO=1n VJ=-.01 TNOM=100",
    ] {
        let Err(error) = parse(params) else {
            panic!("accepted {params}");
        };
        assert!(error.to_string().contains("DM"), "{params}: {error}");
    }
}
