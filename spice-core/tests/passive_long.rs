use spice_core::{
    analysis::{
        TransientAnalysis, TransientStartup::UseInitialConditions as Uic, TransientStepCounts,
    },
    parser::parse_netlist,
};
use std::ops::ControlFlow::Continue;

#[test]
fn tiny_shunt_leakage_does_not_turn_roundoff_into_curvature() {
    for resistance in [1000., 10000.] {
        let deck = format!("Vin in 0 1\nR1 in out {resistance}\nC1 out 0 1u IC=1\nC2 in 0 1u IC=1");
        let circuit = parse_netlist(&deck).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let mut counts = TransientStepCounts::default();
        let mut worst = 0_f64;
        let analysis = TransientAnalysis::new(10e-3, 100e-9);
        let status = analysis
            .visit_window_with_counts(&circuit, 0., None, Uic, &mut counts, |p| {
                let shunt = 1e-12;
                let y = 1. / resistance + shunt;
                let expected = 1. + shunt / y * (-p.time * y / 1e-6).exp_m1();
                worst = worst.max((p.voltages[out] - expected).abs());
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(status, Continue(()));
        assert!(worst < 1e-10);
        assert!(counts.accepted < 2200);
    }
}

#[test]
fn underdamped_ring_completes_an_extended_decay() {
    for r in [50., 20., 10., 1.] {
        let deck = format!("Vin in 0 1\nR1 in mid {r}\nL1 mid out 1m\nC1 out 0 1n");
        let circuit = parse_netlist(&deck).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let mut counts = TransientStepCounts::default();
        let mut worst = 0_f64;
        let alpha = r / 2e-3;
        let omega = (1e12_f64 - alpha * alpha).sqrt();
        let analysis = TransientAnalysis::new(200e-6, 1e-6);
        let status = analysis.visit_window_with_counts(&circuit, 0., None, Uic, &mut counts, |p| {
            let (sin, cos) = (omega * p.time).sin_cos();
            let expected = 1. - (-alpha * p.time).exp() * (cos + alpha / omega * sin);
            worst = worst.max((p.voltages[out] - expected).abs());
            Ok(Continue(()))
        });
        assert_eq!(status.unwrap(), Continue(()));
        assert!(worst < 1e-4, "R={r}, error {worst} V, {counts:?}");
    }
}
