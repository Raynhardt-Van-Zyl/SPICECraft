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
