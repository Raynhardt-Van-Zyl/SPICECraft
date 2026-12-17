use spice_core::{
    analysis::{ACAnalysis, DCAnalysis},
    circuit::elements::Mosfet,
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-8 * expected.abs(),
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn diffusion_and_parallel_devices_scale_both_channel_regions() {
    let mut mos = Mosfet::new("M1", 1, 2, 0, 0);
    assert_eq!(mos.model.ld, 0.);
    assert_eq!(mos.model.multiplier, 1.);
    assert_eq!(mos.model.effective_length(), mos.model.length);
    mos.model.kp = 40e-6;
    mos.model.vt0 = 0.8;
    mos.model.lambda = 0.05;
    mos.model.width = 12e-6;
    mos.model.length = 4e-6;

    // Vov = 1.2 V. In triode the current before modulation is
    // beta*(1.2*0.4 - 0.4²/2), and in saturation it is beta*1.2²/2.
    for (ld, multiplier, length, beta) in [
        (0., 1., 4e-6, 120e-6),
        (0.5e-6, 1., 3e-6, 160e-6),
        (0., 2.5, 4e-6, 300e-6),
        (0.5e-6, 2.5, 3e-6, 400e-6),
    ] {
        mos.model.ld = ld;
        mos.model.multiplier = multiplier;
        close(mos.model.effective_length(), length);
        let (ids, gm, gds) = mos.ids(2., 0.4, 0.);
        close(ids, beta * 0.4 * 1.02);
        close(gm, beta * 0.4 * 1.02);
        close(gds, beta * (0.8 * 1.02 + 0.05 * 0.4));

        let (ids, gm, gds) = mos.ids(2., 2., 0.);
        close(ids, beta * 0.72 * 1.1);
        close(gm, beta * 1.2 * 1.1);
        close(gds, beta * 0.05 * 0.72);
    }
}

#[test]
fn dc_load_line_and_small_signal_gate_and_supply_gains_use_the_same_geometry() {
    // Leff = 3 µm, M*W = 30 µm. With beta = 400 µA/V² and Vov = 1.2 V,
    // saturation gives |Id| = 288 µA * (1 + 0.05 * |Vout|).
    let conductance = 1e-3 + 1e-12 + 288e-6 * 0.05;
    let output = (4e-3 - 288e-6) / conductance;
    let gm = 480e-6 * (1. + 0.05 * output);
    for (kind, sign) in POLARITIES {
        for pins in ["out g 0 0", "0 g out 0"] {
            for (gate, supply, gain) in [(1, 0, -gm / conductance), (0, 1, 1e-3 / conductance)] {
                let circuit = parse_netlist(&format!(
                    "Vrail rail 0 DC {} AC {supply}\nVg g 0 DC {} AC {gate}\n\
                     Rd rail out 1k\nM1 {pins} ch W=12u L=4u M=2.5\n\
                     .model ch {kind}(LEVEL=1 VTO={} KP=40u LD=0.5u LAMBDA=0.05)",
                    4. * sign,
                    2. * sign,
                    0.8 * sign
                ))
                .unwrap();
                let out = circuit.get_node_index("out").unwrap() - 1;
                close(DCAnalysis::new().run(&circuit).unwrap()[out], sign * output);
                let ac = ACAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap();
                close(ac[0].voltages[out].re, gain);
                assert!(ac[0].voltages[out].im.abs() < 1e-12);
            }
        }
    }
}

#[test]
fn overlap_susceptance_uses_parallel_widths_and_effective_lengths_at_physical_pins() {
    // With a unit gate phasor, Im(I)/omega isolates each capacitor even
    // while the channel conducts. LD changes only the gate-bulk overlap.
    for (kind, sign) in POLARITIES {
        for (drain, source) in [(3., 0.), (0., 3.)] {
            for (model, instance, gs, gd, gb) in [
                ("", "", 24e-12, 60e-12, 48e-12),
                ("LD=0.5u", "", 24e-12, 60e-12, 36e-12),
                ("", "M=2.5", 60e-12, 150e-12, 120e-12),
                ("LD=0.5u", "M=2.5", 60e-12, 150e-12, 90e-12),
            ] {
                let circuit = parse_netlist(&format!(
                    "Vd d 0 {}\nVs s 0 {}\nVb b 0 0\nVg g 0 DC {} AC 1\n\
                     M1 d g s b ch W=12u L=4u {instance}\n\
                     .model ch {kind}(LEVEL=1 VTO={sign} KP=40u {model} CGSO=2u CGDO=5u CGBO=12u)",
                    sign * drain,
                    sign * source,
                    sign * 2.
                ))
                .unwrap();
                let ac = ACAnalysis::new(1e6, 1e6, 1).run(&circuit).unwrap();
                for (branch, cap) in [("vs", gs), ("vd", gd), ("vb", gb), ("vg", -gs - gd - gb)] {
                    close(ac[0].branch_currents[branch].im / (TAU * 1e6), cap);
                }
            }
        }
    }
}
