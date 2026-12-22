use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, PoleZeroSweep},
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const AMPLIFIER: &str = include_str!("../examples/jfet_amplifier.cir");

#[test]
fn mirrored_amplifiers_share_the_same_signed_gain_and_pole() {
    let gm0 = 2.0 * 200e-6 * 1.5;
    let id0 = 200e-6 * 1.5_f64.powi(2);
    let gds = 0.02 * id0;
    let vout = (10.0 - 1e3 * id0) / (1.0 + 1e3 * gds);
    let gm = gm0 * (1.0 + 0.02 * vout);
    let g = gds + 1e-3;
    for sign in [1.0, -1.0] {
        for reverse in [false, true] {
            let mut deck = AMPLIFIER.to_owned();
            if sign < 0.0 {
                deck = deck
                    .replace("NJF(", "PJF(")
                    .replace("supply 0 10", "supply 0 -10")
                    .replace("DC -0.5", "DC 0.5");
            }
            if reverse {
                deck = deck.replace("J1 out gate 0", "J1 0 gate out");
            }
            let circuit = parse_netlist(&deck).unwrap();
            let output = circuit.get_node_index("out").unwrap() - 1;
            let dc = DCAnalysis::new().run(&circuit).unwrap();
            assert!((dc[output] - sign * vout).abs() < 2e-8);
            let results = ACAnalysis::new(10.0, 1e5, 21).run(&circuit).unwrap();
            for point in results {
                let expected = -gm / Complex64::new(g, TAU * point.frequency * 100e-9);
                let actual = point.voltages[output];
                assert!(
                    (actual / expected - 1.0).norm() < 1e-8,
                    "{actual} vs {expected}"
                );
            }
            let pz = PoleZeroSweep::from_directive(".PZ gate 0 out 0 VOL PZ")
                .unwrap()
                .run(&circuit)
                .unwrap();
            assert_eq!(pz.pole_real.len(), 1);
            assert!((pz.pole_real[0] + g / 100e-9).abs() < 2e-5);
            assert_eq!(pz.pole_imag, [0.0]);
            assert!(pz.zero_real.is_empty());
        }
    }
}
