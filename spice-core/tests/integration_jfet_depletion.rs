use spice_core::{
    analysis::{ACAnalysis, PoleZeroAnalysis, TransientAnalysis},
    parser::parse_netlist,
    solver::IntegrationMethod,
};
use std::f64::consts::TAU;

const POLARITIES: [(&str, f64); 2] = [("NJF", 1.), ("PJF", -1.)];

fn check_ac((kind, sign): (&str, f64), params: &str, (gs, cs): (f64, f64), (gd, cd): (f64, f64)) {
    let frequency = 1e6;
    for (instance, scale) in [("", 1.), ("2", 2.), ("M=3", 3.), ("AREA=0.5 M=3", 1.5)] {
        let circuit = parse_netlist(&format!(
            "Vg g 0 DC 0 AC 2\nVs s 0 DC {} AC 1\nVd d 0 DC {} AC 4\n\
             J1 d g s device {instance}\n\
             .MODEL device {kind}(IS=0 CGS=200p CGD=500p {params})\n",
            -sign * gs,
            -sign * gd
        ))
        .unwrap();
        let result = ACAnalysis::new(frequency, frequency, 1)
            .run(&circuit)
            .unwrap();
        // Clamped terminal voltages give purely real channel current.
        // AC Vgs = +1 V and Vgd = -2 V. Check all three branch currents.
        let qs = 200e-12 * scale * cs;
        let qd = -2. * 500e-12 * scale * cd;
        for (source, expected) in [("vs", qs), ("vd", qd), ("vg", -qs - qd)] {
            let measured = result[0].branch_currents[source].im / (TAU * frequency);
            assert!(
                (measured - expected).abs() < 1e-18,
                "{kind} {instance} at Vgs={gs} Vgd={gd}: {source} {measured} vs {expected} C"
            );
        }
    }
}

#[test]
fn ac_capacitances_follow_physical_gate_junctions_when_the_channel_reverses() {
    // Each pair gives forward-positive bias and the ratio C(V)/C(0).
    // At FC*PB the square-root law continues along its tangent.
    let sqrt2 = 2_f64.sqrt();
    let cases = [
        ("", (0., 1.), (0.5, sqrt2)),
        ("", (-1.25, 2. / 3.), (0.75, 1.25 * sqrt2)),
        ("PB=0.8 FC=0.4375", (-1., 2. / 3.), (0.8, 2.)),
    ];
    for device in POLARITIES {
        for (params, low, high) in cases {
            check_ac(device, params, low, high);
            check_ac(device, params, high, low);
        }
    }
}

#[test]
fn tied_drain_and_source_give_one_bias_dependent_gate_pole() {
    for (kind, sign) in POLARITIES {
        for (bias, ratio) in [(-3., 0.5), (0.75, 1.25 * 2_f64.sqrt())] {
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {} AC 1\nRg in out 2k\nJ1 0 out 0 device\n\
                 .MODEL device {kind}(IS=0 CGS=200p CGD=500p)\n",
                sign * bias
            ))
            .unwrap();
            // Both junctions are in parallel. The 1 pS shunt slightly
            // reduces the DC bias and shifts the pole.
            let omega = 1. / (2e3 * 700e-12 * ratio);
            let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
            assert_eq!(roots.pole_real.len(), 1);
            assert!((roots.pole_real[0] / omega + 1.).abs() < 1e-8);
            assert_eq!(roots.pole_imag, [0.]);
            assert!(roots.zero_real.is_empty());
            let frequency = omega / TAU;
            let ac = ACAnalysis::new(frequency, frequency, 1)
                .run(&circuit)
                .unwrap();
            let gain = ac[0].voltages[circuit.get_node_index("out").unwrap() - 1];
            assert!((gain.re - 0.5).abs() < 1e-8 && (gain.im + 0.5).abs() < 1e-8);
        }
    }
}

// Invert the integrated C(V) for PB=0.8 and FC=7/16. The independent
// variable q is charge divided by zero-bias capacitance, in volts.
fn junction_voltage(q: f64) -> f64 {
    if q <= 0.4 {
        // q = 2 PB (1 - sqrt(1 - V / PB)).
        q - q * q / 3.2
    } else {
        // The knee is at 0.35 V. Above it the integral of the tangent
        // is q = 0.4 + 4/3 (V - 0.35) + 20/27 (V - 0.35)^2.
        let excess = q - 0.4;
        0.35 + 2. * excess / (4. / 3. + (16. / 9. + 80. / 27. * excess).sqrt())
    }
}

#[test]
fn constant_terminal_currents_charge_each_junction_through_the_forward_cutoff() {
    // With the gate grounded, IS=0 and VTO above both gate biases,
    // neither the gate diodes nor the channel carry conduction current.
    // AREA*M = 1.5 gives 300 pF and 750 pF. Opposite current drives
    // then impose Q/C(0) = ±1.3 V/us * time on the two junctions.
    for (kind, sign) in POLARITIES {
        for direction in [1., -1.] {
            let circuit = parse_netlist(&format!(
                "Is s 0 {}\nId d 0 {}\nJ1 d 0 s device 0.5 M=3\n\
                 .MODEL device {kind}(VTO=2 IS=0 CGS=200p CGD=500p PB=0.8 FC=0.4375)\n",
                sign * direction * 390e-6,
                -sign * direction * 975e-6
            ))
            .unwrap();
            let s = circuit.get_node_index("s").unwrap() - 1;
            let d = circuit.get_node_index("d").unwrap() - 1;
            for method in [
                IntegrationMethod::BackwardEuler,
                IntegrationMethod::Trapezoidal,
                IntegrationMethod::Gear,
            ] {
                let mut analysis = TransientAnalysis::new(1e-6, 70e-9).with_method(method);
                analysis.timestep_controller.min_timestep = 70e-9;
                analysis.timestep_controller.max_timestep = 70e-9;
                let result = analysis.run(&circuit).unwrap();
                assert_eq!(result.time_points.last(), Some(&1e-6));
                for (time, voltages) in result.time_points.iter().zip(&result.voltages) {
                    let q = direction * 1.3e6 * time;
                    for (node, charge) in [(s, q), (d, -q)] {
                        let expected = -sign * junction_voltage(charge);
                        // Allow the simulator's 1 pS shunt at each node.
                        assert!(
                            (voltages[node] - expected).abs() < 2e-8,
                            "{kind} {method:?} Q/C0={charge} at {time} s: {} vs {expected} V",
                            voltages[node]
                        );
                    }
                }
            }
        }
    }
}
