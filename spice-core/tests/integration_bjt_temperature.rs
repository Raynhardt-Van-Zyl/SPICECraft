use spice_core::circuit::elements::VT;
use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis},
    circuit::{elements::BJT, Element},
    engine::{AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession},
    netlist::assemble_document_with_source_fallback,
    parser::{parse_netlist, parse_netlist_document},
    stamping::ComplexEquationSystem,
    SpicError,
};

// For a diode-connected transistor VBC = 0. The source supplies collector
// and base current, so I = (1 + 1/BF) * IS * (exp(VBE/VT) - 1).
// Tying emitter to base instead gives the reverse counterpart using BR.
fn junction_voltage(vt: f64, is: f64, beta: f64) -> f64 {
    vt * (1e-3 / (is * (1.0 + beta.recip()))).ln_1p()
}

#[test]
fn opposite_polarities_follow_the_current_biased_temperature_law() {
    let mut session = SimulationSession::from_netlist(
        "* Matched opposite junctions
         I1 0 npn 1m
         I2 pnp 0 1m
         Q1 npn npn 0 0 QN
         Q2 pnp pnp 0 0 QP
         .MODEL QN NPN
         .MODEL QP PNP",
    )
    .unwrap();
    let npn = session.circuit().get_node_index("npn").unwrap() - 1;
    let pnp = session.circuit().get_node_index("pnp").unwrap() - 1;
    let nominal = DCAnalysis::new().run(session.circuit()).unwrap();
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
    assert_eq!(result.node_voltages.len(), 6);
    for (&temperature, sample) in result.step_values.iter().zip(&result.node_voltages) {
        let ratio = (temperature + 273.15) / 300.15;
        let is = 1e-15 * ratio.powi(3) * (1.11 * (1.0 - ratio.recip()) / VT).exp();
        let expected = junction_voltage(VT * ratio, is, 100.0);
        assert!(
            (sample[npn] - expected).abs() < 2e-6,
            "at {temperature} °C: {} vs {expected}",
            sample[npn]
        );
        assert!(
            (sample[pnp] + expected).abs() < 2e-6,
            "at {temperature} °C: {} vs -{expected}",
            sample[pnp]
        );
    }
    assert_eq!(DCAnalysis::new().run(session.circuit()).unwrap(), nominal);
}

#[test]
fn nondefault_reference_and_gain_exponent_scale_both_junctions() {
    let mut circuit = parse_netlist(
        "* Forward and reverse bias
         I1 0 f 1m
         I2 0 r 1m
         Q1 f f 0 0 QMOD
         Q2 0 r r 0 QMOD
         .MODEL QMOD NPN(IS=2e-14 BF=5 BR=2 TNOM=20 EG=0.9 XTI=2 XTB=1.5)",
    )
    .unwrap();
    let f = circuit.get_node_index("f").unwrap() - 1;
    let r = circuit.get_node_index("r").unwrap() - 1;
    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 100.0, 20.0, 3)
        .unwrap();
    for (&temperature, sample) in result.step_values.iter().zip(&result.node_voltages) {
        let ratio = (temperature + 273.15) / 293.15;
        let vt_nom = VT * 293.15 / 300.15;
        let is = 2e-14 * ratio.powi(2) * (0.9 * (1.0 - ratio.recip()) / vt_nom).exp();
        for (index, gain) in [(f, 5.0), (r, 2.0)] {
            let expected = junction_voltage(vt_nom * ratio, is, gain * ratio.powf(1.5));
            assert!(
                (sample[index] - expected).abs() < 2e-6,
                "at {temperature} °C: {} vs {expected}",
                sample[index]
            );
        }
    }
}

#[test]
fn small_signal_transconductance_tracks_the_same_temperature_as_dc_current() {
    let mut bjt = BJT::new("Q1", 1, 2, 3, 0);
    assert!(bjt.capabilities().supports_temperature);
    bjt.set_temperature(70.0);
    let mut equations = ComplexEquationSystem::new(3);
    bjt.stamp_ac(&mut equations, 0.0);
    let gm = -equations.matrix_entries[&(0, 2)].re;
    let (ic, ib, ie) = bjt.terminal_currents(0.7, 0.0);
    let vt = VT * 343.15 / 300.15;
    // dIc/dVbe = (Ic + IS)/VT. At VBE=0.7 V and VBC=0, the reverse
    // saturation correction is exp(-VBE/VT) times the forward current.
    let expected = ic / (vt * (1.0 - (-0.7_f64 / vt).exp()));
    assert!((gm - expected).abs() < 1e-12 * expected);
    assert!((ic + ib + ie).abs() < 1e-12 * ic);
    let (_, _, _, forward_slope, _) = bjt.ebers_moll(0.7, 0.0);
    assert!((gm - forward_slope).abs() < 1e-12 * expected);
}

#[test]
fn sweep_restores_local_temperatures_and_nominal_model_after_errors() {
    let mut circuit = parse_netlist(
        "* Independent devices
         Q1 x x 0 0 QREF
         Q2 y y 0 0 QREF
         I1 0 x 1m
         I2 0 y 1m
         .MODEL QREF NPN(IS=2e-14 BF=25 XTB=1)",
    )
    .unwrap();
    circuit.elements_mut()[0].set_temperature(50.0);
    circuit.elements_mut()[1].set_temperature(10.0);
    let before = DCAnalysis::new().run(&circuit).unwrap();
    let mut sweep = ParamSweepAnalysis::new();
    sweep.sweep_temp(&mut circuit, 27.0, 85.0, 2).unwrap();
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), before);
    // First sample is valid. The second underflows IS.
    let error = sweep.sweep_temp(&mut circuit, 27.0, -273.0, 2).unwrap_err();
    assert!(error.to_string().contains("Q1"), "{error}");
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), before);
    sweep.inner.max_iterations = 1;
    assert!(matches!(
        sweep.sweep_temp(&mut circuit, 27.0, 85.0, 2),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    for (index, original) in [(0, 50.0), (1, 10.0)] {
        let bjt = circuit.elements()[index]
            .as_any()
            .downcast_ref::<BJT>()
            .unwrap();
        assert_eq!(bjt.get_temperature(), original);
        assert_eq!(bjt.model.is, 2e-14);
        assert_eq!(bjt.model.bf, 25.0);
        assert_eq!(bjt.model.tnom, 27.0);
    }
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), before);
}

#[test]
fn malformed_transistor_models_cannot_fall_back_to_generic_npn() {
    for bad in [
        "TNOM=-273.15",
        "EG=-1",
        "IS=0",
        "BF=0",
        "BR=-1",
        "TNOM=20 XTI=1e99",
        "TNOM=20 XTB=1e99",
    ] {
        for body in [
            "Q1 x x 0 0 QBAD",
            ".SUBCKT CELL in\nQ1 in in 0 QBAD\n.ENDS\nX1 x CELL",
            "D1 z 0\nQ1 x x 0 0 QBAD",
        ] {
            let deck = format!("* Invalid temperature model\n{body}\n.MODEL QBAD PNP({bad})\n");
            let document = parse_netlist_document(&deck).unwrap();
            let Err(error) = assemble_document_with_source_fallback(&document) else {
                panic!("accepted {deck}");
            };
            assert!(error.to_string().contains("QBAD"), "{deck} -> {error}");
        }
    }
}
