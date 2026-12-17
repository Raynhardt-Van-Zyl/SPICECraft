use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const K_OVER_Q: f64 = 1.380649e-23 / 1.602176634e-19;
const VT: f64 = K_OVER_Q * 300.15;

fn trace(deck: &str) -> (SimulationSession, spice_core::analysis::TransientResult) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient");
    };
    (session, result)
}

#[test]
fn uncharged_forward_and_reverse_stages_have_time_constant_beta_times_transit_time() {
    // In the active direction Ib = I / beta + T * dI/dt. The opposite
    // junction is reverse biased throughout, with only fA-scale leakage.
    // Choose equal time constants and steady transport currents by driving
    // the reverse stage with ten times the base current.
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        for (pins, transit, beta) in [
            ("out b 0", "TF=10n TR=0", 100.),
            ("0 b out", "TF=0 TR=100n", 10.),
        ] {
            let (session, result) = trace(&format!(
                "IB 0 b {}\nVCC rail 0 {}\nRC rail out 1k\nQ1 {pins} QT\n\
                 .MODEL QT {kind}(IS=1e-15 BF=100 BR=10 {transit})\n.TRAN 1n 1u 0 1n UIC\n",
                sign * 100e-6 / beta,
                sign * 2.
            ));
            let b = session.circuit().get_node_index("b").unwrap() - 1;
            let out = session.circuit().get_node_index("out").unwrap() - 1;
            assert_eq!(result.time_points.first(), Some(&0.));
            assert_eq!(result.time_points.last(), Some(&1e-6));
            for (&time, row) in result.time_points.iter().zip(&result.voltages) {
                let current = -100e-6 * (-time / 1e-6).exp_m1();
                let base = sign * VT * (current / 1e-15).ln_1p();
                let loaded = sign * (2. - 1e3 * current);
                // At 1 ns Euler's relative current error is 0.05%, giving
                // 13 uV in Vb. Allow 0.3 uV at the load including GMIN.
                assert!(
                    (row[b] - base).abs() < 15e-6 && (row[out] - loaded).abs() < 3e-7,
                    "{kind} {transit} at {time:e}: Vb={} vs {base}, Vout={} vs {loaded}",
                    row[b],
                    row[out]
                );
            }
        }
    }
}

#[test]
fn prebiased_tied_junctions_follow_a_falling_base_current_at_temperature() {
    // With C and E tied, both transport currents equal I. Their base
    // currents add to 0.75 I, and stored charge is (TF + TR) I. Thus
    // the time constant is 1 us. Start at equilibrium, ramp for one
    // time constant, then observe the decay after the off-grid corner.
    let vt = K_OVER_Q * 358.15;
    let nominal = K_OVER_Q * 303.15;
    let saturation = 1e-15 * (2.7 * (vt / nominal).ln() + 1.05 * (1. / nominal - 1. / vt)).exp();
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        let drive = sign * 75e-6;
        let (session, result) = trace(&format!(
            ".TEMP 85\nIB 0 b PWL(0 {drive} 157.3n {drive} 1157.3n 0)\nQ1 0 b 0 QT\n\
             .MODEL QT {kind}(IS=1e-15 BF=4 BR=2 TF=250n TR=500n TNOM=30 XTI=2.7 EG=1.05)\n\
             .TRAN 2.3n 1.4u 0 2.3n\n"
        ));
        let b = session.circuit().get_node_index("b").unwrap();
        assert_eq!(result.time_points.last(), Some(&1.4e-6));
        assert!(result.time_points.windows(2).any(|t| t[1] - t[0] < 2e-9));
        for (time, actual) in result.node_voltage(b) {
            let x = (time - 157.3e-9) / 1e-6;
            let fraction = if x <= 0. {
                1.
            } else if x < 1. {
                2. - x - (-x).exp()
            } else {
                (1. - (-1_f64).exp()) * (1. - x).exp()
            };
            let expected = sign * vt * (100e-6 * fraction / saturation).ln_1p();
            assert!(
                (actual - expected).abs() < 3e-7,
                "{kind} at {time:e}: got {actual}, expected {expected}"
            );
        }
    }
}

#[test]
fn first_step_supplies_both_depletion_and_diffusion_charge() {
    // Choose a target junction voltage and solve backwards for the
    // constant current needed to reach it in one backward Euler step.
    let dt = 300e-9;
    let voltage = 0.5;
    let transport = 1e-12 * (voltage / VT).exp_m1();
    let diffusion = (20e-9 + 45e-9) * transport;
    let depletion = 2. * 200e-12 * 0.8 * (1. - (1. - voltage / 0.8).sqrt()) + 100e-12 * voltage;
    let current = (1. / 20. + 1. / 5.) * transport + (diffusion + depletion) / dt;
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        let circuit = parse_netlist(&format!(
            "IB 0 b {}\nQ1 0 b 0 QT\n\
             .MODEL QT {kind}(IS=1e-12 BF=20 BR=5 TF=20n TR=45n \
             CJE=200p VJE=0.8 MJE=0.5 FC=0.8 CJC=100p MJC=0)\n",
            sign * current
        ))
        .unwrap();
        let b = circuit.get_node_index("b").unwrap() - 1;
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            let result = TransientAnalysis::new(dt, dt)
                .with_method(method)
                .run_window_with_startup(&circuit, 0., None, TransientStartup::UseInitialConditions)
                .unwrap();
            assert_eq!(result.time_points, [0., dt]);
            let actual = result.voltages[1][b];
            assert!(
                (actual - sign * voltage).abs() < 1e-8,
                "{kind} {method:?} at {dt:e}: got {actual}"
            );
        }
    }
}
