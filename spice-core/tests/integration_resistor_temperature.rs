use num_complex::Complex64;
use spice_core::{
    analysis::{noise::KB, DCAnalysis, DCSweepAnalysis, NoiseAnalysis},
    circuit::{elements::Resistor, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, parse_prepared_netlist},
};
use std::f64::consts::TAU;

const GMIN: f64 = 1e-12;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 2e-8,
        "got {actual:e}, expected {expected:e}"
    );
}

fn check_nominal(circuit: &Circuit, index: usize, nominal: f64, celsius: f64) {
    let element = &circuit.elements()[index];
    let resistor = element.as_any().downcast_ref::<Resistor>().unwrap();
    assert_eq!(resistor.value, nominal);
    assert_eq!(element.get_value(), nominal);
    assert_eq!(element.get_temperature(), celsius);
}

fn run(deck: &str) -> RunOutput {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    session.run(AnalysisRequest::Infer).unwrap()
}

#[test]
fn repeated_temperature_changes_use_the_nominal_value_and_model_reference() {
    for (instance, tnom) in [
        ("TC=.004 TC2=20u", 27.),
        ("TC1=.004 TC2=20u", 27.),
        ("hot TC2=20u", 20.),
    ] {
        let mut circuit = parse_netlist(&format!(
            "I1 0 out 1m\nR1 out 0 2k {instance}\n.MODEL hot R(TC1=.004 TC2=-10u TNOM=20)\n"
        ))
        .unwrap();
        for celsius in [27., -20., 77., 20., 77.] {
            circuit.set_temperature(celsius).unwrap();
            let delta = celsius - tnom;
            let effective = 2000. * (1. + 0.004 * delta + 20e-6 * delta * delta);
            let voltage = DCAnalysis::new().run(&circuit).unwrap()[0];
            close(voltage, 1e-3 / (effective.recip() + GMIN));
            check_nominal(&circuit, 1, 2000., celsius);
        }
    }
}

#[test]
fn nested_temperature_and_nominal_resistance_sweeps_commute_and_restore_the_bias() {
    for temp_first in [true, false] {
        let axes = if temp_first {
            "TEMP 70 -30 -50 R1 500 2k 500"
        } else {
            "R1 500 2k 500 TEMP 70 -30 -50"
        };
        let deck = format!(
            "I1 0 out 1m\nR1 out 0 1k hot TC2=20u\n.MODEL hot R(TC1=.004 TC2=-10u TNOM=20)\n\
             .TEMP 43\n.DC {axes}\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let RunOutput::NestedDcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a nested DC sweep")
        };
        let (temperatures, resistances) = if temp_first {
            (result.inner_values, result.outer_values)
        } else {
            (result.outer_values, result.inner_values)
        };
        assert_eq!(temperatures, [70., 20., -30.]);
        assert_eq!(resistances, [500., 1000., 1500., 2000.]);
        assert_eq!(result.node_voltages.len(), 12);
        // The instance overrides only the quadratic term. At ΔT=±50 °C
        // this contributes +5% on top of the model's ±20% linear change.
        for (i, scale) in [1.25, 1., 0.85].into_iter().enumerate() {
            for (j, &nominal) in resistances.iter().enumerate() {
                let index = if temp_first { j * 3 + i } else { i * 4 + j };
                close(
                    result.node_voltages[index][0],
                    1e-3 / (1. / (scale * nominal) + GMIN),
                );
            }
        }
        assert_eq!(session.circuit().ambient_temperature_c(), Some(43.));
        check_nominal(session.circuit(), 1, 1000., 43.);
        let restored = DCAnalysis::new().run(session.circuit()).unwrap()[0];
        close(restored, 1. + 0.004 * 23. + 20e-6 * 23. * 23.);
    }
}

#[test]
fn transfer_uses_hot_resistances_and_sensitivity_differentiates_nominal_ohms() {
    let deck = "V1 in 0 6\nR1 in out 1200 TC1=.004 TC2=20u\nR2 out 0 2k TC=-.002\n.TEMP 77\n";
    // At ΔT=50 °C, R1=1.25 R1nom and R2=0.9 R2nom.
    let (r1, r2) = (1500., 1800.);
    let total = r1 + r2;
    let RunOutput::TransferFunction { result } = run(&format!("{deck}.TF V(out) V1\n")) else {
        panic!("expected a transfer function")
    };
    close(result.gain, r2 / total);
    close(result.input_impedance, total);
    close(result.output_impedance, r1 * r2 / total);
    let RunOutput::Sensitivity { result } = run(&format!("{deck}.SENS V(out)\n")) else {
        panic!("expected sensitivities")
    };
    close(result.output_voltage, 6. * r2 / total);
    for (name, derivative, normalized) in [
        ("V1", r2 / total, 1.),
        ("R1", -6. * 1.25 * r2 / total.powi(2), -r1 / total),
        ("R2", 6. * 0.9 * r1 / total.powi(2), r1 / total),
    ] {
        let value = result
            .sensitivities
            .iter()
            .find(|entry| entry.element_name == name)
            .unwrap();
        close(value.sensitivity, derivative);
        close(value.normalized_sensitivity, normalized);
    }
}

const RC: &str = "V1 in 0 DC 1 AC 1\nR1 in out 1k TC=.005\nC1 out 0 1u\n.TEMP 77\n";
const R_HOT: f64 = 1250.;
const C: f64 = 1e-6;

fn rc_gain(frequency: f64) -> Complex64 {
    1. / Complex64::new(1. + GMIN * R_HOT, TAU * frequency * R_HOT * C)
}

#[test]
fn ac_filter_and_pole_follow_the_hot_rc_time_constant() {
    let RunOutput::Ac { results, .. } = run(&format!("{RC}.AC DEC 1 1 100k\n")) else {
        panic!("expected AC data")
    };
    assert_eq!(results.len(), 6);
    for sample in results {
        let expected = rc_gain(sample.frequency);
        assert!((sample.voltages[1] - expected).norm() < 1e-8 * expected.norm());
    }
    let RunOutput::PoleZero { result } = run(&format!("{RC}.PZ in 0 out 0 VOL PZ\n")) else {
        panic!("expected poles and zeros")
    };
    assert!(result.zero_real.is_empty());
    assert_eq!(result.pole_real.len(), 1);
    close(result.pole_real[0], -(1. / R_HOT + GMIN) / C);
    assert!(result.pole_imag[0].abs() < 1e-8);
}

#[test]
fn johnson_noise_uses_both_operating_kelvin_and_effective_ohms() {
    let circuit = parse_netlist(RC).unwrap();
    let samples = NoiseAnalysis::new(1., 1e5, 6)
        .run_with_input(&circuit, "V1")
        .unwrap();
    let density = (4. * KB * (77. + 273.15) * R_HOT).sqrt();
    assert_eq!(samples.len(), 6);
    for sample in samples {
        let gain = rc_gain(sample.output.frequency);
        close(sample.input_noise.unwrap(), density);
        close(sample.output.total_noise, density * gain.norm());
    }
    check_nominal(&circuit, 1, 1000., 77.);
}

#[test]
fn transient_charging_follows_the_hot_rc_time_constant() {
    let RunOutput::Transient { result, .. } = run(&format!("{RC}.TRAN 2u 2.5m 0 2u UIC\n")) else {
        panic!("expected transient data")
    };
    assert_eq!(result.time_points.last(), Some(&2.5e-3));
    for (time, actual) in result.node_voltage(2) {
        let expected = 1. - (-time / (R_HOT * C)).exp();
        // Include the startup backward Euler step at dt/RC ≤ 0.0016.
        assert!(
            (actual - expected).abs() < 5e-6,
            "{time} s: {actual} vs {expected}"
        );
    }
}

#[test]
fn nonpositive_interior_resistance_rejects_the_temperature_and_restores_local_settings() {
    // Relative to 27 °C, the scale is positive at ΔT=0 and 100 but
    // negative at ΔT=50. Checking only sweep bounds would miss the error.
    let mut circuit =
        parse_netlist("I1 0 out 1m\nR1 out 0 1k TC1=-.04 TC2=350u\n.TEMP 37\n").unwrap();
    circuit.elements_mut()[1].set_temperature(32.);
    let initial = DCAnalysis::new().run(&circuit).unwrap();
    assert!(circuit.set_temperature(77.).is_err());
    for (target, start, stop, step) in [("TEMP", 27., 127., 50.), ("R1", 1e3, 0., -500.)] {
        assert!(DCSweepAnalysis::new()
            .sweep_step(&mut circuit, target, start, stop, step)
            .is_err());
        assert_eq!(circuit.ambient_temperature_c(), Some(37.));
        check_nominal(&circuit, 1, 1000., 32.);
        assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), initial);
    }
}

#[test]
fn combined_overflow_fails_on_the_final_pair_and_rolls_back_both_axes() {
    let deck = "I1 0 out 1m\nR1 out 0 1k TC=.02\nR2 out 0 1k\n.TEMP 37\n";
    // The hot factor is 3. All pairs except (127 °C, 1e308 Ω) remain finite.
    for valid in [
        "TEMP 27 127 100 R1 5e307 5e307 1",
        "R1 5e307 1e308 5e307 TEMP 27 27 1",
    ] {
        let RunOutput::NestedDcSweep { result, .. } = run(&format!("{deck}.DC {valid}\n")) else {
            panic!("expected a nested DC sweep")
        };
        assert_eq!(result.node_voltages.len(), 2);
    }
    for axes in [
        "TEMP 27 127 100 R1 5e307 1e308 5e307",
        "R1 5e307 1e308 5e307 TEMP 27 127 100",
    ] {
        let mut session = SimulationSession::from_netlist(&format!("{deck}.DC {axes}\n")).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err();
        assert!(error.to_string().contains("R1"), "{axes}: {error}");
        assert_eq!(session.circuit().ambient_temperature_c(), Some(37.));
        check_nominal(session.circuit(), 1, 1000., 37.);
        let voltage = DCAnalysis::new().run(session.circuit()).unwrap()[0];
        close(voltage, 1e-3 / (1. / 1200. + 1. / 1000. + GMIN));
    }
}

#[test]
fn only_the_simultaneous_trial_values_must_have_a_finite_resistance() {
    // The unswept 1e308 Ω resistor would overflow at 127 °C. In this
    // sweep each hot trial actually uses a much smaller nominal value.
    for axes in ["TEMP 27 127 100 R1 1k 2k 1k", "R1 1k 2k 1k TEMP 27 127 100"] {
        let deck = format!("I1 0 out 1m\nR1 out 0 1e308 TC=.02\nR2 out 0 1k\n.DC {axes}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::NestedDcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a nested DC sweep")
        };
        assert_eq!(result.node_voltages.len(), 4);
        close(
            result.node_voltages[3][0],
            1e-3 / (1. / 6000. + 1. / 1000. + GMIN),
        );
        check_nominal(session.circuit(), 1, 1e308, 27.);
        assert_eq!(session.circuit().ambient_temperature_c(), None);
    }
}
