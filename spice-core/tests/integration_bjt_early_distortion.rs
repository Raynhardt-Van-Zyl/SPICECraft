use num_complex::Complex64;
use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist, SpicError};
use std::f64::consts::TAU;

const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const LOAD: f64 = 1e-3 + 1e-12; // 1 kΩ and the node shunt.

// Project the physical current or charge onto the requested harmonic.
// The peak phasor at half drive, scaled back by 2^n, has one quarter
// of the leading (order n + 2) correction. Eliminate that correction.
fn leading_harmonic(order: i32, signal: impl Fn(f64, f64) -> Complex64) -> Complex64 {
    let project = |scale: f64| {
        let mut sum = Complex64::ZERO;
        for i in 0..128 {
            let angle = TAU * f64::from(i) / 128.;
            let drive =
                |mv: f64, phase: f64| scale * mv * 1e-3 * (angle + phase.to_radians()).cos();
            let base = drive(0.9, 18.);
            let be = base - drive(0.55, -44.);
            let bc = base - drive(0.7, 103.);
            sum += signal(be, bc) * Complex64::from_polar(1., -f64::from(order) * angle);
        }
        sum * (2. / 128.)
    };
    (4. * 2_f64.powi(order) * project(0.5) - project(1.)) / 3.
}

#[test]
fn mixed_transport_and_forward_charge_match_independent_terminal_projections() {
    // Prescribed voltages remove harmonic feedback. The three different
    // phases make BE²·BC and BE·BC² distinguishable at the collector.
    for (model, sign) in [("NPN", 1.), ("PNP", -1.)] {
        for (early, inv_af, inv_ar) in [
            ("VAF=1.5", 1. / 1.5, 0.),
            ("VAR=0.95", 0., 1. / 0.95),
            ("VAF=1.5 VAR=0.95", 1. / 1.5, 1. / 0.95),
            ("VAF=-1.5 VAR=0.95", -1. / 1.5, 1. / 0.95),
            // The modulation factor vanishes at VBC = 60 mV. Its
            // derivatives still contribute to both harmonics.
            ("VAF=0.06", 1. / 0.06, 0.),
        ] {
            // Stay on one side of VBE=0 over each entire cycle.
            for (x, y) in [(0.08, 0.06), (-0.04, -0.015)] {
                let circuit = parse_netlist(&format!(
                    "VB b 0 DC {} AC 0.9m 18\nVE e 0 DC 0 AC 0.55m -44\n\
                     VC c 0 DC {} AC 0.7m 103\nQ1 c b e QT\n\
                     FB base 0 VB 1\nRB base 0 1k\nFC coll 0 VC 1\nRC coll 0 1k\n\
                     .MODEL QT {model}(IS=2u BF=75 BR=3 {early} TF=20n TR=0 CJE=0 CJC=0)",
                    sign * x,
                    sign * (x - y)
                ))
                .unwrap();
                for node in ["base", "coll"] {
                    let sweep = DistortionAnalysis::new(1e5, 1e7, 3).reference_signal(node);
                    for point in sweep.run(&circuit).unwrap() {
                        for (order, measured) in [
                            (2, point.second_harmonic_amplitude),
                            (3, point.third_harmonic_amplitude),
                        ] {
                            let w = f64::from(order) * point.omega;
                            let current = leading_harmonic(order, |be, bc| {
                                let vbe = x + sign * be;
                                let vbc = y + sign * bc;
                                let forward = sign * 2e-6 * (vbe / VT).exp_m1();
                                let reverse = sign * 2e-6 * (vbc / VT).exp_m1();
                                let modulation = 1. - vbc * inv_af - vbe * inv_ar;
                                if node == "coll" {
                                    let transport = modulation * (forward - reverse);
                                    Complex64::new(transport - reverse / 3., 0.)
                                } else {
                                    let base = forward / 75. + reverse / 3.;
                                    let charge =
                                        20e-9 * forward * if vbe > 0. { modulation } else { 1. };
                                    Complex64::new(base, w * charge)
                                }
                            });
                            let expected = current.norm() / LOAD;
                            assert!(
                                (measured - expected).abs() <= 3e-7 * expected,
                                "{model} {early} VBE={x} {node} H{order} at {} Hz, got {measured:e} vs {expected:e}",
                                point.frequency
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn loaded_base_mixes_collector_drive_and_second_harmonic_charge() {
    // Bias both junctions at +60 mV in forward coordinates. The base is
    // current driven, so its H2 voltage returns through both junctions.
    let bias = 0.06;
    let current = 2e-6 * (bias / VT).exp_m1();
    let gm = 2e-6 * (bias / VT).exp() / VT;
    let dc = LOAD * bias + current * (1. / 75. + 1. / 3.);
    let tf = 20e-9;
    let modulation = 1. - bias / 1.5 - bias / 0.95;
    let drive = Complex64::from_polar(0.5e-6, 11_f64.to_radians());
    let collector = Complex64::from_polar(0.7e-3, 75_f64.to_radians());

    for (model, sign) in [("NPN", 1.), ("PNP", -1.)] {
        let circuit = parse_netlist(&format!(
            "I1 0 out DC {} AC 0.5u 11\nR1 out 0 1k\nVC c 0 DC 0 AC 0.7m 75\n\
             Q1 c out 0 QT\n.MODEL QT {model}(IS=2u BF=75 BR=3 TF=20n TR=0 VAF=1.5 VAR=0.95)",
            sign * dc
        ))
        .unwrap();
        let slope_b = -sign * (1. / 1.5 + 1. / 0.95);
        let slope_c = sign / 1.5;
        let f0 = sign * current;
        for point in DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap() {
            let jw = Complex64::new(0., point.omega);
            let yb =
                |n: f64| LOAD + gm / 75. + gm / 3. + n * jw * tf * (gm * modulation + f0 * slope_b);
            let yc = -gm / 3. + jw * tf * f0 * slope_c;
            let v1 = (drive - yc * collector) / yb(1.);
            let m1 = slope_b * v1 + slope_c * collector;

            // Multiply the spectra of the forward current and the linear
            // modulation factor directly. Each phasor product contributes
            // half its peak amplitude at the sum frequency.
            let second = |v: Complex64| sign * gm * v.powu(2) / (4. * VT);
            let f2 = second(v1);
            let r2 = second(v1 - collector);
            let q2 = tf * (modulation * f2 + m1 * gm * v1 / 2.);
            let v2 = -(f2 / 75. + r2 / 3. + 2. * jw * q2) / yb(2.);
            let third =
                |v: Complex64| sign * gm * v * v2 / (2. * VT) + gm * v.powu(3) / (24. * VT.powi(2));
            let f3 = third(v1);
            let r3 = third(v1 - collector);
            let q3 =
                tf * (modulation * f3 + m1 * (gm * v2 + f2) / 2. + slope_b * v2 * gm * v1 / 2.);
            let v3 = -(f3 / 75. + r3 / 3. + 3. * jw * q3) / yb(3.);
            for (actual, expected) in [
                (point.second_harmonic_amplitude, v2.norm()),
                (point.third_harmonic_amplitude, v3.norm()),
            ] {
                assert!(
                    (actual - expected).abs() < 1e-6 * expected,
                    "{model} at {} Hz, got {actual:e} vs {expected:e}",
                    point.frequency
                );
            }
        }
    }
}

#[test]
fn zero_be_bias_requires_a_smooth_charge_law() {
    for model in ["NPN", "PNP"] {
        let run = |pins: &str, options: &str| {
            let circuit = parse_netlist(&format!(
                "VB b 0 DC 0 AC 1m\nVC c 0 DC 0 AC 0.3m 70\nQ1 {pins} QT\n\
                 .MODEL QT {model}(IS=1u {options})"
            ))
            .unwrap();
            DistortionAnalysis::new(1e6, 1e6, 1)
                .reference_signal("b")
                .run(&circuit)
        };
        // At zero bias the one-sided slopes can agree but the mixed or
        // second derivative of the modulated forward charge still changes.
        for early in ["VAF=2", "VAR=4", "VAF=2 VAR=4"] {
            let error = run("c b 0", &format!("TF=10n {early}")).unwrap_err();
            assert!(
                matches!(&error, SpicError::Analysis(reason) if reason.contains("Q1") && reason.contains("VBE")),
                "{error}"
            );
            run("c b 0", &format!("TF=0 TR=10n {early}")).unwrap();
        }
        run("c b 0", "TF=10n").unwrap();
        // A shorted BE never carries forward charge. A shorted BC makes
        // VAF alone ineffective for any base-emitter drive.
        run("c b b", "TF=10n VAF=2 VAR=4").unwrap();
        run("b b 0", "TF=10n VAF=2").unwrap();
        // With C and E tied together, equal and opposite slopes cancel.
        run("0 b 0", "TF=10n VAF=2 VAR=-2").unwrap();
    }
}

#[test]
fn balanced_base_current_at_zero_be_bias_is_still_a_charge_boundary() {
    for (model, sign) in [("NPN", 1.), ("PNP", -1.)] {
        // Supply exactly the BC base current at VBE = 0. Newton iteration
        // may leave a tiny residual voltage on this current-driven base.
        let cancellation = sign * 1e-6 * (-0.05 / VT).exp_m1();
        let run = |source: &str| {
            let circuit = parse_netlist(&format!(
                "{source}\nR1 b 0 1k\nVC c 0 DC {}\nQ1 c b 0 QT\n\
                 .MODEL QT {model}(IS=1u BF=10 BR=1 TF=10n VAF=2)",
                sign * 0.05
            ))
            .unwrap();
            DistortionAnalysis::new(1e6, 1e6, 1)
                .reference_signal("b")
                .run(&circuit)
        };
        let error = run(&format!("I1 0 b DC {cancellation} AC 1p")).unwrap_err();
        assert!(
            matches!(&error, SpicError::Analysis(reason) if reason.contains("Q1") && reason.contains("VBE")),
            "{error}"
        );
        // A bias just outside the 1 µV convergence tolerance is valid
        // on either side of the transition.
        for bias in [-2e-6, 2e-6] {
            run(&format!("VB b 0 DC {bias} AC 1n")).unwrap();
        }
    }
}
