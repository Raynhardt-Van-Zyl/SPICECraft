use num_complex::Complex64;
use spice_core::{
    analysis::{
        noise::{KB, Q},
        ACAnalysis, DCAnalysis, NoiseAnalysis, NoiseType, PoleZeroAnalysis,
        TransferFunctionAnalysis,
    },
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];
const IS: f64 = 3e-12;
const VT: f64 = KB * 300.15 / Q;
const GMIN: f64 = 1e-12;
const MODEL: &str = "IS=3e-12 BF=17 BR=4 TF=9n TR=37n";

fn current(v: f64) -> f64 {
    IS * (v / VT).exp_m1()
}

fn slope(v: f64) -> f64 {
    IS * (v / VT).exp() / VT
}

#[track_caller]
fn close(actual: f64, expected: f64, floor: f64) {
    assert!(
        (actual - expected).abs() <= floor + 1e-7 * expected.abs(),
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn signed_early_voltages_scale_only_the_net_transport_current() {
    // u and v are the forward-positive BE and BC junction voltages.
    for (kind, sign) in POLARITIES {
        for (params, inv_f, inv_r) in [
            ("", 0., 0.),
            ("VAF=0 VAR=0", 0., 0.),
            ("VAF=10", 0.1, 0.),
            ("VAR=20", 0., 0.05),
            ("VA=10 VB=20", 0.1, 0.05),
            ("VAF=-10 VAR=20", -0.1, 0.05),
            ("VAF=10 VAR=-20", 0.1, -0.05),
            // At v = 0.36 V the multiplier vanishes and Ic = -IR/BR.
            ("VAF=0.36", 1. / 0.36, 0.),
        ] {
            for (u, v) in [(0.42, -1.58), (-1.58, 0.42), (0.42, 0.36), (0.42, 0.42)] {
                let circuit = parse_netlist(&format!(
                    "Vb b 0 0\nVe e 0 {}\nVc c 0 {}\nQ1 c b e QX\n\
                     .MODEL QX {kind}({MODEL} {params})\n",
                    -sign * u,
                    -sign * v
                ))
                .unwrap();
                let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
                let transport = (current(u) - current(v)) * (1. - v * inv_f - u * inv_r);
                let ic = sign * (transport - current(v) / 4.);
                let ib = sign * (current(u) / 17. + current(v) / 4.);
                // Subtract the solver's 1 pS shunt from the supplied currents.
                for (source, voltage, expected) in [
                    ("vc", -sign * v, ic),
                    ("vb", 0., ib),
                    ("ve", -sign * u, -ic - ib),
                ] {
                    let measured = -state.branch_currents[source] - GMIN * voltage;
                    close(measured, expected, 1e-14);
                }
            }
        }
    }
}

#[test]
fn clamped_terminal_admittances_include_the_transit_charge_cross_derivative() {
    for (kind, sign) in POLARITIES {
        for (u, v) in [(0.42, -1.58), (0.42, 0.36), (0., 0.36), (-0.01, 0.36)] {
            let d = 1. - v / 10. - u / 20.;
            let net = current(u) - current(v);
            let forward = d * slope(u) - net / 20.;
            let reverse = d * slope(v) + net / 10.;
            // In forward bias Qbe = TF * IF * D in junction coordinates.
            // A collector-only drive changes this charge even at fixed Vbe.
            let (cbe, cross) = if u > 0. {
                (
                    9e-9 * (d * slope(u) - current(u) / 20.),
                    -9e-9 * current(u) / 10.,
                )
            } else {
                (9e-9 * slope(u), 0.)
            };
            let cbc = 37e-9 * slope(v);
            for (e, c) in [(1., 0.), (0., 1.)] {
                let circuit = parse_netlist(&format!(
                    "Vb b 0 0\nVe e 0 DC {} AC {e}\nVc c 0 DC {} AC {c}\n\
                     Q1 c b e QX\n.MODEL QX {kind}({MODEL} VAF=10 VAR=20)\n",
                    -sign * u,
                    -sign * v,
                ))
                .unwrap();
                let gc = -e * forward + c * (reverse + slope(v) / 4.);
                let gb = -e * slope(u) / 17. - c * slope(v) / 4.;
                let qe = e * cbe + c * cross;
                let qc = c * cbc;
                for point in ACAnalysis::new(1e6, 1e8, 2).run(&circuit).unwrap() {
                    for (source, g, charge) in [
                        ("vc", gc + c * GMIN, qc),
                        ("vb", gb, -qe - qc),
                        ("ve", -gc - gb + e * GMIN, qe),
                    ] {
                        let measured = -point.branch_currents[source];
                        close(measured.re, g, 1e-14);
                        close(measured.im / point.omega, charge, 1e-25);
                    }
                }
            }
        }
    }
}

#[test]
fn amplifier_dc_gain_noise_and_roots_share_the_early_output_conductance() {
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "V1 in 0 DC {} AC 1\nVcc rail 0 {}\nRload rail out 10k\nQ1 out in 0 QX\n\
             .MODEL QX {kind}({MODEL} VAF=10 VAR=20 CJC=30p MJC=0)\n",
            sign * 0.42,
            sign * 5.
        ))
        .unwrap();
        circuit.set_temperature(27.).unwrap();
        // In forward active operation IR = -IS. At fixed input, the collector
        // current is affine in output voltage with slope (IF + IS)/VAF.
        let net = current(0.42) + IS;
        let conductance = 1. / 10000. + GMIN + net / 10.;
        let offset = net * (1. - 0.42 / 10. - 0.42 / 20.) + IS / 4.;
        let output = (5. / 10000. - offset) / conductance;
        let d = 1. + (output - 0.42) / 10. - 0.42 / 20.;
        let ic = net * d + IS / 4.;
        let gm = slope(0.42) * d - net * (1. / 10. + 1. / 20.);
        let out = circuit.get_node_index("out").unwrap() - 1;
        let dc = DCAnalysis::new().run(&circuit).unwrap();
        close(dc[out], sign * output, 0.);
        let tf = TransferFunctionAnalysis::new()
            .run(&mut circuit, "V1", "out")
            .unwrap();
        close(tf.gain, -gm / conductance, 0.);
        close(tf.output_impedance, conductance.recip(), 0.);

        // With an ideal base drive, the BC capacitor feeds the input to
        // the collector. H(s) = (s Cbc - gm) / (s Cbc + conductance).
        let cbc = 30e-12;
        let ac = ACAnalysis::new(1., 1e8, 5).run(&circuit).unwrap();
        let noise = NoiseAnalysis::new(1., 1e8, 5)
            .run_with_input(&circuit, "V1")
            .unwrap();
        for (response, point) in ac.iter().zip(noise) {
            let sc = Complex64::new(0., TAU * point.output.frequency * cbc);
            let z = 1. / (conductance + sc);
            let gain = (sc - gm) * z;
            for measured in [response.voltages[out], point.transfer] {
                assert!((measured - gain).norm() <= 1e-7 * gain.norm());
            }
            // The clamped base suppresses base shot noise at the output.
            let shot = (2. * Q * ic).sqrt() * z.norm();
            let thermal = (4. * KB * 300.15 / 10000.).sqrt() * z.norm();
            let total = shot.hypot(thermal);
            let collector = point
                .output
                .contributions
                .iter()
                .find(|s| s.source_name == "Q1" && s.noise_type == NoiseType::Shot)
                .unwrap();
            close(collector.value, shot, 0.);
            close(point.output.total_noise, total, 0.);
            close(point.input_noise.unwrap(), total / gain.norm(), 0.);
        }
        let pz = PoleZeroAnalysis::new().run(&circuit).unwrap();
        assert_eq!(pz.pole_real.len(), 1);
        assert_eq!(pz.zero_real.len(), 1);
        close(pz.pole_real[0], -conductance / cbc, 0.);
        close(pz.zero_real[0], gm / cbc, 0.);
        assert_eq!(pz.pole_imag, [0.]);
        assert_eq!(pz.zero_imag, [0.]);
    }
}
