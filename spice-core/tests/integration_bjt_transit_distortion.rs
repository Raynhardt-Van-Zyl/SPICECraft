use num_complex::Complex64;
use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist};

const K_OVER_Q: f64 = 1.380649e-23 / 1.602176634e-19;
const LOAD: f64 = 1e-3 + 1e-12; // 1 kΩ and the solver's shunt.

fn check(actual: f64, expected: Complex64) {
    let expected = expected.norm();
    assert!(
        (actual - expected).abs() <= 1e-7 * expected + 1e-20,
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn forward_and_reverse_storage_follow_their_own_biased_transport_currents() {
    // Prescribing all terminal voltages eliminates harmonic feedback. F1
    // copies the total base current into the 1 kΩ readout. Distinct phases
    // make the relative signs of conduction and charge observable.
    let phasor = |mv: f64, degrees: f64| Complex64::from_polar(mv * 1e-3, degrees.to_radians());
    let be = phasor(0.8, 11.) - phasor(0.25, 81.);
    let bc = phasor(0.8, 11.) - phasor(0.55, -37.);
    let vt = K_OVER_Q * 340.15;
    let nominal_vt = K_OVER_Q * 300.15;
    let saturation =
        1e-15 * (340.15_f64 / 300.15).powi(2) * (0.2 * (nominal_vt.recip() - vt.recip())).exp();
    let gm = |bias: f64| saturation * (bias / vt).exp() / vt;

    for (model, sign) in [("NPN", 1.), ("PNP", -1.)] {
        for (tf, tr) in [(4e-9, 0.), (0., 17e-9), (4e-9, 17e-9)] {
            let circuit = parse_netlist(&format!(
                ".TEMP 67\nVB b 0 DC {} AC 0.8m 11\nVE e 0 DC {} AC 0.25m 81\n\
                 VC c 0 DC {} AC 0.55m -37\nQ1 c b e QT\nF1 out 0 VB 1\nR1 out 0 1k\n\
                 .MODEL QT {model}(IS=1e-15 TNOM=27 EG=0.2 XTI=2 BF=75 BR=3 \
                 TF={tf} TR={tr} CJE=0 CJC=0)",
                sign * 0.55,
                sign * 0.03,
                sign * 0.055
            ))
            .unwrap();
            for point in DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap() {
                // Ibase = Itransport/β while Qdiff = τ Itransport. The
                // displacement current multiplier is j n ω at harmonic n.
                let harmonic = |n: u32| {
                    let w = f64::from(n) * point.omega;
                    let forward = gm(0.52) * Complex64::new(1. / 75., w * tf);
                    let reverse = gm(0.495) * Complex64::new(1. / 3., w * tr);
                    (forward * be.powu(n) + reverse * bc.powu(n)) / LOAD
                };
                check(
                    point.second_harmonic_amplitude,
                    harmonic(2) * sign / (4. * vt),
                );
                check(
                    point.third_harmonic_amplitude,
                    harmonic(3) / (24. * vt.powi(2)),
                );
            }
        }
    }
}

#[test]
fn loaded_base_includes_the_second_harmonic_in_the_third_order_charge() {
    // Tied collector and emitter make both junction voltages equal to V(out).
    // A second NPN with no stored charge provides a fixed even derivative
    // against which a PNP reversal can be detected in the H3 magnitude.
    let vt = K_OVER_Q * 300.15;
    let gm = 2e-6 / vt;
    let g = gm * (1. / 8. + 1. / 4.);
    let reference = 1e-6 / vt * (1. / 3. + 1. / 6.);
    // At zero bias, add the BE depletion law C(v)=12 pF / sqrt(1-v/0.75)
    // to the two diffusion capacitances before differentiating the sum.
    let diffusion = gm * (150e-9 + 300e-9);
    let depletion = 12e-12;
    let q2 = diffusion / vt + depletion * 0.5 / 0.75;
    let q3 = diffusion / vt.powi(2) + depletion * 0.5 * 1.5 / 0.75_f64.powi(2);
    for (model, sign) in [("NPN", 1.), ("PNP", -1.)] {
        let circuit = parse_netlist(&format!(
            "V1 in 0 DC 0 AC 1m 29\nR1 in out 1k\nQ1 0 out 0 QT\nQ2 0 out 0 QR\n\
             .MODEL QT {model}(IS=2u BF=8 BR=4 TF=150n TR=300n CJE=12p VJE=0.75 MJE=0.5 CJC=0)\n\
             .MODEL QR NPN(IS=1u BF=3 BR=6 TF=0 TR=0 CJE=0 CJC=0)"
        ))
        .unwrap();
        for point in DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap() {
            let w = point.omega;
            let y = |n: f64| Complex64::new(LOAD + g + reference, n * w * (diffusion + depletion));
            let second = |n: f64| Complex64::new((sign * g + reference) / vt, sign * n * w * q2);
            let third = Complex64::new((g + reference) / vt.powi(2), 3. * w * q3);
            let v1 = Complex64::from_polar(1e-6, 29_f64.to_radians()) / y(1.);
            let v2 = -second(2.) * v1.powu(2) / (4. * y(2.));
            let v3 = -(second(3.) * v1 * v2 / 2. + third * v1.powu(3) / 24.) / y(3.);
            check(point.second_harmonic_amplitude, v2);
            check(point.third_harmonic_amplitude, v3);
        }
    }
}
