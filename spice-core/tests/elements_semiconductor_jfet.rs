use spice_core::circuit::elements::JFET;

#[test]
fn jfet_ids_pinches_off_below_vto() {
    let jfet = JFET::new("J1", 1, 2, 0);

    let (off_ids, off_gm, _) = jfet.ids(-3.0, 5.0);
    let (on_ids, on_gm, on_gds) = jfet.ids(0.0, 1.0);

    assert_eq!(off_ids, 0.0);
    assert_eq!(off_gm, 0.0);
    assert!(on_ids > 0.0);
    assert!(on_gm > 0.0);
    assert!(on_gds >= 0.0);
}

#[test]
fn channel_current_and_slope_are_continuous_at_pinch_off() {
    let j = JFET::new("J1", 1, 2, 0);
    for (vg, vd, id, gm, gds) in [
        (0., 1., 300e-6, 200e-6, 200e-6),
        (0., 2., 400e-6, 400e-6, 0.),
        (0., 3., 400e-6, 400e-6, 0.),
        (-2.5, -1., -25e-6, -100e-6, 100e-6),
        (-2.5, 1., 0., 0., 0.),
    ] {
        let (i, transconductance, drain_conductance) = j.ids(vg, vd);
        assert!((i - id).abs() < 1e-18);
        assert!((transconductance - gm).abs() < 1e-18);
        assert!((drain_conductance - gds).abs() < 1e-18);
    }
    let boundary = j.ids(0., 2.);
    for x in [2.0_f64.next_down(), 2.0_f64.next_up()] {
        let (id, gm, gds) = j.ids(0., x);
        assert!((id - boundary.0).abs() < 1e-18);
        assert!((gm - boundary.1).abs() < 1e-18);
        assert!((gds - boundary.2).abs() < 1e-18);
    }
}

#[test]
fn mirrored_and_reversed_devices_have_the_correct_terminal_derivatives() {
    use spice_core::circuit::elements::JFETPolarity;
    let mut j = JFET::new("J1", 1, 2, 3);
    j.model.lambda = 0.03;
    let h = 1e-6;
    for polarity in [JFETPolarity::NChannel, JFETPolarity::PChannel] {
        j.model.polarity = polarity;
        for gate in [-3.5, -1.25, 0.0, 0.4] {
            for drain in [-4.0, -0.125, 0., 0.125, 4.0] {
                let (id, gm, gds) = j.ids(gate, drain);
                let gm_fd = (j.ids(gate + h, drain).0 - j.ids(gate - h, drain).0) / (2. * h);
                let derivative = |step| {
                    (j.ids(gate, drain + step).0 - j.ids(gate, drain - step).0) / (2. * step)
                };
                // At Vds = 0 the second derivative of the modulation term
                // jumps. Extrapolate to cancel the leading O(h) error.
                let gds_fd = if drain == 0.0 {
                    2.0 * derivative(h / 2.0) - derivative(h)
                } else {
                    derivative(h)
                };
                assert!((id + j.ids(gate - drain, -drain).0).abs() < 1e-16);
                assert!((gm - gm_fd).abs() < 1e-11);
                assert!(
                    (gds - gds_fd).abs() < 1e-11,
                    "{gate} {drain}: {gds} {gds_fd}"
                );
            }
        }
    }
}
