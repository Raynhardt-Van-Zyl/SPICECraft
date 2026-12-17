use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
};

#[test]
fn explicit_dc_overrides_the_operating_point_only_for_phased_sines() {
    // A 1 kΩ load converts the currents in mA to the same numeric values in V.
    let deck = "V1 v 0 SIN(2 3 1k 100u 1k 30)
V2 vd 0 DC 7 SIN(2 3 1k 100u 1k 30)
I1 0 i SIN(2m 3m 1k 100u 1k -30)
R1 i 0 1k
I2 0 id SIN(2m 3m 1k 100u 1k -30) DC 9m
R2 id 0 1k
.TRAN 10u 350u
.END";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected a DC operating point");
    };
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient trace");
    };
    assert_eq!(result.time_points.first(), Some(&0.));
    assert!(result.time_points.contains(&100e-6));
    assert_eq!(result.time_points.last(), Some(&350e-6));
    for (node, dc, phase) in [
        ("v", 3.5, 30_f64),
        ("vd", 7., 30.),
        ("i", 0.5, -30.),
        ("id", 9., -30.),
    ] {
        let index = session.circuit().get_node_index(node).unwrap();
        // The solver's small shunt slightly loads the current-driven nodes.
        assert!((voltages[index - 1] - dc).abs() < 1e-8, "{node}");
        for (time, actual) in result.node_voltage(index) {
            let elapsed = (time - 100e-6).max(0.);
            let angle = std::f64::consts::TAU * 1e3 * elapsed + phase.to_radians();
            let expected = 2. + 3. * (-1e3 * elapsed).exp() * angle.sin();
            assert!(
                (actual - expected).abs() < 1e-8,
                "{node} at {time}, got {actual} vs {expected}"
            );
        }
    }
}
