use spice_core::{
    analysis::{DCAnalysis, DistortionAnalysis},
    parser::parse_netlist,
    SpicError,
};

const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const POLARITIES: [(&str, f64); 2] = [("NJF", 1.), ("PJF", -1.)];

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 2e-7 * expected.abs(),
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn clamped_gate_current_harmonics_keep_the_full_exponential_past_eighty_nvt() {
    let nvt = 1.25 * VT;
    let swing = 1e-3 / nvt;
    for (kind, sign) in POLARITIES {
        for (x, saturation) in [(80_f64, 1e-40), (85., 1e-40), (710., 1e-314)] {
            // Each junction sees the same fixed gate swing. The 1 kΩ
            // transresistance reads their sum without harmonic feedback.
            let circuit = parse_netlist(&format!(
                "Vg g 0 DC {} AC 1m 37\nJ1 0 g 0 jm\nHread out 0 Vg 1k\n\
                 .MODEL jm {kind}(IS={saturation:e} N=1.25)\n",
                sign * x * nvt
            ))
            .unwrap();
            // At x=710 exp(x) alone would overflow. Form IS*exp(x) by
            // applying the two half-exponents separately.
            let half = (x / 2.).exp();
            let forward = 2. * saturation * half * half;
            let point = &DistortionAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap()[0];
            close(
                point.second_harmonic_amplitude,
                1e3 * forward * swing.powi(2) / 4.,
            );
            close(
                point.third_harmonic_amplitude,
                1e3 * forward * swing.powi(3) / 24.,
            );
        }
    }
}

#[test]
fn current_driven_gate_harmonics_follow_the_inverse_junction_law() {
    // A 1 mA bias splits equally between the two junctions. Even after
    // scaling IS by AREA*M, the gate voltage exceeds 80 NVT.
    let nvt = 1.5 * VT;
    let x = (1e-3_f64 / (2. * 3. * 1e-40)).ln_1p();
    assert!(x > 80.);
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "Ig 0 out DC {} AC 5u\nJ1 0 out 0 jm AREA=1.5 M=2\n\
             .MODEL jm {kind}(IS=1e-40 N=1.5)\n",
            sign * 1e-3
        ))
        .unwrap();
        close(DCAnalysis::new().run(&circuit).unwrap()[0], sign * nvt * x);
        // Expand NVT*ln(1+r*cos(wt)). The harmonics of the squared
        // and cubed cosines give r²/4 and r³/12 in peak units. The 1 pS
        // numerical shunt diverts less than 4 pA from the 1 mA bias.
        let ratio = 5e-6_f64 / 1e-3;
        let point = &DistortionAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap()[0];
        close(point.second_harmonic_amplitude, nvt * ratio.powi(2) / 4.);
        close(point.third_harmonic_amplitude, nvt * ratio.powi(3) / 12.);
    }
}

#[test]
fn unrepresentable_third_gate_derivative_is_an_analysis_error() {
    // The DC current is zero and both conductance and curvature are
    // finite. Only the next derivative IS/VT³ exceeds the f64 range.
    let saturation = 1e304;
    assert!((saturation / VT.powi(2)).is_finite());
    assert!((saturation / VT.powi(3)).is_infinite());
    for (kind, _) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "Vg out 0 DC 0 AC 1m\nJhuge 0 out 0 jm\n.MODEL jm {kind}(IS={saturation:e})\n"
        ))
        .unwrap();
        assert_eq!(DCAnalysis::new().run(&circuit).unwrap()[0], 0.);
        let error = DistortionAnalysis::new(1e3, 1e3, 1)
            .run(&circuit)
            .unwrap_err();
        assert!(
            matches!(&error, SpicError::Analysis(message) if message.contains("Jhuge")),
            "{error}"
        );
    }
}
