use spice_core::{
    analysis::{PZResult, PoleZeroAnalysis},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
};

type Root = (f64, f64);

// Match whole complex roots once each. The solver may return either member
// of a conjugate pair first. Frequencies here are angular frequencies (rad/s).
fn assert_roots(real: &[f64], imag: &[f64], expected: &[Root], relative: f64) {
    assert_eq!(real.len(), imag.len());
    let mut actual: Vec<_> = real.iter().copied().zip(imag.iter().copied()).collect();
    assert_eq!(actual.len(), expected.len(), "{actual:?} vs {expected:?}");
    for &(re, im) in expected {
        let tolerance = 1e-6_f64.max(relative * re.hypot(im));
        let index = actual
            .iter()
            .position(|&(x, y)| (x - re).hypot(y - im) <= tolerance)
            .unwrap_or_else(|| panic!("missing ({re}, {im}) in {actual:?} within {tolerance}"));
        actual.swap_remove(index);
    }
}

fn check(result: &PZResult, poles: &[Root], zeros: &[Root]) {
    // Includes the small shift caused by the 1 pS node shunts.
    assert_roots(&result.pole_real, &result.pole_imag, poles, 1e-7);
    assert_roots(&result.zero_real, &result.zero_imag, zeros, 1e-7);
}

fn analyze(deck: &str) -> PZResult {
    let circuit = parse_netlist(deck).unwrap();
    PoleZeroAnalysis::new().run(&circuit).unwrap()
}

#[test]
fn rc_low_and_high_pass_share_the_pole_but_only_high_pass_has_a_dc_zero() {
    // H(s) is 1/(1+sRC) or sRC/(1+sRC), respectively.
    let low = analyze("V1 in 0 5\nR1 in out 2k\nC1 out 0 250n\n");
    let high = analyze("V1 in 0 5\nC1 in out 250n\nR1 out 0 2k\n");
    check(&low, &[(-2000.0, 0.0)], &[]);
    check(&high, &[(-2000.0, 0.0)], &[(0.0, 0.0)]);
}

#[test]
fn series_inductor_driving_a_resistor_has_pole_at_minus_r_over_l() {
    let result = analyze("V1 in 0 AC 1\nL1 in out 2m\nR1 out 0 50\n");
    check(&result, &[(-25_000.0, 0.0)], &[]);
}

#[test]
fn underdamped_series_rlc_has_a_conjugate_pair() {
    // Across the capacitor, H(s) = 1/(LC s² + RC s + 1).
    let result = analyze("V1 in 0 AC 1\nR1 in mid 100\nL1 mid out 10m\nC1 out 0 1u\n");
    let alpha = 100.0 / (2.0 * 10e-3);
    let omega = (1.0_f64 / (10e-3 * 1e-6) - alpha * alpha).sqrt();
    check(&result, &[(-alpha, omega), (-alpha, -omega)], &[]);
}

#[test]
fn rc_low_pass_with_a_series_rc_shunt_has_a_finite_zero() {
    // One plain and one resistively coupled shunt capacitor. KCL gives
    // H(s) = (1 + sτ) / (1 + 3sτ + (sτ)²), where τ = 1 ms.
    let result = analyze("V1 in 0 1\nR1 in out 1k\nC1 out 0 1u\nR2 out mid 1k\nC2 mid 0 1u\n");
    let poles = [
        (500.0 * (-3.0 + 5.0_f64.sqrt()), 0.0),
        (500.0 * (-3.0 - 5.0_f64.sqrt()), 0.0),
    ];
    check(&result, &poles, &[(-1000.0, 0.0)]);
}

#[test]
fn disconnected_storage_mode_cancels_from_the_observed_transfer() {
    // The unconnected branch has its own -250 rad/s mode. It contributes
    // the same factor to numerator and denominator of the requested ratio.
    let result = analyze("V1 in 0 1\nR1 in out 1k\nC1 out 0 1u\nR2 stray 0 4k\nC2 stray 0 1u\n");
    check(&result, &[(-1000.0, 0.0)], &[]);
}

#[test]
fn resistive_divider_has_no_finite_poles_or_zeros() {
    let result = analyze("V1 in 0 1\nR1 in out 1k\nR2 out 0 2k\n");
    check(&result, &[], &[]);
}

#[test]
fn selected_source_and_output_determine_the_transfer_even_with_multiple_ac_drives() {
    // At tap, (1/R + sC) Vtap = Vdrive/R + sC Vin. Only one
    // independent excitation belongs in the numerator of each transfer.
    let mut session = SimulationSession::from_netlist(
        "V1 in 0 AC 3\nVexc drive 0 AC 7\nR1 drive tap 1k\nC1 in tap 100n\nR2 in out 2k\nC2 out 0 1u\n",
    ).unwrap();
    for (input, source, zeros) in [("drive", "Vexc", &[][..]), ("in", "V1", &[(0.0, 0.0)][..])] {
        let RunOutput::PoleZero { result } = session
            .run(AnalysisRequest::PoleZero {
                input_node: Some(input.into()),
                output_node: Some("tap".into()),
                input_source: Some(source.into()),
            })
            .unwrap()
        else {
            panic!("expected pole-zero results")
        };
        check(&result, &[(-10_000.0, 0.0)], zeros);
    }
}

#[test]
fn diode_pole_uses_the_differential_conductance_at_the_dc_bias() {
    let result = analyze(
        "V1 in 0 DC 1\nR1 in out 1k\nD1 out 0 DM\nC1 out 0 1u\n.MODEL DM D(IS=1e-14 N=1)\n",
    );
    // Solve the scalar KCL independently of the kernel's operating-point
    // code and differentiate the Shockley equation at that voltage.
    let vt = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..60 {
        let v = (lo + hi) / 2.0;
        if 1e-14 * (v / vt).exp_m1() > (1.0 - v) / 1000.0 {
            hi = v;
        } else {
            lo = v;
        }
    }
    let gd = 1e-14 * (lo / vt).exp() / vt;
    let pole = -(1.0 / 1000.0 + gd) / 1e-6;
    // 1 µV operating-point tolerance corresponds to about 39 ppm in gd.
    assert_roots(&result.pole_real, &result.pole_imag, &[(pole, 0.0)], 1e-4);
    assert_roots(&result.zero_real, &result.zero_imag, &[], 1e-7);
}

#[test]
fn invalid_nodes_and_sources_are_rejected_instead_of_guessing_indices() {
    let circuit = parse_netlist("V1 in 0 1\nR1 in out 1k\nC1 out 0 1u\n").unwrap();
    for analysis in [
        PoleZeroAnalysis::new().input_node("absent"),
        PoleZeroAnalysis::new().output_node("absent"),
        PoleZeroAnalysis::new().input_source("missing"),
        PoleZeroAnalysis::new().input_source("R1"),
    ] {
        assert!(analysis.run(&circuit).is_err());
    }
    assert!(PoleZeroAnalysis::new().run(&Circuit::new("empty")).is_err());
}

#[test]
fn conflicting_ideal_voltage_constraints_return_an_error() {
    let circuit = parse_netlist("V1 in 0 1\nV2 in 0 2\nR1 in out 1k\nC1 out 0 1u\n").unwrap();
    assert!(PoleZeroAnalysis::new().run(&circuit).is_err());
}

#[test]
fn small_capacitances_survive_mixed_storage_scales() {
    // A capacitor shunting an ideal voltage source changes only source current.
    let result = analyze("V1 in 0 1\nR1 in out 1k\nC1 out 0 1f\nC2 in 0 1\n");
    check(&result, &[(-1.000000001e12, 0.)], &[]);

    // With G=1 pS at each node the resistance seen by the inductor
    // looking back toward the source is R' = R/(1+RG). The characteristic
    // polynomial is s² + (G/C + R'/L)s + (1+G R')/(LC).
    let result = analyze("V1 in 0 1\nR1 in mid 10\nL1 mid out 1\nC1 out 0 1f\n");
    let alpha: f64 = (10. / (1. + 1e-11) + 1e3) / 2.;
    let w = ((1. + 1e-11) / 1e-15 - alpha * alpha).sqrt();
    check(&result, &[(-alpha, w), (-alpha, -w)], &[]);
}

#[test]
fn a_floating_disconnected_branch_cannot_introduce_root_pairs() {
    let result = analyze("V1 in 0 1\nR1 in out 1k\nC1 out 0 1u\nR2 a b 1k\nC2 a 0 1f\nC3 b 0 1u\n");
    check(&result, &[(-1000., 0.)], &[]);
}

#[test]
fn current_excitation_and_unstable_poles_keep_their_signs() {
    // Positive feedback supplies 2 mS against a 1 mS load.
    let circuit =
        parse_netlist("I1 0 out 1m\nR1 out 0 1k\nG1 0 out out 0 2m\nC1 out 0 1u\n").unwrap();
    let result = PoleZeroAnalysis::new()
        .input_source("i1")
        .input_node("out")
        .run(&circuit)
        .unwrap();
    check(&result, &[(1000., 0.)], &[]);
}

#[test]
fn load_on_a_shared_ideal_supply_does_not_add_an_observable_mode() {
    let result = analyze(
        "V1 in 0 AC 1\nR1 in out 1k\nC1 out 0 1u\nR2 in mid 100k\nL1 mid stray 1m\nC2 stray 0 1u\n",
    );
    check(&result, &[(-1000., 0.)], &[]);
}

#[test]
fn typed_source_with_an_out_of_range_terminal_is_an_error() {
    use spice_core::circuit::elements::CurrentSource;
    let mut circuit = parse_netlist("R1 in out 1k\nC1 out 0 1u\n").unwrap();
    let input = circuit.get_node_index("in").unwrap();
    circuit.add_element(Box::new(CurrentSource::new("I1", input, 42, 1.0)));
    assert!(PoleZeroAnalysis::new()
        .input_source("I1")
        .run(&circuit)
        .is_err());
}

#[test]
fn near_coincident_frequencies_keep_distinct_damping_in_a_high_q_notch() {
    let result = analyze("V1 in 0 AC 1\nR1 in out 10n\nL1 out mid 1m\nC1 mid 0 1u\n");
    // The 1 pS shunt gives 1 µrad/s damping in the numerator. R/L
    // adds 10 µrad/s in the denominator despite the coincident frequency.
    assert_eq!(result.pole_real.len(), 2);
    assert_eq!(result.zero_real.len(), 2);
    for p in result.pole_real {
        assert!((p + 5.5e-6).abs() < 1e-8, "{p}");
    }
    for z in result.zero_real {
        assert!((z + 0.5e-6).abs() < 1e-8, "{z}");
    }
}

#[test]
fn very_different_real_time_constants_preserve_the_slow_mode() {
    // G=1 pS gives R' = R/(1+RG) = 5e11 ohm. The sum of the decay
    // rates is R'/L + G/C and their product is (1 + G R')/(LC).
    let result = analyze("V1 in 0 1\nR1 in mid 1T\nL1 mid out 1m\nC1 out 0 1p\n");
    check(&result, &[(-5e14, 0.), (-3., 0.)], &[]);
}

#[test]
fn monic_dc_magnitude_accounts_for_all_poles_and_zeros() {
    use num_complex::Complex64 as C;
    use spice_core::analysis::pz::dc_gain;
    let pole = C::new(-4., 0.);
    assert!((dc_gain(&[pole], &[]) - 0.25).abs() < 1e-14);
    assert_eq!(dc_gain(&[pole], &[C::ZERO]), 0.);
    assert_eq!(dc_gain(&[C::ZERO], &[]), f64::INFINITY);
    assert!((dc_gain(&[C::ZERO, pole], &[C::ZERO]) - 0.25).abs() < 1e-14);
    assert_eq!(dc_gain(&[C::from(1e200); 3], &[C::from(1e200); 3]), 1.);
}

#[test]
fn affine_feedback_moves_a_filter_pole_without_an_extra_source_mode() {
    // RC*dVout/dt + Vout = 2 Vin - Vout/2 + 0.125. The constant has
    // no effect on the transfer and feedback increases the decay by 50%.
    let result = analyze(
        "V1 in 0 1\nB1 drive 0 V={2*V(in)-0.5*V(out)+0.125}\nR1 drive out 1k\nC1 out 0 1u\n",
    );
    check(&result, &[(-1500., 0.)], &[]);
}
