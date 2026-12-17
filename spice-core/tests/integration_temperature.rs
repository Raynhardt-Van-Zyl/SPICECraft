use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis},
    circuit::{
        elements::{Diode, BSIM3},
        Circuit, Element,
    },
    engine::{AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession},
    parser::parse_netlist,
    SpicError,
};

const VT: f64 = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;

const DIODE: &str =
    "* Forward-biased silicon junction\nI1 0 out 1m\nD1 out 0 DREF\n.MODEL DREF D\n";

#[test]
fn diode_sweep_matches_the_inverse_shockley_equation_and_restores_bias() {
    let mut session = SimulationSession::from_netlist(DIODE).unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let original = DCAnalysis::new().run(session.circuit()).unwrap();
    let RunOutput::ParameterSweep { result, .. } = session
        .run(AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Temperature,
            start: -40.0,
            stop: 125.0,
            points: 6,
        })
        .unwrap()
    else {
        panic!("expected temperature sweep");
    };
    assert_eq!(result.num_points(), 6);
    assert_eq!(result.node_voltages.len(), result.num_points());
    assert_eq!(result.step_values[0], -40.0);
    assert_eq!(result.step_values[5], 125.0);
    for (&temperature, voltages) in result.step_values.iter().zip(&result.node_voltages) {
        // At fixed current I, V = VT ln(1 + I/IS). Use the reciprocal
        // thermal-voltage form of the silicon saturation-current scaling.
        let vt = VT * (temperature + 273.15) / 300.15;
        let is = 1e-14 * (vt / VT).powi(3) * (1.11 * (1.0 / VT - 1.0 / vt)).exp();
        let expected = vt * (1e-3 / is).ln_1p();
        assert!(
            (voltages[out] - expected).abs() < 2e-6,
            "at {temperature} °C: {} vs {expected}",
            voltages[out]
        );
    }
    assert!(result
        .node_voltages
        .windows(2)
        .all(|v| v[0][out] > v[1][out]));
    assert_eq!(DCAnalysis::new().run(session.circuit()).unwrap(), original);
}

#[test]
fn model_reference_temperature_and_coefficients_reach_the_junction() {
    let mut circuit = parse_netlist(
        "* Calibrated diode\nI1 0 out 1m\nD1 out 0 DREF\n.MODEL DREF D(IS=1e-10 N=1.5 RS=5 TNOM=20 VT=25m EG=0.8 XTI=2)\n"
    ).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 100.0, 20.0, 2)
        .unwrap();
    for (&temperature, voltages) in result.step_values.iter().zip(&result.node_voltages) {
        let vt = 0.025 * (temperature + 273.15) / 293.15;
        let is =
            1e-10 * (vt / 0.025).powf(2.0 / 1.5) * (0.8 / 1.5 * (1.0 / 0.025 - 1.0 / vt)).exp();
        let expected = 1.5 * vt * (1e-3 / is).ln_1p() + 1e-3 * 5.0;
        assert!(
            (voltages[out] - expected).abs() < 2e-6,
            "at {temperature} °C: {} vs {expected}",
            voltages[out]
        );
    }
}

#[test]
fn temperature_sweep_uses_consistent_dc_bias_and_returns_only_node_voltages() {
    let mut circuit = parse_netlist(
        "* Resistor-fed diode\nV1 in 0 5\nR1 in out 1k\nD1 out 0 DMODEL\n.MODEL DMODEL D\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let nominal = DCAnalysis::new().run(&circuit).unwrap();
    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 27.0, 85.0, 2)
        .unwrap();
    assert_eq!(result.node_voltages[0], nominal);
    assert_eq!(nominal.len(), 2);
    assert!(result.node_voltages[1][out] < nominal[out]);
}

#[test]
fn unsupported_devices_and_bad_temperature_bounds_are_rejected() {
    let mut circuit = Circuit::default();
    let drain = circuit.get_or_create_node("d");
    let gate = circuit.get_or_create_node("g");
    circuit.add_element(Box::new(BSIM3::new("M1", drain, gate, 0, 0)));
    let sweep = ParamSweepAnalysis::new();
    let err = sweep
        .sweep_temp(&mut circuit, 10.0, 20.0, 2)
        .unwrap_err()
        .to_string();
    assert!(err.contains("M1") && err.contains("unsupported"), "{err}");

    let mut circuit = parse_netlist(DIODE).unwrap();
    for points in [0, 1_000_001, usize::MAX] {
        assert!(matches!(
            sweep.sweep_temp(&mut circuit, 27.0, 30.0, points),
            Err(SpicError::Analysis(_))
        ));
    }
    for bad in [f64::NAN, f64::INFINITY, -273.15, -400.0] {
        for (a, b) in [(bad, 27.0), (27.0, bad)] {
            assert!(matches!(
                sweep.sweep_temp(&mut circuit, a, b, 2),
                Err(SpicError::Analysis(_))
            ));
        }
    }
    assert!(parse_netlist("* Invalid model\nD1 out 0 DREF\n.MODEL DREF D(TNOM=-300)\n").is_err());
}

#[test]
fn non_nominal_temperature_is_restored_after_success_or_failure() {
    let mut circuit = parse_netlist(DIODE).unwrap();
    let index = circuit
        .elements()
        .iter()
        .position(|el| el.as_any().is::<Diode>())
        .unwrap();
    circuit.elements_mut()[index].set_temperature(60.0);
    let original = DCAnalysis::new().run(&circuit).unwrap();
    let mut sweep = ParamSweepAnalysis::new();
    sweep.sweep_temp(&mut circuit, -20.0, 60.0, 2).unwrap();
    assert_eq!(circuit.elements()[index].get_temperature(), 60.0);
    // IS underflows on the second sample.
    let error = sweep.sweep_temp(&mut circuit, 27.0, -273.0, 2).unwrap_err();
    assert!(error.to_string().contains("D1"), "{error}");
    assert_eq!(circuit.elements()[index].get_temperature(), 60.0);
    sweep.inner.max_iterations = 1;
    assert!(matches!(
        sweep.sweep_temp(&mut circuit, 27.0, 45.0, 2),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    let diode = circuit.elements()[index]
        .as_any()
        .downcast_ref::<Diode>()
        .unwrap();
    assert_eq!(diode.get_temperature(), 60.0);
    assert_eq!(diode.is, 1e-14);
    assert_eq!(diode.vt, VT);
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), original);
}

#[test]
fn high_ideality_diode_bias_can_exceed_one_point_two_volts() {
    for rs in [0.0, 5.0, 1000.0] {
        let circuit = parse_netlist(&format!(
            "* High-ideality diode\nI1 0 out 1m\nD1 out 0 DREF\n.MODEL DREF D(N=2 RS={rs})\n"
        ))
        .unwrap();
        let expected = 2.0 * VT * (1e-3_f64 / 1e-14).ln_1p() + 1e-3 * rs;
        let voltage = DCAnalysis::new().run(&circuit).unwrap()[0];
        assert!(
            (voltage - expected).abs() < 2e-6,
            "Rs={rs}: {voltage} vs {expected}"
        );
    }
}

#[test]
fn junction_potential_is_distinct_from_thermal_voltage() {
    let circuit =
        parse_netlist("* Junction potential\nI1 0 out 1m\nD1 out 0 DREF\n.MODEL DREF D(VJ=0.7)\n")
            .unwrap();
    let expected = VT * (1e-3_f64 / 1e-14).ln_1p();
    let voltage = DCAnalysis::new().run(&circuit).unwrap()[0];
    assert!((voltage - expected).abs() < 2e-6, "{voltage} vs {expected}");
}
