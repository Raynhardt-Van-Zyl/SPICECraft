use spice_core::circuit::elements::SourceWaveform;

#[test]
fn pulse_waveform_handles_delay_width_and_period() {
    let waveform = SourceWaveform::Pulse {
        initial: 0.0,
        pulsed: 5.0,
        delay: 1e-6,
        rise: 1e-6,
        fall: 1e-6,
        width: 2e-6,
        period: 6e-6,
    };

    assert_eq!(waveform.value_at(0.5e-6), 0.0);
    assert!((waveform.value_at(1.5e-6) - 2.5).abs() < 1e-12);
    assert_eq!(waveform.value_at(3.0e-6), 5.0);
    let breakpoints = waveform.breakpoints_until(7e-6);
    assert_eq!(breakpoints.len(), 5);
    for (actual, expected) in breakpoints.iter().zip([1e-6, 2e-6, 4e-6, 5e-6, 7e-6]) {
        assert!((*actual - expected).abs() < 1e-18);
    }
}

#[test]
fn pwl_waveform_interpolates_between_points() {
    let waveform = SourceWaveform::Pwl {
        points: vec![(0.0, 0.0), (1.0, 10.0), (2.0, 5.0)],
    };

    assert_eq!(waveform.value_at(-1.0), 0.0);
    assert_eq!(waveform.value_at(0.5), 5.0);
    assert_eq!(waveform.value_at(1.5), 7.5);
    assert_eq!(waveform.value_at(3.0), 5.0);
}
