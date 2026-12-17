use num_complex::Complex64;
use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist, SpicError};
use std::f64::consts::{E, TAU};

const NVT: f64 = 1.2 * 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
const LOAD: f64 = 1e-3 + 1e-12; // 1 kΩ and the node shunt.

fn check(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 5e-7,
        "got {actual:e}, expected {expected:e}"
    );
}

// Both terminals are voltage-clamped at every harmonic. The sensed drain
// current therefore follows the instantaneous cubic exactly. Project it
// over one period independently of the simulator's derivative expansion.
fn channel_harmonic(bias: f64, order: f64) -> f64 {
    let mut projection = Complex64::ZERO;
    for i in 0..64 {
        let t = TAU * i as f64 / 64.;
        let drain = bias + 0.015 * (t + 17_f64.to_radians()).cos();
        let overdrive = 1.4 + 0.024 * (t + 71_f64.to_radians()).cos();
        let channel = if drain < overdrive {
            drain * (2. * overdrive - drain)
        } else {
            overdrive * overdrive
        };
        let current = 250e-6 * channel * (1. + 0.15 * drain);
        projection += Complex64::from_polar(current, -order * t);
    }
    2. * projection.norm() / 64. / LOAD
}

#[test]
fn phased_channel_drives_match_fourier_projection_in_both_regions_and_lead_orders() {
    for bias in [0.4, 3.] {
        for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
            for pins in ["d g 0", "0 g d"] {
                let circuit = parse_netlist(&format!(
                    "VD d 0 DC {} AC 15m 17\nVG g 0 DC {} AC 24m 71\n\
                     J1 {pins} JM\n.MODEL JM {model}(VTO=-2 BETA=250u LAMBDA=.15 IS=0)\n\
                     F1 out 0 VD 1\nR1 out 0 1k\n",
                    sign * bias,
                    sign * -0.6
                ))
                .unwrap();
                let point = &DistortionAnalysis::new(100., 100., 1)
                    .run(&circuit)
                    .unwrap()[0];
                check(point.second_harmonic_amplitude, channel_harmonic(bias, 2.));
                check(point.third_harmonic_amplitude, channel_harmonic(bias, 3.));
            }
        }
    }
}

#[test]
fn complementary_channels_cancel_even_harmonics_and_reinforce_odd_harmonics() {
    // The same AC drive about opposite DC biases gives I(x) - I(-x).
    // Summing both currents before taking a magnitude checks the signs.
    let circuit = parse_netlist(
        "VDN dn 0 DC 3 AC 15m 17\nVGN gn 0 DC -0.6 AC 24m 71\n\
         VDP dp 0 DC -3 AC 15m 17\nVGP gp 0 DC 0.6 AC 24m 71\n\
         Jn dn gn 0 MN\nJp 0 gp dp MP\n\
         .MODEL MN NJF(VTO=-2 BETA=250u LAMBDA=.15 IS=0)\n\
         .MODEL MP PJF(VTO=-2 BETA=250u LAMBDA=.15 IS=0)\n\
         Fn out 0 VDN 1\nFp out 0 VDP 1\nR1 out 0 1k\n",
    )
    .unwrap();
    let point = &DistortionAnalysis::new(100., 100., 1)
        .run(&circuit)
        .unwrap()[0];
    assert!(point.second_harmonic_amplitude < 1e-15);
    check(
        point.third_harmonic_amplitude,
        2. * channel_harmonic(3., 3.),
    );
}

#[test]
fn loaded_gate_matches_two_parallel_junctions_in_forward_and_reverse_bias() {
    // Grounding both channel terminals leaves the gate junctions in parallel.
    // Set the DC current for a known normalized voltage x = sign * Vg / nVT.
    for (x, is) in [(16.5_f64, 2e-12), (-5., 200e-6)] {
        let (dc, d1, d2, d3) = if x > -3. {
            (x.exp_m1(), x.exp(), x.exp(), x.exp())
        } else {
            // The reverse junction law is -1 - (3/e)^3 x^-3.
            let a = (3. / E).powi(3);
            (
                -1. - a / x.powi(3),
                3. * a / x.powi(4),
                -12. * a / x.powi(5),
                60. * a / x.powi(6),
            )
        };
        for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
            let drive = sign * (LOAD * NVT * x + 2. * is * dc);
            let circuit = parse_netlist(&format!(
                "Ig 0 out DC {drive} AC 2u 37\nR1 out 0 1k\nC1 out 0 20n\n\
                 J1 0 out 0 JM\n.MODEL JM {model}(VTO=1 N=1.2 IS={is})\n"
            ))
            .unwrap();
            let g = 2. * is * d1 / NVT;
            let quadratic = sign * 2. * is * d2 / NVT.powi(2);
            let cubic = 2. * is * d3 / NVT.powi(3);
            let points = DistortionAnalysis::new(100., 1e4, 3).run(&circuit).unwrap();
            assert_eq!(points.len(), 3);
            for point in points {
                let y = |k: f64| Complex64::new(LOAD + g, TAU * k * point.frequency * 20e-9);
                let first = Complex64::from_polar(2e-6, 37_f64.to_radians()) / y(1.);
                let second = -quadratic * first.powu(2) / (4. * y(2.));
                // The second harmonic also mixes with the fundamental at 3ω.
                let third =
                    -(quadratic * first * second / 2. + cubic * first.powu(3) / 24.) / y(3.);
                check(point.second_harmonic_amplitude, second.norm());
                check(point.third_harmonic_amplitude, third.norm());
            }
        }
    }
}

#[test]
fn region_boundaries_reject_ambiguous_higher_derivatives() {
    for (gate, drain, is) in [
        (-2., 3., 0.),          // cutoff
        (-0.6, 1.4, 0.),        // pinch-off
        (-3. * NVT, 3., 1e-14), // gate junction branch transition
    ] {
        let circuit = parse_netlist(&format!(
            "Vg out 0 DC {gate} AC 1m\nVd d 0 {drain}\nJedge d out 0 JM\n\
             .MODEL JM NJF(VTO=-2 N=1.2 IS={is})\n"
        ))
        .unwrap();
        let error = DistortionAnalysis::new(100., 100., 1)
            .run(&circuit)
            .unwrap_err();
        assert!(
            matches!(&error, SpicError::Analysis(message) if message.contains("Jedge")),
            "{error}"
        );
    }
}
