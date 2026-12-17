use spice_core::{
    analysis::ParamSweepAnalysis,
    circuit::elements::Resistor,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
};

// A 1 mA source drives one resistor in parallel with the 1 pS node shunt.
// The literal .TEMP 47 is 20 °C above the nominal temperature.
fn voltage(r: f64, tc1: f64, tc2: f64) -> f64 {
    let effective = r * (1. + tc1 * 20. + tc2 * 400.);
    1e-3 / (1. / effective + 1e-12)
}

fn check(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-11, "{actual} vs {expected}");
}

fn check_nominal(session: &mut SimulationSession, expected: f64) {
    assert_eq!(session.circuit().ambient_temperature_c(), Some(47.));
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected the nominal operating point");
    };
    check(voltages[0], expected);
}

#[test]
fn descending_step_rebinds_resistance_and_both_coefficients_without_source_text() {
    let deck = ".PARAM base=1k slope=1m\n.TEMP 47\nI1 0 x 1m\n\
                R1 x 0 {base + slope * 100k} TC={slope * 2} TC2={2u + slope * 1m}\n\
                .STEP PARAM sLoPe 2m -1.5m -1m\n.OP\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    assert!(prepared.document().source_text.is_empty());
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let expected = |slope| voltage(1e3 + slope * 1e5, slope * 2., 2e-6 + slope * 1e-3);
    check_nominal(&mut session, expected(1e-3));
    // Repeat the sweep to catch temperature factors compounded across trials.
    for _ in 0..2 {
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a resistor parameter sweep");
        };
        assert_eq!(result.step_values, [2e-3, 1e-3, 0., -1e-3]);
        assert_eq!(result.node_voltages.len(), result.step_values.len());
        for (row, slope) in result.node_voltages.iter().zip(result.step_values) {
            check(row[0], expected(slope));
        }
        check_nominal(&mut session, expected(1e-3));
        let resistor = session.circuit().elements()[1]
            .as_any()
            .downcast_ref::<Resistor>()
            .unwrap();
        assert_eq!((resistor.temperature_c, resistor.tnom), (47., 27.));
        check(resistor.value, 1100.);
        check(resistor.tc1, 2e-3);
        check(resistor.tc2, 3e-6);
    }
}

#[test]
fn a_coefficient_alone_registers_the_parameter_as_a_sweep_target() {
    for key in ["TC", "tc1", "TC2"] {
        let deck = format!(
            ".PARAM trim=1\n.TEMP 47\nI1 0 x 1m\nR1 x 0 1k {key}={{trim * 20u}} ; trim\n\
             .STEP PARAM trim -2 2 2\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let step = prepared.parameter_step().unwrap().unwrap();
        let result = ParamSweepAnalysis::new()
            .sweep_step(&prepared, step)
            .unwrap();
        assert_eq!(result.step_values, [-2., 0., 2.]);
        for (row, trim) in result.node_voltages.iter().zip(result.step_values) {
            let coefficient = trim * 20e-6;
            let expected = if key == "TC2" {
                voltage(1e3, 0., coefficient)
            } else {
                voltage(1e3, coefficient, 0.)
            };
            check(row[0], expected);
        }
        assert_eq!(prepared.document().parameters.scalars["TRIM"], 1.);
    }
}

#[test]
fn literal_coefficients_survive_rebinding_only_the_nominal_value() {
    let deck = ".PARAM base=2k\n.TEMP 47\nI1 0 x 1m\n\
                R1 x 0 {base / 2 + 200} TC1=-1m TC2=2u\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let result = ParamSweepAnalysis::new()
        .sweep_prepared(&prepared, "base", 1e3, 3e3, 3)
        .unwrap();
    assert_eq!(result.step_values, [1e3, 2e3, 3e3]);
    for (row, base) in result.node_voltages.iter().zip(result.step_values) {
        check(row[0], voltage(base / 2. + 200., -1e-3, 2e-6));
    }
}

#[test]
fn invalid_later_temperature_trial_reports_the_resistor_and_preserves_nominal_bias() {
    for (options, nominal) in [
        ("TC={-gain * 50m}", voltage(1e3, 0., 0.)), // zero factor
        ("TC2={-gain * 3m}", voltage(1e3, 0., 0.)), // negative factor
        ("TC1={1m / (1 - gain)}", voltage(1e3, 1e-3, 0.)),
        ("TC2={gain * 1e308}", voltage(1e3, 0., 0.)), // overflowing factor
        ("TC={gain * 1e305}", voltage(1e3, 0., 0.)),  // overflowing resistance
    ] {
        let deck = format!(
            ".PARAM gain=0\n.TEMP 47\nI1 0 x 1m\nRprobe x 0 1k {options}\n\
             .STEP PARAM gain 0 1 1\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        // Establish that parameter binding and the first trial succeed before
        // checking that the second trial fails without returning a partial plot.
        let first = ParamSweepAnalysis::new()
            .sweep_prepared(&prepared, "gain", 0., 0., 1)
            .unwrap();
        check(first.node_voltages[0][0], nominal);
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains("Rprobe"), "{options}: {error}");
        check_nominal(&mut session, nominal);
    }
}
