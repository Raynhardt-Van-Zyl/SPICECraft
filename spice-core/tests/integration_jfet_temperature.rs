use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis},
    circuit::{
        elements::{CurrentSource, JFETPolarity, Resistor, VoltageSource, JFET},
        Circuit, Element,
    },
    SpicError,
};

const POLARITIES: [(JFETPolarity, f64); 2] =
    [(JFETPolarity::NChannel, 1.), (JFETPolarity::PChannel, -1.)];

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-8 * expected.abs(),
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn two_gate_junctions_follow_saturation_current_and_ideality_scaling() {
    for (polarity, sign) in POLARITIES {
        let mut circuit = Circuit::new("forward biased gate");
        let gate = circuit.get_or_create_node("gate");
        let mut j = JFET::new("J1", 0, gate, 0);
        assert!(j.capabilities().supports_temperature);
        assert_eq!(j.get_temperature(), 27.);
        j.model.polarity = polarity;
        j.model.tnom = 20.;
        j.model.n = 1.4;
        j.model.is = 2e-12;
        j.model.xti = 2.;
        j.model.eg = 0.85;
        circuit.add_element(Box::new(j));
        let current = 200e-6;
        circuit.add_element(Box::new(CurrentSource::new("Ig", 0, gate, sign * current)));

        let sweep = ParamSweepAnalysis::new()
            .sweep_temperatures(&mut circuit, &[100., 20., -25., 20.])
            .unwrap();
        // D and S are grounded, leaving two identical gate junctions in
        // parallel. Invert the junction law at half the injected current.
        let k_over_q = 1.380_649e-23 / 1.602_176_634e-19;
        let nominal_vt: f64 = 1.4 * k_over_q * 293.15;
        for (&temperature, row) in sweep.step_values.iter().zip(sweep.node_voltages) {
            let vt = 1.4 * k_over_q * (temperature + 273.15);
            let is = 2e-12
                * (vt / nominal_vt).powi(2)
                * (0.85 * (nominal_vt.recip() - vt.recip())).exp();
            let expected = vt * (current / (2. * is)).ln_1p();
            close(sign * row[gate - 1], expected);
        }
        assert_eq!(circuit.ambient_temperature_c(), None);
        assert_eq!(circuit.elements()[0].get_temperature(), 27.);
    }
}

#[test]
fn tcv_and_bex_rebias_the_loaded_channel_in_either_orientation() {
    for (polarity, sign) in POLARITIES {
        for reverse in [false, true] {
            let mut circuit = Circuit::new("saturated JFET");
            let rail = circuit.get_or_create_node("rail");
            let gate = circuit.get_or_create_node("gate");
            let out = circuit.get_or_create_node("out");
            let (d, s) = if reverse { (0, out) } else { (out, 0) };
            let mut j = JFET::new("J1", d, gate, s);
            j.model.polarity = polarity;
            j.model.is = 0.;
            j.model.tnom = 20.;
            j.model.beta = 200e-6;
            j.model.vto = -2.;
            j.model.lambda = 0.02;
            j.model.tcv = 2e-3;
            j.model.bex = -1.5;
            circuit.add_element(Box::new(j));
            circuit.add_element(Box::new(VoltageSource::dc("Vdd", rail, 0, sign * 5.)));
            circuit.add_element(Box::new(VoltageSource::dc("Vg", gate, 0, sign * -0.5)));
            circuit.add_element(Box::new(Resistor::new("Rd", rail, out, 2e3)));

            let result = ParamSweepAnalysis::new()
                .sweep_temp(&mut circuit, -20., 100., 4)
                .unwrap();
            for (temp, row) in result.step_values.iter().zip(result.node_voltages) {
                let overdrive = 1.5 + 2e-3 * (temp - 20.);
                let beta = 200e-6 * (293.15 / (temp + 273.15)).powf(1.5);
                let current = beta * overdrive.powi(2);
                // In saturation (5-V)/Rd = beta*u²*(1+lambda*V) + Gmin*V.
                let expected = (5. - 2e3 * current) / (1. + 2e3 * (0.02 * current + 1e-12));
                assert!(expected > overdrive);
                close(sign * row[out - 1], expected);
            }
        }
    }
}

#[test]
fn channel_overrides_take_precedence_independently_including_zero() {
    let mut j = JFET::new("J1", 1, 2, 0);
    j.model.tnom = 20.;
    j.model.vto = -2.;
    j.model.beta = 100e-6;
    j.model.bex = -1.;
    j.model.tcv = 1e-3;
    j.set_temperature(70.);
    let fallback_beta = 100e-6 * 293.15 / 343.15;
    for (vtotc, betatce, expected_overdrive, expected_beta) in [
        (Some(0.), None, 1., fallback_beta),
        (None, Some(0.), 1.05, 100e-6),
        (Some(0.), Some(0.), 1., 100e-6),
        (Some(2e-3), Some(-0.4), 0.9, 100e-6 * 1.01_f64.powi(-20)),
    ] {
        j.model.vtotc = vtotc;
        j.model.betatce = betatce;
        let (ids, gm, _) = j.ids(-1., 4.);
        close(ids, expected_beta * expected_overdrive * expected_overdrive);
        close(gm, 2. * expected_beta * expected_overdrive);
    }
    assert_eq!(j.model.vto, -2.);
    assert_eq!(j.model.beta, 100e-6);
}

#[test]
fn rejected_channel_scaling_restores_all_models_and_ambient() {
    let mut circuit = Circuit::new("independent temperatures");
    let gate = circuit.get_or_create_node("gate");
    circuit.add_element(Box::new(JFET::new("J1", 0, gate, 0)));
    let mut second = JFET::new("J2", 0, 0, 0);
    // The beta factor is finite around 27 °C and overflows at 100 °C.
    second.model.betatce = Some(1200.);
    circuit.add_element(Box::new(second));
    circuit.add_element(Box::new(CurrentSource::new("Ig", 0, gate, 1e-3)));
    circuit.set_temperature(27.).unwrap();
    circuit.elements_mut()[0].set_temperature(35.);
    circuit.elements_mut()[1].set_temperature(26.);
    let original = DCAnalysis::new().run(&circuit).unwrap();
    let check = |c: &Circuit| {
        assert_eq!(c.ambient_temperature_c(), Some(27.));
        assert_eq!(c.elements()[0].get_temperature(), 35.);
        assert_eq!(c.elements()[1].get_temperature(), 26.);
        assert_eq!(DCAnalysis::new().run(c).unwrap(), original);
    };
    let mut sweep = ParamSweepAnalysis::new();
    sweep.sweep_temp(&mut circuit, 26., 28., 3).unwrap();
    check(&circuit);
    let error = circuit.set_temperature(100.).unwrap_err();
    assert!(error.to_string().contains("J2"), "{error}");
    check(&circuit);
    let error = sweep
        .sweep_temperatures(&mut circuit, &[27., 100.])
        .unwrap_err();
    assert!(error.to_string().contains("J2"), "{error}");
    check(&circuit);
    sweep.inner.max_iterations = 1;
    assert!(matches!(
        sweep.sweep_temp(&mut circuit, 27., 28., 2),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    check(&circuit);
}

#[test]
fn invalid_programmatic_coefficients_are_rejected_before_a_solve() {
    let invalid: [fn(&mut JFET); 8] = [
        |j| j.model.tnom = -273.15,
        |j| j.model.n = 0.,
        |j| j.model.eg = -1.,
        |j| j.model.xti = f64::NAN,
        |j| j.model.tcv = f64::INFINITY,
        |j| j.model.bex = f64::NEG_INFINITY,
        |j| j.model.vtotc = Some(f64::NAN),
        |j| j.model.betatce = Some(f64::INFINITY),
    ];
    for invalidate in invalid {
        let mut circuit = Circuit::new("invalid coefficients");
        let gate = circuit.get_or_create_node("gate");
        let mut device = JFET::new("Jbad", 0, gate, 0);
        invalidate(&mut device);
        circuit.add_element(Box::new(device));
        let error = circuit.set_temperature(60.).unwrap_err();
        assert!(error.to_string().contains("Jbad"), "{error}");
        assert_eq!(circuit.ambient_temperature_c(), None);
        assert_eq!(circuit.elements()[0].get_temperature(), 27.);
    }
}
