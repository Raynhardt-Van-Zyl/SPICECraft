use num_complex::Complex64;
use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist, SpicError};
use std::f64::consts::TAU;

const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;

fn check(actual: f64, expected: f64) {
    let tolerance = 5e-7 * expected.abs() + 1e-20;
    assert!(
        (actual - expected).abs() <= tolerance,
        "got {actual:e}, expected {expected:e} ± {tolerance:e}"
    );
}

#[test]
fn linear_filters_and_ideal_voltage_clamps_have_zero_harmonic_voltage() {
    // Current harmonics from a diode across an ideal voltage source are
    // absorbed by the source. Neither node may report harmonic voltage.
    for shunt in ["", "D1 in 0 DM\n.MODEL DM D\n"] {
        let circuit = parse_netlist(&format!(
            "* Reference nodes\nV1 in 0 DC 0.5 AC 1m\n{shunt}R1 in out 1k\nC1 out 0 1u\n",
        ))
        .unwrap();
        for reference in ["out", "in"] {
            let results = DistortionAnalysis::new(10.0, 1000.0, 3)
                .reference_signal(reference)
                .run(&circuit)
                .unwrap();
            assert_eq!(results.len(), 3);
            for (sample, frequency) in results.iter().zip([10.0, 100.0, 1000.0]) {
                assert_eq!(sample.frequency, frequency);
                assert_eq!(sample.second_harmonic_amplitude, 0.0);
                assert_eq!(sample.third_harmonic_amplitude, 0.0);
                assert_eq!(sample.total_distortion_percent, 0.0);
                assert_eq!(sample.total_distortion_dB, f64::NEG_INFINITY);
            }
        }
    }
}

#[test]
fn shunt_diode_harmonics_match_an_explicit_internal_junction_and_rc_load() {
    const IS: f64 = 1e-14;
    const NVT: f64 = 1.15 * VT;
    let load = 1e-3 + 1e-12; // 1 kΩ driver and the node shunt
    for rs in [0.0, 47.0, 470.0] {
        // Independent reference retaining the junction voltage as a separate
        // unknown. Find its bias by bracketing the scalar KCL root.
        let (mut lo, mut hi) = (0.0_f64, 0.9_f64);
        for _ in 0..80 {
            let v = lo.midpoint(hi);
            let current = IS * (v / NVT).exp_m1();
            if (v + rs * current) * load + current > 0.9e-3 {
                hi = v;
            } else {
                lo = v;
            }
        }
        let g = IS * (lo / NVT).exp() / NVT;
        for amplitude in [0.001, 0.002] {
            let circuit = parse_netlist(&format!(
                "* Loaded junction\nV1 in 0 DC 0.9 AC {amplitude} 37\nR1 in out 1k\n\
                 C1 out 0 10n\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1.15 RS={rs}\n"
            ))
            .unwrap();
            let results = DistortionAnalysis::new(100., 1e4, 3).run(&circuit).unwrap();
            for (result, frequency) in results.iter().zip([100., 1e3, 1e4]) {
                assert_eq!(result.frequency, frequency);
                // Y Vout + I = Idrive, Vout = Vj + Rs I, I = g Vj + Inonlinear.
                let y = |k: f64| Complex64::new(load, TAU * k * frequency * 1e-8);
                let denominator = |k| y(k) * (1.0 + rs * g) + g;
                let junction1 =
                    Complex64::from_polar(amplitude * 1e-3, 37_f64.to_radians()) / denominator(1.0);
                let terminal1 = junction1 * (1.0 + rs * g);
                let forcing2 = (g / (4.0 * NVT)) * junction1 * junction1;
                let terminal2 = -forcing2 / denominator(2.0);
                let junction2 = terminal2 * (1.0 + rs * y(2.0));
                let forcing3 = (g / (2.0 * NVT)) * junction1 * junction2
                    + (g / (24.0 * NVT * NVT)) * junction1.powu(3);
                let terminal3 = -forcing3 / denominator(3.0);
                let ratio2 = (terminal2 / terminal1).norm();
                let ratio3 = (terminal3 / terminal1).norm();
                check(result.second_harmonic_amplitude, terminal2.norm());
                check(result.third_harmonic_amplitude, terminal3.norm());
                check(result.second_harmonic_dB, 20.0 * ratio2.log10());
                check(result.third_harmonic_dB, 20.0 * ratio3.log10());
                check(
                    result.total_distortion_percent,
                    100.0 * ratio2.hypot(ratio3),
                );
            }
        }
    }
}

#[test]
fn antiparallel_diodes_cancel_even_order_and_add_odd_order() {
    let circuit = parse_netlist(
        "V1 in 0 DC 0 AC 1m\nR1 in out 1k\nD1 out 0 DM\nD2 0 out DM\n.MODEL DM D IS=1e-5\n",
    )
    .unwrap();
    let result = &DistortionAnalysis::new(100., 100., 1)
        .run(&circuit)
        .unwrap()[0];
    let g = 1e-5 / VT;
    let load = 1e-3 + 1e-12 + 2.0 * g;
    let first = 1e-6 / load;
    assert!(result.second_harmonic_amplitude < 1e-16);
    check(
        result.third_harmonic_amplitude,
        2.0 * g * first.powi(3) / (24.0 * VT * VT * load),
    );
}

#[test]
fn saturated_mosfet_generates_the_square_law_second_harmonic() {
    for (model, polarity) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        let circuit = parse_netlist(&format!(
            "VDD rail 0 {}\nVG gate 0 DC {} AC 10m 60\nR1 rail out 1k\n\
             M1 out gate 0 0 MTEST W=10u L=1u\n.MODEL MTEST {model} VTO=0.7 KP=20u LAMBDA=0\n",
            polarity * 5.0,
            polarity * 1.2
        ))
        .unwrap();
        let result = &DistortionAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap()[0];
        // Id = beta/2 (Vgs-Vt)^2, one half of the squared cosine is at 2ω.
        let beta = 20e-6 * 10.0;
        let conductance = 1e-3 + 2e-12; // gmin and the MOS gds floor
        check(
            result.second_harmonic_amplitude,
            beta * 0.01_f64.powi(2) / (4.0 * conductance),
        );
        assert_eq!(result.third_harmonic_amplitude, 0.0);
    }
}

#[test]
fn forward_active_transistor_matches_exponential_collector_current() {
    for (model, polarity) in [("NPN", 1.0), ("PNP", -1.0)] {
        let circuit = parse_netlist(&format!(
            "VDD rail 0 {}\nVB base 0 DC {} AC 1m\nR1 rail out 1k\n\
             Q1 out base 0 QTEST\n.MODEL QTEST {model} IS=1e-15 BF=100 CJE=0 CJC=0\n",
            5.0 * polarity,
            0.65 * polarity
        ))
        .unwrap();
        let result = &DistortionAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap()[0];
        // The reverse-biased BC exponential is negligible.
        let scale = 1e-15 * (0.65 / VT).exp() / (1e-3 + 1e-12);
        let x = 1e-3 / VT;
        check(result.second_harmonic_amplitude, scale * x.powi(2) / 4.0);
        check(result.third_harmonic_amplitude, scale * x.powi(3) / 24.0);
    }
}

#[test]
fn unsupported_devices_bias_boundaries_and_temperature_overrides_are_explicit() {
    for (device, name) in [
        (
            "S1 out 0 out 0 SM\n.MODEL SM SW RON=10 ROFF=1Meg VT=1",
            "S1",
        ),
        ("M1 out out 0 0 NM\n.MODEL NM NMOS VTO=0.7", "M1"),
    ] {
        let circuit = parse_netlist(&format!("V1 out 0 DC 0.7 AC 1m\n{device}\n")).unwrap();
        let error = DistortionAnalysis::new(100., 100., 1)
            .run(&circuit)
            .unwrap_err();
        assert!(
            matches!(error, SpicError::Analysis(ref s) if s.contains(name)),
            "{error}"
        );
    }
    let mut analysis = DistortionAnalysis::new(100., 100., 1);
    analysis.temperature = 350.;
    let circuit = parse_netlist("V1 out 0 DC 0 AC 1\n").unwrap();
    assert!(analysis
        .run(&circuit)
        .unwrap_err()
        .to_string()
        .contains("temperature"));
}

#[test]
fn distortion_refuses_missing_or_undriven_references() {
    let circuit = parse_netlist("* No AC drive\nV1 out 0 DC 5\n").unwrap();
    let analysis = DistortionAnalysis::new(10.0, 10.0, 1);
    let error = analysis.run(&circuit).unwrap_err().to_string();
    assert!(error.contains("out") && error.contains("10 Hz"), "{error}");
    assert!(matches!(
        analysis.reference_signal("absent").run(&circuit),
        Err(SpicError::NodeNotFound(name)) if name == "absent"
    ));
}

#[test]
fn phased_gate_and_drain_drive_match_the_exact_cubic_mos_current() {
    // Ideal controls pin both transistor voltages at every harmonic. The
    // controlled source lets a 1 kΩ load observe the current harmonics.
    // Fourier-project the instantaneous polynomial in each bias region as
    // an independent check of the mixed terms, including channel modulation.
    for bias in [0.2, 2.0] {
        let circuit = parse_netlist(&format!(
            "VD drain 0 DC {bias} AC 10m\nVG gate 0 DC 1.2 AC 20m 90\n\
             M1 drain gate 0 0 NM W=10u L=1u\n.MODEL NM NMOS VTO=0.7 KP=20u LAMBDA=0.1\n\
             F1 out 0 VD 1\nR1 out 0 1k\n"
        ))
        .unwrap();
        let result = &DistortionAnalysis::new(100., 100., 1)
            .run(&circuit)
            .unwrap()[0];
        let voltage = |k: f64| {
            let mut projection = Complex64::ZERO;
            for i in 0..64 {
                let t = TAU * i as f64 / 64.0;
                let overdrive = 0.5 - 0.020 * t.sin();
                let drain = bias + 0.010 * t.cos();
                let channel = if drain < overdrive {
                    drain * (overdrive - drain / 2.0)
                } else {
                    overdrive * overdrive / 2.0
                };
                let current = 20e-6 * 10.0 * channel * (1.0 + 0.1 * drain);
                projection += Complex64::from_polar(current, -k * t);
            }
            2.0 * projection.norm() / 64.0 / (1e-3 + 1e-12)
        };
        check(result.second_harmonic_amplitude, voltage(2.0));
        check(result.third_harmonic_amplitude, voltage(3.0));
    }
}
