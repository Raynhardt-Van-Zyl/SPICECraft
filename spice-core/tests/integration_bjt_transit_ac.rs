use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, PoleZeroAnalysis},
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];
const K_OVER_Q: f64 = 1.380_649e-23 / 1.602_176_634e-19;
const VT: f64 = K_OVER_Q * 300.15;
const IS: f64 = 3e-12;

fn transport_slope(voltage: f64) -> f64 {
    IS * (voltage / VT).exp() / VT
}

fn close(actual: f64, expected: f64, relative: f64) {
    assert!(
        (actual - expected).abs() <= expected.abs() * relative,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn grounded_junctions_add_their_transit_times_and_default_to_zero() {
    // At equal junction bias gF = gR = g. The base sees a conductance
    // g/BF + g/BR and a diffusion capacitance g*(TF + TR).
    for (kind, sign) in POLARITIES {
        for voltage in [-0.1, 0., 0.42] {
            for (params, time) in [
                ("", 0.),
                ("TF=0 TR=0", 0.),
                ("TF=9n", 9e-9),
                ("TR=37n", 37e-9),
                ("TF=9n TR=37n", 46e-9),
            ] {
                let circuit = parse_netlist(&format!(
                    "Vb b 0 DC {} AC 1\nQ1 0 b 0 QX\n\
                     .MODEL QX {kind}(IS=3e-12 BF=17 BR=4 {params})\n",
                    sign * voltage
                ))
                .unwrap();
                let g = transport_slope(voltage);
                for point in ACAnalysis::new(1e5, 1e9, 3).run(&circuit).unwrap() {
                    // I(Vb) is positive into the source. The solver adds
                    // a 1 pS shunt to the driven node.
                    let y = -point.branch_currents["vb"];
                    close(y.re, g * (1. / 17. + 1. / 4.) + 1e-12, 1e-8);
                    close(y.im / point.omega, g * time, 1e-8);
                }
            }
        }
    }
}

#[test]
fn floating_leads_add_graded_depletion_and_transport_charge_on_each_junction() {
    // VBE = 0.42 V lies above the 0.28 V knee. The linear continuation
    // increases the knee capacitance by 25%. VBC = 0.36 V is below its knee.
    let cbe = 8e-12 * 2_f64.sqrt() * 1.25 + 9e-9 * transport_slope(0.42);
    let cbc = 3e-12 / 0.8 + 37e-9 * transport_slope(0.36);
    for (kind, sign) in POLARITIES {
        for gains in ["BF=2 BR=3", "BF=250 BR=75"] {
            let circuit = parse_netlist(&format!(
                "Vb b 0 DC {} AC 2\nVe e 0 DC {} AC 0.5\nVc c 0 DC {} AC 3\n\
                 Q1 c b e QX\n.MODEL QX {kind}(IS=3e-12 {gains} TF=9n TR=37n \
                 CJE=8p VJE=0.56 MJE=0.5 CJC=3p VJC=1 MJC=0.5 FC=0.5)\n",
                sign * 0.43,
                sign * 0.01,
                sign * 0.07
            ))
            .unwrap();
            // The three real drives impose AC Vbe = 1.5 V, Vbc = -1 V.
            // The transport and base currents have no imaginary component.
            let qe = 1.5 * cbe;
            let qc = -cbc;
            for point in ACAnalysis::new(1e5, 1e9, 3).run(&circuit).unwrap() {
                for (source, charge) in [("ve", qe), ("vc", qc), ("vb", -qe - qc)] {
                    close(point.branch_currents[source].im / point.omega, charge, 1e-8);
                }
            }
        }
    }
}

#[test]
fn diffusion_capacitance_tracks_saturation_current_and_thermal_voltage() {
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "Vb b 0 DC 0 AC 1\nVe e 0 {}\nVc c 0 {}\nQ1 c b e QX\n\
             .MODEL QX {kind}(IS=3e-12 TF=9n TR=37n TNOM=40 EG=0.4 XTI=1.5 XTB=0.7)\n",
            -sign * 0.42,
            -sign * 0.36
        ))
        .unwrap();
        for celsius in [40., -20., 90., 40.] {
            circuit.set_temperature(celsius).unwrap();
            let kelvin = celsius + 273.15;
            let vt = K_OVER_Q * kelvin;
            let vt_nom = K_OVER_Q * 313.15;
            let is = IS * (kelvin / 313.15).powf(1.5) * (0.4 / vt_nom - 0.4 / vt).exp();
            let points = ACAnalysis::new(1e6, 1e6, 1).run(&circuit).unwrap();
            for (source, bias, time) in [("ve", 0.42, 9e-9), ("vc", 0.36, 37e-9)] {
                let expected = time * is * (bias / vt).exp() / vt;
                let measured = points[0].branch_currents[source].im / points[0].omega;
                close(measured, expected, 1e-8);
            }
        }
    }
}

#[test]
fn transit_feedback_sets_the_ac_gain_pole_and_right_half_plane_zero() {
    // Clamp the base to |0.42 V|. Set the load supply so the output is
    // |0.06 V|, giving the base-output junction a forward bias of 0.36 V.
    // Interchanging collector and emitter exchanges the roles of TF and TR.
    let current = |v: f64| IS * (v / VT).exp_m1();
    for (kind, sign) in POLARITIES {
        for (pins, beta, transit) in [("out in 0", 4., 37e-9), ("0 in out", 17., 9e-9)] {
            let factor = 1. + 1. / beta;
            let rail = 0.06 + 2000. * (current(0.42) - factor * current(0.36));
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {} AC 1\nVrail rail 0 {}\nRload rail out 2k\n\
                 Q1 {pins} QX\n.MODEL QX {kind}(IS=3e-12 BF=17 BR=4 TF=9n TR=37n)\n",
                sign * 0.42,
                sign * rail,
            ))
            .unwrap();
            // KCL gives H(s) = (sC - gm)/(sC + go). The base-ground
            // junction loads the ideal drive and adds no output pole.
            let feedback = factor * transport_slope(0.36);
            let gm = transport_slope(0.42) - feedback;
            let go = 1. / 2000. + feedback;
            let cap = transit * transport_slope(0.36);
            let corner = go / (TAU * cap);
            let out = circuit.get_node_index("out").unwrap() - 1;
            let response = ACAnalysis::new(corner / 10., corner * 10., 3)
                .run(&circuit)
                .unwrap();
            for point in response {
                let sc = Complex64::new(0., point.omega * cap);
                let expected = (sc - gm) / (sc + go);
                let measured = point.voltages[out];
                assert!(
                    (measured - expected).norm() < 1e-6 * expected.norm(),
                    "{kind} ({pins}) at {} Hz, got {measured}, expected {expected}",
                    point.frequency
                );
            }
            let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
            assert_eq!(roots.pole_real.len(), 1);
            assert_eq!(roots.zero_real.len(), 1);
            close(roots.pole_real[0], -go / cap, 1e-6);
            close(roots.zero_real[0], gm / cap, 1e-6);
            assert_eq!(roots.pole_imag, [0.]);
            assert_eq!(roots.zero_imag, [0.]);
        }
    }
}
