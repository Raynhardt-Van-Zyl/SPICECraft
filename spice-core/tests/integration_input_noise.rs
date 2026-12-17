use num_complex::Complex64;
use spice_core::{
    analysis::{
        noise::{NoiseInputKind, KB, Q, T},
        ACAnalysis, ACSweepMode, NoiseAnalysis,
    },
    circuit::elements::{CurrentSource, VoltageSource},
    parser::parse_netlist,
    SpicError,
};
use std::f64::consts::TAU;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 1e-7,
        "{actual:e} vs {expected:e}"
    );
}

fn complex_close(actual: Complex64, expected: Complex64) {
    assert!(
        (actual - expected).norm() < 1e-7 * expected.norm(),
        "{actual} vs {expected}"
    );
}

#[test]
fn voltage_input_uses_a_unit_drive_and_keeps_output_results_intact() {
    for (terminals, sign) in [("in 0", 1.), ("0 in", -1.)] {
        let circuit = parse_netlist(&format!(
            "Vin {terminals} DC 2 AC 7 90\nI2 0 out AC 50 30\nR1 in out 1k\nC1 out 0 1u\n"
        ))
        .unwrap();
        let analysis = NoiseAnalysis::new(1., 1e5, 6);
        let original = analysis.run(&circuit).unwrap();
        let results = analysis.run_with_input(&circuit, "vIN").unwrap();
        assert_eq!(results.len(), 6);
        for (sample, point) in results.iter().zip(original) {
            let transfer = sign / Complex64::new(1., TAU * point.frequency * 1e-3);
            assert_eq!(sample.input_kind, NoiseInputKind::Voltage);
            complex_close(sample.transfer, transfer);
            close(sample.gain(), transfer.norm());
            close(sample.input_noise.unwrap(), (4. * KB * T * 1000.).sqrt());
            assert_eq!(sample.output.frequency, point.frequency);
            assert_eq!(sample.output.total_noise, point.total_noise);
            assert_eq!(sample.output.contributions.len(), 1);
            assert_eq!(
                sample.output.contributions[0].value,
                point.contributions[0].value
            );
        }
    }
}

#[test]
fn floating_current_input_respects_both_pins_and_differential_output_signs() {
    let circuit =
        parse_netlist("I1 left right 0\nRl left 0 1k\nCl left 0 1u\nRr right 0 2k\n").unwrap();
    for (p, n, sign) in [("LEFT", "right", -1.), ("right", "left", 1.)] {
        let results = NoiseAnalysis::new(0., 1000., 3)
            .output_node(p)
            .ref_node(n)
            .run_sweep_with_input(&circuit, "i1", ACSweepMode::Linear)
            .unwrap();
        assert_eq!(results.len(), 3);
        for (i, point) in results.iter().enumerate() {
            let frequency = i as f64 * 500.;
            assert_eq!(point.output.frequency, frequency);
            assert_eq!(point.input_kind, NoiseInputKind::Current);
            let left = 1000. / Complex64::new(1., TAU * frequency * 1e-3);
            let right = 2000.;
            // +1 A from left to right produces -Zleft at left and +Zright at right.
            let transfer = sign * (left + right);
            complex_close(point.transfer, transfer);
            let output =
                ((4. * KB * T / 1000.).sqrt() * left.norm()).hypot((4. * KB * T * right).sqrt());
            close(point.output.total_noise, output);
            close(point.input_noise.unwrap(), output / transfer.norm());
        }
    }
}

#[test]
fn diode_input_shot_density_depends_on_dc_bias_and_ignores_ac_amplitude() {
    let circuit =
        parse_netlist("Ibias 0 out DC 1m AC 8 90\nD1 out 0 DM\n.MODEL DM D(IS=1e-14)\n").unwrap();
    let point = NoiseAnalysis::new(1., 1., 1)
        .run_with_input(&circuit, "Ibias")
        .unwrap()
        .remove(0);
    assert_eq!(point.input_kind, NoiseInputKind::Current);
    assert!(point.transfer.re > 0.);
    close(point.input_noise.unwrap(), (2. * Q * 1e-3).sqrt());
}

#[test]
fn feedback_transfer_matches_forward_ac_and_sweeps_use_interval_density() {
    let circuit = parse_netlist(
        "Vsig in 0 AC 1\nBamp out 0 V={2*V(in)+1k*I(Bamp)+4}\nR1 out 0 1k\nC1 out 0 1u\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for (mode, stop, count) in [
        (ACSweepMode::Decade, 950., 4),
        (ACSweepMode::Octave, 45., 5),
    ] {
        let results = NoiseAnalysis::new(10., stop, 2)
            .run_sweep_with_input(&circuit, "Vsig", mode)
            .unwrap();
        assert_eq!(results.len(), count);
        for point in results {
            let f = point.output.frequency;
            let forward = ACAnalysis::new(f, f, 1).run(&circuit).unwrap();
            complex_close(point.transfer, forward[0].voltages[out]);
            // Both paths share the closed-loop denominator. R1's equivalent
            // input voltage density is its open-circuit noise divided by 2.
            close(
                point.input_noise.unwrap(),
                (4. * KB * T * 1000.).sqrt() / 2.,
            );
        }
    }
}

#[test]
fn zero_transfer_is_distinct_from_zero_output_noise_and_tiny_gain() {
    let circuit = parse_netlist("Vin in 0 1\nR1 out 0 1k\n").unwrap();
    let analysis = NoiseAnalysis::new(10., 10., 1);
    let isolated = analysis.run_with_input(&circuit, "Vin").unwrap().remove(0);
    assert!(isolated.output.total_noise > 0.);
    assert_eq!(isolated.gain(), 0.);
    assert_eq!(isolated.input_noise, None);

    let noiseless = parse_netlist("Vin out 0 1\n").unwrap();
    let clamped = analysis
        .run_with_input(&noiseless, "Vin")
        .unwrap()
        .remove(0);
    assert_eq!(clamped.gain(), 1.);
    assert_eq!(clamped.input_noise, Some(0.));

    let tiny = parse_netlist("Vin in 0 1\nB1 x 0 V={1e-220*V(in)}\nR1 x out 1k\n").unwrap();
    let point = analysis.run_with_input(&tiny, "Vin").unwrap().remove(0);
    close(point.gain(), 1e-220);
    close(
        point.input_noise.unwrap(),
        (4. * KB * T * 1000.).sqrt() / 1e-220,
    );
}

#[test]
fn unrepresentable_input_density_does_not_break_output_only_analysis() {
    let circuit = parse_netlist(
        "Vin in 0 1\nB1 x 0 V={1e-157*V(in)}\nB2 y 0 V={1e-157*V(x)}\nR1 y out 1e11\n",
    )
    .unwrap();
    let analysis = NoiseAnalysis::new(10., 10., 1);
    assert!(analysis.run(&circuit).unwrap()[0].total_noise > 1e-5);
    let error = analysis.run_with_input(&circuit, "Vin").unwrap_err();
    assert!(
        matches!(&error, SpicError::Analysis(msg)
            if msg.contains("unrepresentable") && msg.contains("Vin") && msg.contains("10 Hz")),
        "{error}"
    );
}

#[test]
fn invalid_or_ambiguous_inputs_are_rejected_before_solving() {
    let analysis = NoiseAnalysis::new(1., 1., 1);
    for (extra, source, reason) in [
        ("", "Vabsent", "not found"),
        ("", "R1", "independent"),
        ("Vin x 0 1\nvin y 0 1", "Vin", "Ambiguous"),
        ("Bdc y 0 DC 3", "Bdc", "independent"),
        ("B1 y 0 V={V(out)}", "B1", "independent"),
        ("G1 y 0 out 0 2m", "G1", "independent"),
        ("Ibad out out 1", "Ibad", "terminals"),
    ] {
        let circuit = parse_netlist(&format!("R1 out 0 1k\n{extra}\n")).unwrap();
        for error in [
            analysis.run_with_input(&circuit, source).unwrap_err(),
            analysis
                .run_sweep_with_input(&circuit, source, ACSweepMode::Linear)
                .unwrap_err(),
        ] {
            assert!(
                matches!(&error, SpicError::Analysis(msg) if msg.contains(reason)),
                "{source}: {error}"
            );
        }
    }
    let mut malformed = parse_netlist("R1 out 0 1k\n").unwrap();
    malformed.add_element(Box::new(VoltageSource::dc("Vbad", 0, usize::MAX, 0.)));
    malformed.add_element(Box::new(CurrentSource::new("Ibad", usize::MAX, 0, 0.)));
    for source in ["Vbad", "Ibad"] {
        let error = analysis.run_with_input(&malformed, source).unwrap_err();
        assert!(error.to_string().contains("terminals"), "{error}");
    }
}
