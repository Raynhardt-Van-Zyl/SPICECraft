use nalgebra::DVector;
use spice_core::{
    analysis::{compute_thd, FourierAnalysis, TransientResult, WindowType},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
};
use std::f64::consts::{SQRT_2, TAU};

const WINDOWS: [WindowType; 4] = [
    WindowType::None,
    WindowType::Hanning,
    WindowType::Hamming,
    WindowType::Blackman,
];

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "got {actual}, expected {expected} ± {tolerance}"
    );
}

#[test]
fn pure_sine_has_zero_distortion_for_power_of_two_and_prime_length_records() {
    for n in [127, 256, 1000] {
        for cycles in [1.0, 4.0] {
            let times: Vec<_> = (0..n).map(|i| i as f64 * cycles / n as f64).collect();
            let values: Vec<_> = times.iter().map(|&t| 3.0 * (TAU * t).sin()).collect();
            for window in WINDOWS {
                let result = FourierAnalysis::new(1.0)
                    .window_type(window)
                    .run_with_signal(&times, &values);
                near(result.harmonics[0].amplitude, 3.0, 1e-12);
                near(result.harmonics[0].phase_degrees, -90.0, 1e-10);
                near(result.total_rms, 3.0 / SQRT_2, 1e-12);
                near(result.signal_rms, result.total_rms, 1e-12);
                near(result.thd_percent, 0.0, 1e-10);
            }
        }
    }
}

#[test]
fn known_harmonics_dc_rms_and_thd_include_the_endpoint_only_once() {
    // Four complete cycles, plus the repeated endpoint. Distortion is
    // sqrt(0.6² + 0.8²)/2 = 50%, independent of DC and harmonic phases.
    let times: Vec<_> = (0..=600).map(|i| i as f64 / 150.0).collect();
    let values: Vec<_> = times
        .iter()
        .map(|&t| {
            let x = TAU * t;
            -3.0 + 2.0 * x.cos() + 0.6 * (2.0 * x).sin() + 0.8 * (3.0 * x).cos()
        })
        .collect();
    for window in WINDOWS {
        let result = FourierAnalysis::new(1.0)
            .window_type(window)
            .num_harmonics(3)
            .try_run_with_signal(&times, &values)
            .unwrap();
        near(result.dc_component, -3.0, 1e-12);
        near(result.harmonics[0].amplitude, 2.0, 1e-12);
        near(result.harmonics[1].amplitude, 0.6, 1e-12);
        near(result.harmonics[2].amplitude, 0.8, 1e-12);
        near(result.total_rms, 2.5_f64.sqrt(), 1e-12);
        near(result.signal_rms, 11.5_f64.sqrt(), 1e-12);
        near(result.thd, 0.5, 1e-12);
        near(result.thd_percent, 50.0, 1e-10);
        near(compute_thd(&result.harmonics, 2.0), 50.0, 1e-10);
    }
}

#[test]
fn adaptive_samples_are_interpolated_across_the_last_whole_cycles() {
    let times: Vec<_> = (0..=4000)
        .map(|i| 4.25 * (i as f64 / 4000.0).powi(2))
        .collect();
    let values = times
        .iter()
        .map(|&t| DVector::from_vec(vec![0.0, (TAU * t).sin()]))
        .collect();
    let trace = TransientResult {
        time_points: times,
        voltages: values,
    };
    let result = FourierAnalysis::new(1.0).try_run(&trace, 1).unwrap();
    near(result.harmonics[0].amplitude, 1.0, 2e-5);
    // Cropping the first quarter-cycle leaves a cosine.
    near(result.harmonics[0].phase_degrees, 0.0, 1e-4);
    near(result.thd, 0.0, 1e-5);
}

#[test]
fn fourier_session_uses_the_complete_adaptive_transient() {
    let mut session = SimulationSession::from_netlist("V1 in 0 SIN(0 2 1k)\nR1 in 0 1k\n").unwrap();
    let time_step = 1e-6;
    let stop_time = 2e-3;
    let RunOutput::Transient {
        result: transient, ..
    } = session
        .run(AnalysisRequest::Transient {
            time_step,
            stop_time,
        })
        .unwrap()
    else {
        panic!("expected transient")
    };
    let RunOutput::Fourier {
        sample_count,
        result,
        ..
    } = session
        .run(AnalysisRequest::Fourier {
            node: "in".into(),
            time_step,
            stop_time,
            fundamental_frequency: 1e3,
            num_harmonics: 3,
            window_type: WindowType::Hanning,
        })
        .unwrap()
    else {
        panic!("expected Fourier")
    };
    assert_eq!(sample_count, transient.time_points.len());
    near(result.harmonics[0].amplitude, 2.0, 1e-4);
    near(result.thd, 0.0, 1e-4);
}

#[test]
fn invalid_samples_and_undersampling_are_diagnosed_without_panicking() {
    let analysis = FourierAnalysis::new(1.0);
    for times in [
        [0., 0.5, 0.5],
        [0., 1., 0.5],
        [0., f64::INFINITY, 2.],
        [0., 0.1, 0.2],
        [0., 0.5, 1.],
    ] {
        assert!(analysis.try_run_with_signal(&times, &[0.; 3]).is_err());
    }
    let times = [0., 0.25, 0.5, 0.75];
    assert!(analysis.try_run_with_signal(&times, &[0.; 3]).is_err());
    assert!(analysis
        .try_run_with_signal(&times, &[f64::NAN; 4])
        .is_err());
    assert!(FourierAnalysis::new(0.0)
        .try_run_with_signal(&times, &[0.; 4])
        .is_err());
    let transient = TransientResult {
        time_points: times.to_vec(),
        voltages: vec![DVector::zeros(1); 4],
    };
    assert!(analysis.try_run(&transient, 1).is_err());
    assert!(analysis.run(&transient, 1).harmonics.is_empty());
}

/// Harmonic `k` of a unit pulse with equal edges. All times are fractions of
/// the period. `width` is the duration at the top.
fn trapezoid(k: f64, edge: f64, width: f64) -> f64 {
    let x = std::f64::consts::PI * k;
    2.0 / x * (x * (width + edge)).sin().abs() * ((x * edge).sin() / (x * edge)).abs()
}

fn report(deck: &str) -> spice_core::analysis::FourierResult {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    match session.run(AnalysisRequest::Infer).unwrap() {
        RunOutput::Fourier { result, .. } => result,
        _ => panic!("expected Fourier"),
    }
}

#[test]
fn short_pulses_have_the_harmonics_of_their_formula() {
    for (width, duty) in [("10u", 0.01), ("50u", 0.05), ("250u", 0.25)] {
        for stop in ["5m", "5.3m", "1m"] {
            let result = report(&format!(
                "V1 a 0 PULSE(0 1 0 1n 1n {width} 1m)\nR1 a 0 1\n.tran 1u {stop}\n.four 1k V(a)\n"
            ));
            assert_eq!(result.harmonics.len(), 10);
            near(result.dc_component, duty + 1e-6, 1e-9);
            near(result.signal_rms, (duty + 1e-6 * 2. / 3.).sqrt(), 1e-9);
            for line in &result.harmonics {
                let k = line.harmonic as f64;
                near(line.amplitude, trapezoid(k, 1e-6, duty), 1e-9);
                // The edges move the ideal pulse by at most 2 * edge / period.
                let x = std::f64::consts::PI * k;
                let ideal = 2. / x * (x * duty).sin().abs();
                near(line.amplitude, ideal, 3e-6);
            }
            if stop == "5m" && duty < 0.1 {
                // The middle of the pulse sets the phase.
                let expected = -360. * (duty / 2. + 1e-6);
                near(result.harmonics[0].phase_degrees, expected, 1e-6);
            }
        }
    }
}

#[test]
fn dc_component_is_the_measured_average_of_the_same_cycles() {
    // The output still rises, so both ends of the record differ.
    let deck = "V1 in 0 PULSE(0 5 10u 1u 1u 200u 1m)\nR1 in out 1k\nC1 out 0 2u\n.tran 5u 3.4m\n";
    let result = report(&format!("{deck}.four 1k V(out)\n"));
    let mut session = SimulationSession::from_netlist(&format!(
        "{deck}.meas tran mean AVG V(out) FROM=0.4m TO=3.4m\n"
    ))
    .unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected measurements");
    };
    assert!(results[0].value > 0.1);
    near(result.dc_component, results[0].value, 1e-9);

    // The same holds for evenly spaced samples.
    let times: Vec<_> = (0..=100).map(|i| f64::from(i) / 50.).collect();
    let result = FourierAnalysis::new(1.)
        .try_run_with_signal(&times, &times)
        .unwrap();
    near(result.dc_component, 1., 1e-12);
}

#[test]
fn windows_keep_the_lines_of_uneven_samples() {
    // A triangle wave whose corners are samples, with uneven points between.
    let mut times = vec![0.];
    for i in 0..16 {
        times.extend([0.03, 0.11, 0.25].map(|part| f64::from(i) * 0.25 + part));
    }
    let values: Vec<_> = times
        .iter()
        .map(|t| 3. + 1e3 * (1. - 4. * (t.fract() - 0.5).abs()))
        .collect();
    for window in WINDOWS {
        let result = FourierAnalysis::new(1.)
            .window_type(window)
            .num_harmonics(5)
            .try_run_with_signal(&times, &values)
            .unwrap();
        near(result.dc_component, 3., 1e-10);
        near(result.signal_rms, (9_f64 + 1e6 / 3.).sqrt(), 1e-9);
        for line in &result.harmonics {
            let k = line.harmonic as f64;
            let expected = (k % 2.) * 8e3 / (std::f64::consts::PI * k).powi(2);
            near(line.amplitude, expected, 1e-9);
        }
    }
}

#[test]
fn windows_weigh_tones_between_the_harmonics() {
    // Over four cycles a tone at 1.25 or 1.5 lies one or two lines beside the
    // fundamental. The taper alone decides how much of it is counted.
    let even: Vec<_> = (0..=4000).map(|i| f64::from(i) / 1000.).collect();
    let uneven: Vec<_> = even.iter().map(|t| t + 0.1 * t * (4. - t)).collect();
    for (window, near_part, far_part) in [
        (WindowType::None, 0., 0.),
        (WindowType::Hanning, 0.5, 0.),
        (WindowType::Hamming, 0.23 / 0.54, 0.),
        (WindowType::Blackman, 0.25 / 0.42, 0.04 / 0.42),
    ] {
        for (times, limit) in [(&even, 1e-10), (&uneven, 2e-5)] {
            for (tone, part) in [(1.25, near_part), (1.5, far_part)] {
                let values: Vec<_> = times.iter().map(|t| (TAU * tone * t).cos()).collect();
                let result = FourierAnalysis::new(1.)
                    .window_type(window)
                    .try_run_with_signal(times, &values)
                    .unwrap();
                near(result.harmonics[0].amplitude, part, limit);
            }
        }
    }
}

#[test]
fn windows_are_left_out_where_they_would_mix_harmonics() {
    // Two cycles put the second harmonic two lines beside the fundamental, and
    // nine samples put it one line beside its own image.
    for (samples, amplitudes) in [(200, [0., 1.]), (9, [0., 1.])] {
        let times: Vec<_> = (0..samples)
            .map(|i| 2. * f64::from(i) / f64::from(samples))
            .collect();
        let values: Vec<_> = times.iter().map(|t| (2. * TAU * t).cos()).collect();
        for window in WINDOWS {
            let result = FourierAnalysis::new(1.)
                .window_type(window)
                .try_run_with_signal(&times, &values)
                .unwrap();
            for (line, expected) in result.harmonics.iter().zip(amplitudes) {
                near(line.amplitude, expected, 1e-12);
            }
        }
    }
}

/// A slow drift puts a line at every bin of the record, so each window weighs
/// the lines on both sides of a harmonic with their signs.
#[test]
fn windows_weigh_a_drift_on_uneven_samples() {
    for (intervals, count) in [(41, 5), (40, 4)] {
        let mut times: Vec<_> = (0..=intervals)
            .map(|i| 4. * f64::from(i) / f64::from(intervals))
            .collect();
        times[1] *= 1.01;
        for (window, [c0, c1, c2]) in [
            (WindowType::None, [1., 0., 0.]),
            (WindowType::Hanning, [0.5, 0.25, 0.]),
            (WindowType::Hamming, [0.54, 0.23, 0.]),
            (WindowType::Blackman, [0.42, 0.25, 0.04]),
        ] {
            let result = FourierAnalysis::new(1.)
                .window_type(window)
                .try_run_with_signal(&times, &times)
                .unwrap();
            // Each harmonic needs more than two intervals.
            assert_eq!(result.harmonics.len(), count);
            for line in &result.harmonics {
                // The integral of 4*x*exp(-j*2*pi*m*x) over 0..1 is 2j/(pi*m).
                let m = 4. * line.harmonic as f64;
                let sum = c0 / m - c1 * (1. / (m - 1.) + 1. / (m + 1.))
                    + c2 * (1. / (m - 2.) + 1. / (m + 2.));
                let expected = 4. / std::f64::consts::PI * sum / c0;
                near(line.amplitude, expected.abs(), 1e-12);
                near(line.phase_degrees, 90. * expected.signum(), 1e-6);
            }
        }
    }
}
