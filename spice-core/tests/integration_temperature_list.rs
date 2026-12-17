use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis, StepType},
    parser::parse_netlist,
    SpicError,
};

const DECK: &str = "* Resistor-biased diode
    V1 in 0 1
    R1 in out 1k
    D1 out 0 DM
    .MODEL DM D(IS=1e-14)";

#[test]
fn irregular_and_repeated_temperatures_retain_input_order_and_dc_bias() {
    let mut circuit = parse_netlist(DECK).unwrap();
    let samples = [85., -12.5, 85., 27.125, 27.125, 20.];
    let result = ParamSweepAnalysis::new()
        .sweep_temperatures(&mut circuit, &samples)
        .unwrap();
    assert!(matches!(result.step_type, StepType::Temp));
    assert_eq!(result.step_values, samples);
    assert_eq!(result.node_voltages.len(), samples.len());
    assert_eq!(circuit.ambient_temperature_c(), None);
    assert_eq!(circuit.elements()[2].get_temperature(), 27.);

    let mut reference = parse_netlist(DECK).unwrap();
    for (&temperature, row) in samples.iter().zip(&result.node_voltages) {
        reference.set_temperature(temperature).unwrap();
        assert_eq!(row.len(), 2); // Excludes the voltage source branch.
        assert_eq!(*row, DCAnalysis::new().run(&reference).unwrap());
    }
    let out = circuit.get_node_index("out").unwrap() - 1;
    assert!(result.node_voltages[0][out] < result.node_voltages[1][out]);
}

#[test]
fn single_and_descending_lists_agree_with_uniform_grids() {
    let mut circuit = parse_netlist(DECK).unwrap();
    let sweep = ParamSweepAnalysis::new();
    for list in [&[45.][..], &[85., 55., 25.]] {
        let explicit = sweep.sweep_temperatures(&mut circuit, list).unwrap();
        let grid = sweep
            .sweep_temp(&mut circuit, list[0], *list.last().unwrap(), list.len())
            .unwrap();
        assert_eq!(explicit.step_values, grid.step_values);
        assert_eq!(explicit.node_voltages, grid.node_voltages);
    }
}

#[test]
fn invalid_lists_fail_before_any_operating_point_is_attempted() {
    let mut circuit = parse_netlist(DECK).unwrap();
    let mut sweep = ParamSweepAnalysis::new();
    // A premature solve at the valid first sample would fail convergence.
    sweep.inner.max_iterations = 1;
    for samples in [
        vec![],
        vec![27.; 1_000_001],
        vec![27., f64::NAN],
        vec![27., f64::INFINITY],
        vec![27., -273.15],
        vec![27., -300., 85.],
    ] {
        let error = sweep
            .sweep_temperatures(&mut circuit, &samples)
            .unwrap_err();
        assert!(matches!(error, SpicError::Analysis(_)), "{error}");
        assert_eq!(circuit.ambient_temperature_c(), None);
    }
}

#[test]
fn explicit_trials_restore_local_and_ambient_temperatures_after_errors() {
    let mut circuit = parse_netlist(DECK).unwrap();
    circuit.set_temperature(37.).unwrap();
    circuit.elements_mut()[2].set_temperature(11.);
    let original = DCAnalysis::new().run(&circuit).unwrap();
    let mut sweep = ParamSweepAnalysis::new();
    // The second temperature is physically positive but underflows diode IS.
    let error = sweep
        .sweep_temperatures(&mut circuit, &[70., -273., 90.])
        .unwrap_err();
    assert!(error.to_string().contains("D1"), "{error}");
    assert_eq!(circuit.ambient_temperature_c(), Some(37.));
    assert_eq!(circuit.elements()[2].get_temperature(), 11.);
    sweep.inner.max_iterations = 1;
    assert!(matches!(
        sweep.sweep_temperatures(&mut circuit, &[55., 10.]),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    assert_eq!(circuit.ambient_temperature_c(), Some(37.));
    assert_eq!(circuit.elements()[2].get_temperature(), 11.);
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), original);
}
