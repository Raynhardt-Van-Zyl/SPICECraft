use spice_core::circuit::elements::SourceWaveform;

fn pulse(delay: f64, rise: f64, width: f64, fall: f64, period: f64) -> SourceWaveform {
    SourceWaveform::Pulse {
        initial: -1.0,
        pulsed: 3.0,
        delay,
        rise,
        width,
        fall,
        period,
    }
}

#[test]
fn zero_length_transitions_switch_at_the_indexed_edge_and_no_earlier() {
    for (delay, period) in [(0.0, 0.1), (0.3, 0.1), (1e-6, 1e-6), (7e-16, 1e-12)] {
        let width = period * 0.25;
        let wave = pulse(delay, 0.0, width, 0.0, period);
        for cycle in 1..=64 {
            let offset = f64::from(cycle) * period;
            let start = delay + offset;
            let end = delay + width + offset;
            // e.g. (0.7 - 0.3) / 0.1 rounds below 4, even though cycle 4
            // starts at exactly the same representable time as the stop.
            assert_eq!(wave.breakpoints_until(start).last(), Some(&start));
            assert_eq!(wave.value_at(start.next_down()), -1.0);
            assert_eq!(wave.value_at(start), 3.0);
            assert_eq!(wave.value_at(end.next_down()), 3.0);
            assert_eq!(wave.value_at(end), -1.0);
        }
    }
}

#[test]
fn single_pulse_preserves_adjacent_times_and_interpolates_short_ramps() {
    let one_ulp = 1.0_f64.next_up() - 1.0;
    let narrow = pulse(1.0, 0.0, one_ulp, 0.0, f64::INFINITY);
    assert_eq!(narrow.value_at(1.0), 3.0);
    assert_eq!(narrow.value_at(1.0_f64.next_up()), -1.0);

    let unit = 2.0_f64.powi(-60);
    let ramp = pulse(unit, 2.0 * unit, unit, 2.0 * unit, f64::INFINITY);
    for (index, expected) in [-1., -1., 1., 3., 3., 1., -1.].into_iter().enumerate() {
        assert_eq!(ramp.value_at(index as f64 * unit), expected);
    }
}

#[test]
fn negative_delay_keeps_the_cycle_already_in_progress_at_zero() {
    let wave = pulse(-2.25, 0.125, 0.5, 0.125, 1.0);
    assert_eq!(wave.value_at(-2.125), 3.0);
    assert_eq!(wave.value_at(0.0), 3.0);
    assert_eq!(wave.breakpoints_until(0.875), [0.375, 0.5, 0.75, 0.875]);

    // The pre-zero delay is too large to add a pulse width to it directly.
    let old = pulse(-1e20, 0.125, 0.5, 0.125, 1.0);
    assert_eq!(old.value_at(0.25), 3.0);
    assert_eq!(old.breakpoints_until(0.75), [0.125, 0.625, 0.75]);
}

#[test]
fn pwl_preserves_sub_femtosecond_slopes_and_duplicate_time_sidedness() {
    let unit = 2.0_f64.powi(-60);
    let wave = SourceWaveform::Pwl {
        points: vec![(0., 0.), (2. * unit, 2.), (2. * unit, 4.), (4. * unit, 8.)],
    };
    assert_eq!(wave.value_at(unit), 1.0);
    assert_eq!(wave.value_at(2.0 * unit), 2.0);
    assert_eq!(wave.value_at(3.0 * unit), 6.0);
    assert_eq!(wave.value_at(4.0 * unit), 8.0);
}

#[test]
fn finite_ramps_do_not_overflow_in_intermediate_differences() {
    let pwl = SourceWaveform::Pwl {
        points: vec![(-f64::MAX, -f64::MAX), (f64::MAX, f64::MAX)],
    };
    assert_eq!(pwl.value_at(0.0), 0.0);
    assert_eq!(pwl.value_at(f64::MAX), f64::MAX);
    let pulse = pulse(0.0, f64::MAX, 0.0, 0.0, f64::INFINITY);
    assert_eq!(pulse.value_at(f64::MAX * 0.5), 1.0);
}

#[test]
fn sine_keeps_delayed_phase_after_many_cycles_and_at_high_frequency() {
    let sine = |frequency, delay| SourceWaveform::Sin {
        offset: 2.0,
        amplitude: 3.0,
        frequency,
        delay,
        damping: 0.0,
        phase_deg: 90.0,
    };
    let wave = sine(2.0_f64.powi(52) + 1.0, 1.0);
    assert_eq!(wave.value_at(0.5), 5.0);
    assert_eq!(wave.value_at(1.0), 5.0);
    // 1.5 times an odd integer is a whole number of turns plus a half.
    assert_eq!(wave.value_at(2.5), -1.0);
    let fast = sine(2.0_f64.powi(1023), 0.0);
    assert_eq!(fast.value_at(0.0), 5.0);
    assert_eq!(fast.value_at(f64::MIN_POSITIVE), 5.0);
    assert_eq!(fast.value_at(2.0), 5.0);
}

#[test]
fn delayed_damped_sine_is_continuous_and_damping_starts_at_the_delay() {
    let delay = 100e-6_f64;
    let wave = SourceWaveform::Sin {
        offset: 2.,
        amplitude: 3.,
        frequency: 1e3,
        delay,
        damping: 1e3,
        phase_deg: -30.,
    };
    for t in [0., delay * 0.5, delay.next_down(), delay, delay.next_up()] {
        assert!((wave.value_at(t) - 0.5).abs() < 1e-14, "{t}");
    }
    let expected = 2. + 3. * (-0.25_f64).exp() * 60_f64.to_radians().sin();
    assert!((wave.value_at(delay + 250e-6) - expected).abs() < 1e-14);
}
