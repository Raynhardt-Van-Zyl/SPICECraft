use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, PoleZeroAnalysis},
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];
const OVERLAP: &str = "CGSO=2n CGDO=5n CGBO=7n";
const GMIN: f64 = 1e-12;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 1e-7,
        "got {actual:e}, expected {expected:e}"
    );
}

fn check_gain(actual: Complex64, expected: Complex64) {
    assert!(
        (actual - expected).norm() < 1e-8 * expected.norm(),
        "got {actual}, expected {expected}"
    );
}

#[test]
fn overlap_currents_use_the_physical_pins_in_cutoff_forward_and_reverse_operation() {
    // Four independent real AC drives isolate displacement currents in
    // the imaginary parts of the branch currents. Vgs=1.5, Vgd=-1, Vgb=-1.25.
    for (kind, sign) in POLARITIES {
        for (instance, w, l) in [("", 6e-6, 6e-6), ("W=12u L=3u", 12e-6, 3e-6)] {
            let qs = 1.5 * 2e-9 * w;
            let qd = -5e-9 * w;
            let qb = -1.25 * 7e-9 * l;
            for (d, g, s) in [(3., 0.2, 0.), (3., 2., 0.), (0., 2., 3.)] {
                let mut circuit = parse_netlist(&format!(
                    "Vd d 0 DC {} AC 3\nVg g 0 DC {} AC 2\nVs s 0 DC {} AC 0.5\n\
                     Vb b 0 DC {} AC 3.25\nM1 d g s b MOD {instance}\n\
                     .MODEL MOD {kind}(LEVEL=1 VTO={sign} W=6u L=6u {OVERLAP})\n",
                    sign * d,
                    sign * g,
                    sign * s,
                    -sign * 0.5
                ))
                .unwrap();
                for temp in [27., 82.] {
                    circuit.set_temperature(temp).unwrap();
                    let points = ACAnalysis::new(1e5, 1e9, 3).run(&circuit).unwrap();
                    assert_eq!(points.len(), 3);
                    for point in points {
                        for (source, charge) in
                            [("vs", qs), ("vd", qd), ("vb", qb), ("vg", -qs - qd - qb)]
                        {
                            close(
                                point.branch_currents[source].im,
                                TAU * point.frequency * charge,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn each_overlap_alone_or_in_parallel_sets_the_gate_pole() {
    for (options, cap) in [
        ("CGSO=2n", 16e-15),
        ("CGDO=5n", 40e-15),
        ("CGBO=7n", 14e-15),
        (OVERLAP, 70e-15),
    ] {
        let circuit = parse_netlist(&format!(
            "V1 in 0 AC 1\nRg in out 20k\nM1 0 out 0 0 CH W=8u L=2u\n\
             .MODEL CH NMOS(LEVEL=1 {options})\n"
        ))
        .unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let drive = 1. / 20e3;
        let g = drive + GMIN;
        let corner = g / (TAU * cap);
        let points = ACAnalysis::new(corner / 100., corner * 100., 5)
            .run(&circuit)
            .unwrap();
        assert!(points[0].voltages[out].norm() > 0.99);
        assert!(points[4].voltages[out].norm() < 0.011);
        for point in points {
            check_gain(
                point.voltages[out],
                drive / Complex64::new(g, point.omega * cap),
            );
        }
        let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
        assert_eq!(roots.pole_real.len(), 1);
        close(roots.pole_real[0], -g / cap);
        assert_eq!(roots.pole_imag, [0.]);
        assert!(roots.zero_real.is_empty());
    }
}

#[test]
fn gate_feedback_produces_a_right_half_plane_zero_at_the_biased_transconductance() {
    // Vov=1 V, beta=KP W/L=800 µA/V². Solve the drain load line with
    // channel-length modulation before computing gm at that operating point.
    let go = 1. / 2000. + 0.02 * 400e-6 + GMIN;
    let vout = (6. / 2000. - 400e-6) / go;
    let gm = 800e-6 * (1. + 0.02 * vout);
    for (kind, sign) in POLARITIES {
        // Reversing the channel changes the physical feedback capacitor
        // from Cgd to Cgs. The gate-to-ground terms load only the ideal drive.
        for (pins, cap) in [("out in 0 0", 40e-15), ("0 in out 0", 16e-15)] {
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {} AC 1\nVrail rail 0 {}\nRd rail out 2k\n\
                 M1 {pins} CH W=8u L=2u\n\
                 .MODEL CH {kind}(VTO={sign} KP=200u LAMBDA=.02 {OVERLAP})\n",
                sign * 2.,
                sign * 6.
            ))
            .unwrap();
            let out = circuit.get_node_index("out").unwrap() - 1;
            close(DCAnalysis::new().run(&circuit).unwrap()[out], sign * vout);
            let corner = go / (TAU * cap);
            let points = ACAnalysis::new(corner / 100., corner * 100., 5)
                .run(&circuit)
                .unwrap();
            assert!(points[0].voltages[out].re < -1.);
            assert!(points[4].voltages[out].re > 0.99);
            for point in points {
                let feedback = Complex64::new(0., point.omega * cap);
                check_gain(point.voltages[out], (feedback - gm) / (feedback + go));
            }
            let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
            assert_eq!(roots.pole_real.len(), 1);
            assert_eq!(roots.zero_real.len(), 1);
            close(roots.pole_real[0], -go / cap);
            close(roots.zero_real[0], gm / cap);
            assert_eq!(roots.pole_imag, [0.]);
            assert_eq!(roots.zero_imag, [0.]);
        }
    }
}

#[test]
fn finite_gate_drive_couples_the_two_storage_nodes_and_preserves_both_poles() {
    let circuit = parse_netlist(&format!(
        "V1 in 0 DC 2 AC 1\nRg in gate 5k\nVrail rail 0 6\nRd rail out 2k\n\
         M1 out gate 0 0 CH W=8u L=2u\n.MODEL CH NMOS(VTO=1 KP=200u LAMBDA=0 {OVERLAP})\n"
    ))
    .unwrap();
    let gate = circuit.get_node_index("gate").unwrap() - 1;
    let out = circuit.get_node_index("out").unwrap() - 1;
    let drive = 1. / 5000.;
    let gg = drive + GMIN;
    let go = 1. / 2000. + 2. * GMIN; // Node shunt and minimum channel conductance.
    let gm = 800e-6 * (2. * drive / gg - 1.);
    let ground_cap = 30e-15; // Cgs + Cgb
    let feedback = 40e-15;
    // Expand the two-node determinant. The off-diagonal terms cancel
    // the squared feedback capacitance and add gm*Cgd to the linear term.
    let d0 = gg * go;
    let d1 = gg * feedback + go * (ground_cap + feedback) + gm * feedback;
    let d2 = ground_cap * feedback;
    let points = ACAnalysis::new(1e6, 1e11, 11).run(&circuit).unwrap();
    for point in points {
        let s = Complex64::new(0., point.omega);
        let determinant = d0 + s * (d1 + s * d2);
        check_gain(
            point.voltages[gate],
            drive * (go + s * feedback) / determinant,
        );
        check_gain(
            point.voltages[out],
            drive * (s * feedback - gm) / determinant,
        );
    }
    let mut roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
    roots.pole_real.sort_by(f64::total_cmp);
    let sum = d1 + (d1 * d1 - 4. * d0 * d2).sqrt();
    assert_eq!(roots.pole_real.len(), 2);
    close(roots.pole_real[0], -sum / (2. * d2));
    close(roots.pole_real[1], -2. * d0 / sum);
    assert_eq!(roots.pole_imag, [0., 0.]);
    assert_eq!(roots.zero_real.len(), 1);
    close(roots.zero_real[0], gm / feedback);
    assert_eq!(roots.zero_imag, [0.]);
}
