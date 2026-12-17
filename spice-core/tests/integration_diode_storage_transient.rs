use spice_core::{analysis::TransientAnalysis, parser::parse_netlist, solver::IntegrationMethod};

const METHODS: [IntegrationMethod; 3] = [
    IntegrationMethod::BackwardEuler,
    IntegrationMethod::Trapezoidal,
    IntegrationMethod::Gear,
];

fn analysis(method: IntegrationMethod, stop: f64, step: f64) -> TransientAnalysis {
    let mut run = TransientAnalysis::new(stop, step).with_method(method);
    run.timestep_controller.min_timestep = step;
    run.timestep_controller.max_timestep = step;
    run
}

#[test]
fn opposite_constant_currents_invert_logarithmic_depletion_charge() {
    // Both positive current sources drive the same model, with one diode
    // reversed. The tiny IS makes conduction negligible even past VJ.
    let circuit = parse_netlist(
        "Ifwd 0 a 1.2m\nIrev 0 b 1.2m\nDf a 0 DM\nDr 0 b DM\n\
         .MODEL DM D(IS=1e-30 CJO=1n VJ=0.6 FC=0.25 M=1 TT=0 RS=125)\n",
    )
    .unwrap();
    let a = circuit.get_node_index("a").unwrap() - 1;
    let b = circuit.get_node_index("b").unwrap() - 1;
    let knee = -0.6 * 0.75_f64.ln();
    for method in METHODS {
        let result = analysis(method, 1e-6, 40e-9).run(&circuit).unwrap();
        assert_eq!(result.time_points.last(), Some(&1e-6));
        for (time, v) in result.time_points.iter().zip(&result.voltages).skip(1) {
            for (node, sign) in [(a, 1.), (b, -1.)] {
                // q = Q/CJO. Below the knee q = -VJ ln(1 - V/VJ).
                // Above it C continues along the tangent at FC*VJ, so
                // q - knee is quadratic in the excess junction voltage.
                let q = sign * 1.2e6 * time;
                let junction = if q <= knee {
                    -0.6 * (-q / 0.6).exp_m1()
                } else {
                    0.15 + 0.45 * ((1. + 2. * (q - knee) / 0.6).sqrt() - 1.)
                };
                let expected = sign * junction + 125. * 1.2e-3;
                // The reverse branch reaches several volts. Allow for
                // integrated leakage through the simulator's 1 pS shunts.
                assert!(
                    (v[node] - expected).abs() < 1e-7,
                    "{method:?} q={q} at {time} s: {} vs {expected} V",
                    v[node]
                );
            }
        }
    }
}

#[test]
fn ideal_current_edges_step_only_the_series_resistor_voltage() {
    // The diode is the only reactive element. A pulse shorter than the
    // initial step should deposit 200 pC without charging before its edge.
    let circuit = parse_netlist(
        "I1 0 d PULSE(0 1m 100u 0 0 200n 0)\nD1 d 0 DM\n\
         .MODEL DM D(IS=1e-25 CJO=1n M=0 TT=0 RS=100)\n",
    )
    .unwrap();
    let d = circuit.get_node_index("d").unwrap() - 1;
    for method in METHODS {
        let result = TransientAnalysis::new(101e-6, 5e-6)
            .with_method(method)
            .run(&circuit)
            .unwrap();
        for (time, before, after) in [(100e-6, 0., 0.1), (100.2e-6, 0.3, 0.2)] {
            let i = result
                .time_points
                .iter()
                .position(|t| (t - time).abs() < 1e-18)
                .unwrap();
            for (sample, expected) in [(i - 1, before), (i, after)] {
                let actual = result.voltages[sample][d];
                // Each finite edge step contributes up to 0.2 µV.
                assert!(
                    (actual - expected).abs() < 5e-7,
                    "{method:?} at {} s: {actual} vs {expected} V",
                    result.time_points[sample]
                );
            }
        }
    }
}

#[test]
fn diffusion_charge_tracks_an_independent_rc_during_current_reversal() {
    // With CJO=0, Q = TT*Ij and I = Ij + TT*dIj/dt. The current through
    // Rref satisfies exactly the same equation when Rref*Cref = TT.
    let drive = "PWL(0 0 0.3u 1m 1.8u 1m 2.1u -0.5m 2.7u -0.5m)";
    let circuit = parse_netlist(&format!(
        "Id 0 d {drive}\nD1 d 0 DM\n\
         .MODEL DM D(IS=10u VT=25m N=1.5 RS=0 TT=1u CJO=0)\n\
         Iref 0 ref {drive}\nRref ref 0 1k\nCref ref 0 1n\n"
    ))
    .unwrap();
    let d = circuit.get_node_index("d").unwrap() - 1;
    let reference = circuit.get_node_index("ref").unwrap() - 1;
    for method in METHODS {
        let result = analysis(method, 2.7e-6, 40e-9).run(&circuit).unwrap();
        for (time, v) in result.time_points.iter().zip(&result.voltages) {
            let expected = 1.5 * 25e-3 * (v[reference] / (1e3 * 10e-6)).ln_1p();
            assert!(
                (v[d] - expected).abs() < 1e-8,
                "{method:?} at {time} s: {} vs {expected} V",
                v[d]
            );
        }
        // Forward diffusion charge persists after 0.6 us of reverse drive.
        assert!(result.voltages.last().unwrap()[d] > 0.05);
    }
}

#[test]
fn startup_current_supplies_both_storage_terms_at_the_intrinsic_voltage() {
    // Choose a junction voltage below FC*VJ where the two charge terms
    // are nearly equal. All three methods use backward Euler at startup.
    let dt = 100e-9;
    let vj: f64 = 0.15;
    let conduction = 1e-6 * (vj / 0.025).exp_m1();
    let depletion = 2. * 500e-12 * 0.6 * (1. - (1. - vj / 0.6).sqrt());
    let diffusion = 200e-9 * conduction;
    let drive = conduction + (depletion + diffusion) / dt;
    let circuit = parse_netlist(&format!(
        "I1 0 a {drive}\nD1 a 0 DM\n\
         .MODEL DM D(IS=1u VT=25m N=1 CJO=500p VJ=0.6 FC=0.5 M=0.5 TT=200n RS=100)\n"
    ))
    .unwrap();
    let a = circuit.get_node_index("a").unwrap() - 1;
    let expected = vj + 100. * drive;
    for method in METHODS {
        let result = analysis(method, dt, dt).run(&circuit).unwrap();
        let actual = result.voltages[1][a];
        assert!(
            (actual - expected).abs() < 1e-8,
            "{method:?}: {actual} vs {expected} V"
        );
    }
}

#[test]
fn internal_series_resistance_matches_external_resistor_with_both_storage_terms() {
    // Keep the two branches on the same grid. Both diode terminals move
    // and off-grid PWL corners force unequal accepted steps.
    let model = "IS=100p N=1.3 CJO=220p VJ=0.8 FC=0.4 M=0.4 TT=180n";
    let circuit = parse_netlist(&format!(
        "Vin in 0 PWL(0 0 0.43u 1.25 1.12u 1.25 1.5u -0.45 2u -0.45 2.43u 1.15 3u 1.15)\n\
         Vk k 0 PWL(0 0 1.01u 0.15 2.2u -0.1 3u 0)\n\
         Ra in a 330\nDa a k internal\n.MODEL internal D({model} RS=100)\n\
         Rb in b 330\nRs b j 100\nDb j k external\n.MODEL external D({model} RS=0)\n"
    ))
    .unwrap();
    let index = |name| circuit.get_node_index(name).unwrap() - 1;
    let [input, a, b, j, k] = ["in", "a", "b", "j", "k"].map(index);
    for method in METHODS {
        let result = analysis(method, 3e-6, 40e-9).run(&circuit).unwrap();
        assert!(result.time_points.windows(2).any(|t| t[1] - t[0] < 30e-9));
        let mut recovered = false;
        for (time, v) in result.time_points.iter().zip(&result.voltages) {
            let current = (v[input] - v[a]) / 330.;
            let junction = v[a] - current * 100. - v[k];
            assert!(
                (v[a] - v[b]).abs() < 1e-8 && (junction - (v[j] - v[k])).abs() < 1e-8,
                "{method:?} at {time} s: {} vs {} V, junction {junction} vs {} V",
                v[a],
                v[b],
                v[j] - v[k]
            );
            recovered |= current < -0.2e-3 && junction > 0.3;
        }
        assert!(recovered, "{method:?} missed the reverse recovery interval");
    }
}
