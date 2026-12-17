use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const GMIN: f64 = 1e-12;

#[test]
fn collector_ramp_moves_base_emitter_charge_only_in_forward_bias() {
    // Hold Vbe fixed. A ramp on the collector makes the forward stored
    // charge linear in time, so all three methods have an exact derivative.
    // The three sense branches distinguish the BE displacement current
    // from the concurrent Early modulation of collector current.
    let stop = 1e-6;
    let delta = 0.04;
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        for (u, saturation) in [(0.65_f64, 1e-15), (-0.02, 1e-6)] {
            let initial = u + 0.025;
            let circuit = parse_netlist(&format!(
                "VB b 0 {}\nVE e 0 0\nVC c 0 PWL(0 {} 1u {})\nQ1 c b e QT\n\
                 FB base 0 VB 1\nRB base 0 1k\nFC coll 0 VC 1\nRC coll 0 1k\n\
                 FE emit 0 VE 1\nRE emit 0 1k\n\
                 .MODEL QT {kind}(IS={saturation} BF=80 BR=5 VAF=5 VAR=8 TF=100n TR=0)\n",
                sign * u,
                sign * initial,
                sign * (initial + delta)
            ))
            .unwrap();
            let probes = ["base", "coll", "emit"].map(|n| circuit.get_node_index(n).unwrap() - 1);
            let forward = saturation * (u / VT).exp_m1();
            for method in [
                IntegrationMethod::BackwardEuler,
                IntegrationMethod::Trapezoidal,
                IntegrationMethod::Gear,
            ] {
                let step = stop / 100.;
                let mut analysis = TransientAnalysis::new(stop, step).with_method(method);
                analysis.timestep_controller.min_timestep = step;
                analysis.timestep_controller.max_timestep = step;
                let result = analysis
                    .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
                    .unwrap();
                assert_eq!(result.time_points.first(), Some(&0.));
                assert_eq!(result.time_points.last(), Some(&stop));
                for (&time, row) in result.time_points.iter().zip(&result.voltages) {
                    let vc = initial + delta * time / stop;
                    let v = u - vc;
                    let reverse = saturation * (v / VT).exp_m1();
                    let transport = (forward - reverse) * (1. - u / 8. - v / 5.);
                    // The time-zero operating point has no displacement current.
                    let dq = if time > 0. && u > 0. {
                        100e-9 * forward * delta / (5. * stop)
                    } else {
                        0.
                    };
                    let currents = [
                        forward / 80. + reverse / 5. + dq + GMIN * u,
                        transport - reverse / 5. + GMIN * vc,
                        -transport - forward / 80. - dq,
                    ];
                    for (node, current) in probes.into_iter().zip(currents) {
                        let expected = sign * current / (1e-3 + GMIN);
                        assert!(
                            (row[node] - expected).abs() < 1e-10,
                            "{kind} {method:?} u={u}, t={time:e}, column {node}: {} vs {expected}",
                            row[node]
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn prebiased_current_drive_supplies_the_change_in_both_junction_charges() {
    // Choose initial and final biases in forward-positive coordinates,
    // then solve backwards for the base current in the first Euler step.
    // Vbe and Vbc both move. TR and depletion charge stay independent of
    // the Early factor, as does TF for negative Vbe.
    let dt = 100e-9;
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        for (saturation, start, end) in [
            (1e-15, (0.60, 0.54), (0.635, 0.61)),
            (1e-6, (-0.03, -0.05), (-0.01, -0.06)),
            // Only the accepted charge at the end uses the Early factor.
            (1e-6, (-0.02, -0.04), (0.05, -0.03)),
        ] {
            let bias = |(u, v): (f64, f64)| {
                let forward = saturation * (u / VT).exp_m1();
                let reverse = saturation * (v / VT).exp_m1();
                let factor = if u > 0. { 1. - u / 8. - v / 5. } else { 1. };
                let ib = forward / 80. + reverse / 5. + GMIN * u;
                let q = 100e-9 * forward * factor + 300e-9 * reverse + 20e-12 * u + 10e-12 * v;
                (ib, q)
            };
            let (ib0, q0) = bias(start);
            let (ib1, q1) = bias(end);
            let circuit = parse_netlist(&format!(
                "IB 0 b PWL(0 {} 100n {})\nVC c 0 PWL(0 {} 100n {})\nQ1 c b 0 QT\n\
                 .MODEL QT {kind}(IS={saturation} BF=80 BR=5 VAF=5 VAR=8 TF=100n TR=300n \
                 CJE=20p CJC=10p MJE=0 MJC=0)\n",
                sign * ib0,
                sign * (ib1 + (q1 - q0) / dt),
                sign * (start.0 - start.1),
                sign * (end.0 - end.1)
            ))
            .unwrap();
            let b = circuit.get_node_index("b").unwrap() - 1;
            let mut analysis = TransientAnalysis::new(dt, dt);
            analysis.timestep_controller.min_timestep = dt;
            let result = analysis
                .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
                .unwrap();
            assert_eq!(result.time_points, [0., dt]);
            for (row, expected) in result.voltages.iter().zip([start.0, end.0]) {
                assert!(
                    (row[b] - sign * expected).abs() < 1e-8,
                    "{kind} expected Vb={}, got {}",
                    sign * expected,
                    row[b]
                );
            }
        }
    }
}
