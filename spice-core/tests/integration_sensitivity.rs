use spice_core::{
    analysis::{sens::SensValue, SensResult, SensitivityAnalysis},
    parser::parse_netlist,
    SpicError,
};

fn parameter<'a>(result: &'a SensResult, name: &str) -> &'a SensValue {
    let entry = result
        .sensitivities
        .iter()
        .find(|s| s.element_name == name)
        .unwrap();
    assert_eq!(entry.parameter, "VALUE");
    entry
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 1e-8,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn unbiased_and_tiny_drives_have_the_same_divider_gain() {
    let mut circuit = parse_netlist("V1 in 0 AC 2\nR1 in out 2k\nR2 out 0 1k\n").unwrap();
    let gain = 1. / (3. + 2e-9); // Include the output's 1 pS shunt.
    for drive in [0., 1e-42, -1e-31] {
        circuit.elements_mut()[0].set_value(drive);
        let result = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();
        let v1 = parameter(&result, "V1");
        close(v1.sensitivity, gain);
        if drive == 0. {
            assert_eq!(result.output_voltage, 0.);
            assert_eq!(v1.normalized_sensitivity, 0.);
        } else {
            close(result.output_voltage, drive * gain);
            close(v1.normalized_sensitivity, 1.);
            close(parameter(&result, "R1").normalized_sensitivity, -2. / 3.);
            close(parameter(&result, "R2").normalized_sensitivity, 2. / 3.);
        }
        assert_eq!(circuit.elements()[0].get_value(), drive);
    }
}

#[test]
fn floating_current_source_gives_signed_transresistance_even_with_a_large_offset() {
    let mut circuit =
        parse_netlist("I1 a b 0\nIa 0 a 1m\nIb 0 b 2m\nRa a 0 1k\nRb b 0 2k\n").unwrap();
    for current in [0., -1e-30, 1e-18] {
        circuit.elements_mut()[0].set_value(current);
        for (node, expected) in [("a", -1e3), ("b", 2e3)] {
            let result = SensitivityAnalysis::new().run(&mut circuit, node).unwrap();
            let source = parameter(&result, "I1");
            close(source.sensitivity, expected);
            if current == 0. {
                assert_eq!(source.normalized_sensitivity, 0.);
            } else {
                close(
                    source.normalized_sensitivity,
                    current * expected / result.output_voltage,
                );
            }
        }
        assert_eq!(circuit.elements()[0].get_value(), current);
    }
}

const VT: f64 = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;

#[test]
fn zero_current_diode_uses_the_equilibrium_slope_including_the_shunt() {
    let mut circuit =
        parse_netlist("I1 0 out 0\nD1 out 0 DM\n.MODEL DM D(IS=1e-14 N=1)\n").unwrap();
    // At equilibrium dI/dV = IS/VT. A fixed current perturbation comparable
    // to IS would leave the linear region and can grossly skew this derivative.
    let result = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();
    // The Newton iteration approaches equilibrium to within voltage tolerance.
    assert!(result.output_voltage.abs() < 1e-9);
    assert_eq!(result.sensitivities.len(), 1);
    close(
        parameter(&result, "I1").sensitivity,
        1. / (1e-12 + 1e-14 / VT),
    );
    let mut analysis = SensitivityAnalysis::new();
    analysis.newton.max_iterations = 1;
    assert!(matches!(
        analysis.run(&mut circuit, "out"),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    assert_eq!(circuit.elements()[0].get_value(), 0.);
}

#[test]
fn biased_diode_gain_and_resistance_derivative_follow_implicit_kcl() {
    let mut circuit =
        parse_netlist("V1 in 0 1\nR1 in out 1k\nD1 out 0 DM\n.MODEL DM D(IS=1e-14 N=1)\n").unwrap();
    let result = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();
    let v = result.output_voltage;
    assert!((0.5..0.8).contains(&v));
    // Differentiate (Vin - V)/R = IS (exp(V/VT) - 1) + Gmin V.
    let gd = 1e-14 / VT * (v / VT).exp();
    let gain = 1. / (1. + 1e3 * (gd + 1e-12));
    close(parameter(&result, "V1").sensitivity, gain);
    close(parameter(&result, "R1").sensitivity, -(1. - v) / 1e3 * gain);
}

#[test]
fn immutable_gains_are_omitted_and_ideal_storage_values_have_zero_dc_derivatives() {
    let mut circuit =
        parse_netlist("V1 in 0 0\nG1 0 mid in 0 1m\nL1 mid out 1m\nR1 out 0 1k\nC1 out 0 1u\n")
            .unwrap();
    let result = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();
    let names: Vec<_> = result
        .sensitivities
        .iter()
        .map(|s| s.element_name.as_str())
        .collect();
    assert_eq!(names, ["V1", "L1", "R1", "C1"]);
    close(parameter(&result, "V1").sensitivity, 1.);
    for name in ["L1", "C1"] {
        assert_eq!(parameter(&result, name).sensitivity, 0.);
    }
    for invalid in [-1., f64::NAN] {
        circuit.elements_mut()[4].set_value(invalid);
        let error = SensitivityAnalysis::new()
            .run(&mut circuit, "out")
            .unwrap_err();
        assert!(error.to_string().contains("C1"), "{error}");
        assert_eq!(
            circuit.elements()[4].get_value().to_bits(),
            invalid.to_bits()
        );
    }
}

#[test]
fn failure_on_second_live_trial_restores_a_negative_source() {
    // The positive step is finite, but the negative step overflows V(out).
    let mut circuit = parse_netlist("V1 in 0 -1.797692\nB1 out 0 V={1e308*V(in)}\n").unwrap();
    let error = SensitivityAnalysis::new()
        .run(&mut circuit, "out")
        .unwrap_err();
    assert!(matches!(error, SpicError::Solver(_)), "{error}");
    assert_eq!(circuit.elements()[0].get_value(), -1.797692);
}

#[test]
fn sparse_unidirectional_stages_propagate_voltage_and_current_derivatives() {
    // More than 100 nodes selects the sparse solver. Each VCCS points
    // forward only, so the adjoint has the opposite sparsity pattern.
    let mut deck = String::from("V1 x0 0 1\n");
    for i in 1..=112 {
        deck.push_str(&format!("G{i} 0 x{i} x{} 0 1m\nR{i} x{i} 0 1k\n", i - 1));
    }
    deck.push_str("Iprobe 0 x56 0\n");
    let mut circuit = parse_netlist(&deck).unwrap();
    let result = SensitivityAnalysis::new()
        .run(&mut circuit, "x112")
        .unwrap();
    let stage = 1.0_f64 / (1. + 1e-9);
    close(result.output_voltage, stage.powi(112));
    close(parameter(&result, "V1").sensitivity, stage.powi(112));
    close(
        parameter(&result, "Iprobe").sensitivity,
        1e3 * stage.powi(57),
    );
    close(parameter(&result, "R56").normalized_sensitivity, stage);
}
