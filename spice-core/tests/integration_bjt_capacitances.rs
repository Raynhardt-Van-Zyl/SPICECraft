use spice_core::{
    analysis::{DCAnalysis, TransientAnalysis},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const METHODS: [IntegrationMethod; 3] = [
    IntegrationMethod::BackwardEuler,
    IntegrationMethod::Trapezoidal,
    IntegrationMethod::Gear,
];

#[test]
fn grounded_base_has_two_distinct_rc_ramp_responses() {
    let circuit = parse_netlist(
        "V1 in 0 PWL(0 0 1u 1 2.5u 1)\nRe in e 1k\nRc in c 2k\n\
         Q1 c 0 e 0 QN\n.MODEL QN NPN(IS=1e-15 CJE=1n CJC=250p MJE=0 MJC=0 TF=0 TR=0)\n",
    )
    .unwrap();
    // Both junctions are reverse biased. With the base grounded they act
    // as independent low-pass filters, apart from fA-scale leakage.
    let ramp = 1e-6;
    let step = ramp / 80.;
    let mut analysis = TransientAnalysis::new(2.5e-6, step);
    analysis.timestep_controller.min_timestep = step;
    analysis.timestep_controller.max_timestep = step;
    let trace = analysis.run(&circuit).unwrap();
    for (node, tau) in [("e", 1e3 * 1e-9), ("c", 2e3 * 250e-12)] {
        let index = circuit.get_node_index(node).unwrap();
        for (time, voltage) in trace.node_voltage(index) {
            // The finite ramp is a unit ramp minus its delayed copy.
            let response = |t: f64| (t + tau * (-t / tau).exp_m1()) / ramp;
            let expected = response(time) - response((time - ramp).max(0.));
            // Allow for the Euler startup step, at most h²/(2 τ T).
            assert!(
                (voltage - expected).abs() < 2e-4,
                "{node} at {time}: {voltage} vs {expected}"
            );
        }
    }
}

#[test]
fn tied_collector_and_emitter_add_their_capacitances_at_startup() {
    let circuit = parse_netlist(
        "V1 in 0 -1\nR1 in b 1k\nQ1 0 b 0 0 QN\n\
         .MODEL QN NPN(IS=1e-15 CJE=300p CJC=700p MJE=0 MJC=0 TF=0 TR=0)\n",
    )
    .unwrap();
    let b = circuit.get_node_index("b").unwrap() - 1;
    for method in METHODS {
        // All integrators start with backward Euler. At h = R(CJE+CJC)
        // the first voltage is halfway from the uncharged state to -1 V.
        let trace = TransientAnalysis::new(1e-6, 1e-6)
            .with_method(method)
            .run(&circuit)
            .unwrap();
        assert_eq!(trace.voltages[0][b], 0.);
        assert!((trace.voltages[1][b] + 0.5).abs() < 1e-8, "{method:?}");
    }
}

#[test]
fn biased_junctions_match_mirrored_external_capacitors_with_unequal_steps() {
    // Keep both circuits on one grid. Exchange which transistor owns the
    // intrinsic capacitors so NPN and PNP are each checked against a separate
    // pair of explicit components. Neither junction is ground referenced.
    let on = "CJE=150p CJC=25p";
    let off = "CJE=0 CJC=0";
    for (npn, pnp, external) in [(on, off, "p"), (off, on, "n")] {
        let circuit = parse_netlist(&format!(
            "* Complementary stages
             Vcc rail 0 2
             Vee neg 0 -2
             Vn dn 0 PWL(0 0.68 6u 0.68 6.27u 0.75 6.61u 0.75 7.05u 0.63)
             Vp dp 0 PWL(0 -0.68 6u -0.68 6.27u -0.75 6.61u -0.75 7.05u -0.63)
             Rbn dn bn 1k
             Rcn rail cn 1.5k
             Ren en 0 470
             Qn cn bn en 0 QN
             Rbp dp bp 1k
             Rcp neg cp 1.5k
             Rep ep 0 470
             Qp cp bp ep 0 QP
             Cbe b{external} e{external} 150p
             Cbc b{external} c{external} 25p
             .MODEL QN NPN(IS=1e-15 BF=100 BR=2 {npn} MJE=0 MJC=0 TF=0 TR=0)
             .MODEL QP PNP(IS=1e-15 BF=100 BR=2 {pnp} MJE=0 MJC=0 TF=0 TR=0)"
        ))
        .unwrap();
        let dc = DCAnalysis::new().run(&circuit).unwrap();
        let col = |node: &str| circuit.get_node_index(node).unwrap() - 1;
        assert!(dc[col("bn")] - dc[col("en")] > 0.6);
        assert!(dc[col("bn")] - dc[col("cn")] < -0.5);
        for method in METHODS {
            // Warm up from zero at the DC bias. Recording starts just before
            // the first ramp. Off-grid source corners shorten individual steps.
            let mut analysis = TransientAnalysis::new(7.6e-6, 50e-9).with_method(method);
            analysis.timestep_controller.min_timestep = 50e-9;
            analysis.timestep_controller.max_timestep = 50e-9;
            let trace = analysis.run_window(&circuit, 6e-6, None).unwrap();
            assert!(trace.time_points.windows(2).any(|t| t[1] - t[0] < 40e-9));
            for (n, p) in [("bn", "bp"), ("cn", "cp"), ("en", "ep")] {
                let initial = trace.voltages[0][col(n)];
                assert!(
                    (initial - dc[col(n)]).abs() < 1e-6,
                    "{method:?} {n}: {initial} vs {}",
                    dc[col(n)]
                );
                assert!(trace
                    .voltages
                    .iter()
                    .any(|v| (v[col(n)] - initial).abs() > 0.01));
                for (time, row) in trace.time_points.iter().zip(&trace.voltages) {
                    let error = row[col(n)] + row[col(p)];
                    assert!(
                        error.abs() < 1e-8,
                        "{method:?} {n} vs {p} at {time}: {error}"
                    );
                }
            }
        }
    }
}

#[test]
fn ac_and_pole_zero_use_the_same_parallel_capacitances_as_transient() {
    use spice_core::analysis::{ACAnalysis, PoleZeroAnalysis};
    let frequency = 1e6 / std::f64::consts::TAU;
    for (caps, loaded) in [
        ("", false),
        ("CJE=0 CJC=0", false),
        ("CJE=300p CJC=700p", true),
    ] {
        let circuit = parse_netlist(&format!(
            "V1 in 0 DC -0.1 AC 1\nR1 in out 1k\nQ1 0 out 0 QN\n\
             .MODEL QN NPN(IS=1e-15 {caps} MJE=0 MJC=0 TF=0 TR=0)\n"
        ))
        .unwrap();
        let ac = ACAnalysis::new(frequency, frequency, 1)
            .run(&circuit)
            .unwrap();
        let v = ac[0].voltages[circuit.get_node_index("out").unwrap() - 1];
        let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
        if loaded {
            assert!((v.re - 0.5).abs() < 1e-8 && (v.im + 0.5).abs() < 1e-8);
            assert_eq!(roots.pole_real.len(), 1);
            assert!((roots.pole_real[0] + 1e6).abs() < 0.01);
            assert_eq!(roots.pole_imag[0], 0.);
        } else {
            assert!((v.re - 1.).abs() < 1e-8 && v.im == 0.);
            assert!(roots.pole_real.is_empty());
        }
    }
}

#[test]
fn invalid_capacitances_and_legacy_leakage_factors_are_never_used_as_charge() {
    for (name, value) in [("CJE", "-1p"), ("CJC", "-10p"), ("C2", "1"), ("C4", "10")] {
        let deck = format!("Q1 c b 0 QN\n.MODEL QN NPN({name}={value})\n");
        let Err(error) = parse_netlist(&deck) else {
            panic!("unexpectedly accepted {deck}")
        };
        assert!(error.to_string().contains(name), "{error}");
    }
}
