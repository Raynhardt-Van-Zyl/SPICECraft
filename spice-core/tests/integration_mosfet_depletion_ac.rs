use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, PoleZeroAnalysis},
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];
const GMIN: f64 = 1e-12;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-8 * expected.abs(),
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn body_currents_follow_the_physical_pins_on_both_sides_of_the_depletion_knee() {
    // Forward-positive junction bias and C(V)/C(0). The defaults are
    // PB=0.8, MJ=0.5 and FC=0.5. The tangent at 0.4 V extends beyond PB.
    let root2 = 2_f64.sqrt();
    let cases = [
        ("", (-2.4, 0.5), (0., 1.)),
        ("", (0.2, 2. / 3_f64.sqrt()), (0.4, root2)),
        ("", (-1., 2. / 3.), (1.2, 2. * root2)),
        (
            "PB=1 MJ=.25 FC=.75",
            (-0.5, 1.5_f64.powf(-0.25)),
            (0.9, 1.15 * root2),
        ),
        ("MJ=0", (-2.4, 1.), (1.2, 1.)),
    ];
    for (kind, sign) in POLARITIES {
        for (params, low, high) in cases {
            // Reverse channel operation without swapping CBD and CBS.
            for ((bd, rd), (bs, rs)) in [(low, high), (high, low)] {
                for (instance, scale) in [("", 1.), ("W=7u L=3u M=2.5", 2.5)] {
                    let circuit = parse_netlist(&format!(
                        "Vb b 0 DC {} AC 2\nVd d 0 DC {} AC 4\nVs s 0 DC {} AC .5\n\
                         Vg g 0 {}\nM1 d g s b ch {instance}\n\
                         .MODEL ch {kind}(LEVEL=1 CBD=17p CBS=11p {params})\n",
                        sign * 0.25,
                        sign * (0.25 - bd),
                        sign * (0.25 - bs),
                        sign * 2.
                    ))
                    .unwrap();
                    // All AC voltages are real. Only the two junctions
                    // contribute quadrature current, with Vbd=-2 and Vbs=1.5.
                    let qd = -2. * scale * 17e-12 * rd;
                    let qs = 1.5 * scale * 11e-12 * rs;
                    let points = ACAnalysis::new(1e4, 1e7, 2).run(&circuit).unwrap();
                    assert_eq!(points.len(), 2);
                    for point in points {
                        for (branch, q) in [("vd", qd), ("vs", qs), ("vb", -qd - qs)] {
                            close(point.branch_currents[branch].im / point.omega, q);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn forward_biased_body_node_has_a_single_pole_from_the_enabled_junctions() {
    for (kind, sign) in POLARITIES {
        for (params, c0) in [
            ("CBD=17p", 17e-12),
            ("CBS=11p", 11e-12),
            ("CBD=17p CBS=11p", 28e-12),
        ] {
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {} AC 1\nR1 in out 1k\nM1 0 0 0 out ch M=3\n\
                 .MODEL ch {kind}(LEVEL=1 {params} PB=1 MJ=.5 FC=.5)\n",
                sign * 0.75
            ))
            .unwrap();
            let out = circuit.get_node_index("out").unwrap() - 1;
            // No substrate conduction. Only the numerical shunt loads R1 in DC.
            let g = 1e-3 + GMIN;
            let bias = 0.75e-3 / g;
            close(DCAnalysis::new().run(&circuit).unwrap()[out], sign * bias);
            let cap = 3. * c0 * 2_f64.sqrt() * (1. + bias - 0.5);
            let pole = -g / cap;
            let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
            assert_eq!(roots.pole_real.len(), 1);
            close(roots.pole_real[0], pole);
            assert_eq!(roots.pole_imag, [0.]);
            assert!(roots.zero_real.is_empty());
            let corner = -pole / TAU;
            let point = &ACAnalysis::new(corner, corner, 1).run(&circuit).unwrap()[0];
            close(point.voltages[out].re, 0.5e-3 / g);
            close(point.voltages[out].im, -0.5e-3 / g);
        }
    }
}

#[test]
fn reverse_biased_body_capacitance_moves_the_drain_pole_but_not_the_gate_feedback_zero() {
    // M=2, beta=600 µA/V² and Vov=1 V. The 300 µA drain current
    // leaves |Vout|=2.4 V, halving the junction capacitance at that pin.
    let gm = 600e-6;
    let conductance = 1. / 2000. + 2. * GMIN; // Node shunt and channel floor.
    for (kind, sign) in POLARITIES {
        for (pins, feedback, body) in [
            ("out in 0 0", 40e-12, 17e-12),
            ("0 in out 0", 16e-12, 11e-12),
        ] {
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {} AC 1\nVdd rail 0 {}\nRd rail out 2k\n\
                 M1 {pins} ch W=4u L=2u M=2\n\
                 .MODEL ch {kind}(VTO={sign} KP=150u LAMBDA=0 CBD=17p CBS=11p \
                 CGSO=2u CGDO=5u CGBO=7u)\n",
                sign * 2.,
                sign * 3.
            ))
            .unwrap();
            let out = circuit.get_node_index("out").unwrap() - 1;
            close(DCAnalysis::new().run(&circuit).unwrap()[out], sign * 2.4);
            let total = body + feedback;
            let points = ACAnalysis::new(1e4, 1e9, 6).run(&circuit).unwrap();
            assert_eq!(points.len(), 6);
            for point in points {
                let s = Complex64::new(0., point.omega);
                let expected = (s * feedback - gm) / (conductance + s * total);
                let actual = point.voltages[out];
                assert!(
                    (actual - expected).norm() < 1e-8 * expected.norm(),
                    "{actual} vs {expected}"
                );
            }
            let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
            assert_eq!(roots.pole_real.len(), 1);
            assert_eq!(roots.zero_real.len(), 1);
            close(roots.pole_real[0], -conductance / total);
            close(roots.zero_real[0], gm / feedback);
            assert_eq!(roots.pole_imag, [0.]);
            assert_eq!(roots.zero_imag, [0.]);
        }
    }
}
