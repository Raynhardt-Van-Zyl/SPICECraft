use spice_core::{
    analysis::TransientAnalysis,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
};

#[test]
fn constant_bias_has_no_charge_transient_at_either_polarity() {
    // Set the supply from a known junction voltage and the static current
    // through both the internal 100 ohms and external 330 ohms.
    for (vj, storage) in [
        (-0.6_f64, "CJO=1n"),
        (0.35, "TT=1u"),
        (0.35, "CJO=1n TT=1u"),
    ] {
        let current = 1e-9 * (vj / 0.025).exp_m1();
        let terminal = vj + 100. * current;
        let supply = terminal + 330. * current;
        for step in ["1n", "50n"] {
            let deck = format!(
                "V1 in 0 {supply}\nR1 in out 330\nD1 out 0 DM\n\
                 .MODEL DM D(IS=1n VT=25m N=1 RS=100 VJ=0.6 M=0.5 FC=0.5 {storage})\n\
                 .TRAN {step} 200n\n"
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let out = session.circuit().get_node_index("out").unwrap();
            let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected a transient");
            };
            assert_eq!(result.time_points.first(), Some(&0.0));
            assert_eq!(result.time_points.last(), Some(&200e-9));
            for (time, actual) in result.node_voltage(out) {
                // Allow the 1 pS shunt at the output and Newton tolerance.
                assert!(
                    (actual - terminal).abs() < 1e-8,
                    "{storage}, step {step}, t={time:e}: got {actual}, expected {terminal}"
                );
            }
        }
    }
}

#[test]
fn current_ramp_starts_from_the_equilibrium_diffusion_charge() {
    let deck = "I1 0 out PWL(0 1m 1u 0)\nD1 out 0 DM\n\
                .MODEL DM D(IS=1u VT=25m N=1 RS=100 TT=1u)\n.TRAN 1n 1u 0 1n\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let out = session.circuit().get_node_index("out").unwrap();
    // The explicit Rust API retains its uncharged initial state.
    let cold = TransientAnalysis::new(1e-9, 1e-9)
        .run(session.circuit())
        .unwrap();
    assert_eq!(cold.voltages[0][out - 1], 0.0);

    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient");
    };
    assert_eq!(result.time_points.last(), Some(&1e-6));
    for (time, actual) in result.node_voltage(out) {
        // x = t/TT. Solve Ij + dIj/dx = Idrive with Ij(0) = 1 mA.
        // The full drive current flows through Rs, including dQ/dt.
        let x = time / 1e-6;
        let drive = 1e-3 * (1. - x);
        let junction = 1e-3 * (2. - x - (-x).exp());
        let expected = 0.025 * (junction / 1e-6).ln_1p() + 100. * drive;
        // Bound the first backward Euler step and later trapezoidal error.
        assert!(
            (actual - expected).abs() < 1e-7,
            "t={time:e}: got {actual}, expected {expected}"
        );
    }
}

fn uic_trace(rs: f64, drive: &str, model: &str) -> Vec<(f64, f64)> {
    let deck = format!(
        "I1 0 out {drive}\nD1 out 0 DM\n\
         .MODEL DM D(VT=25m N=1 RS={rs} {model})\n.TRAN 1n 1u 0 1n UIC\n"
    );
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let out = session.circuit().get_node_index("out").unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient");
    };
    assert_eq!(result.time_points.first(), Some(&0.0));
    assert_eq!(result.time_points.last(), Some(&1e-6));
    result.node_voltage(out)
}

#[test]
fn uic_starts_diffusion_charge_at_zero_under_constant_forward_drive() {
    for rs in [0., 100.] {
        let trace = uic_trace(rs, "1m", "IS=1u TT=1u");
        assert!((trace[0].1 - rs * 1e-3).abs() < 1e-9);
        for (time, actual) in trace {
            // Ij + TT * dIj/dt = 1 mA with Ij(0) = 0, so the entire
            // drive current initially charges the junction behind Rs.
            let current = -1e-3 * (-time / 1e-6).exp_m1();
            let expected = 0.025 * (current / 1e-6).ln_1p() + rs * 1e-3;
            // A 1 ns first step gives up to 6.25 uV of Euler error.
            assert!(
                (actual - expected).abs() < 7e-6,
                "Rs={rs}, t={time:e}: got {actual}, expected {expected}"
            );
        }
    }
}

#[test]
fn uic_starts_depletion_charge_at_zero_under_constant_reverse_drive() {
    for rs in [0., 100.] {
        let trace = uic_trace(rs, "-500u", "IS=1e-30 CJO=1n VJ=0.6 M=1");
        assert!((trace[0].1 + rs * 500e-6).abs() < 1e-9);
        for (time, actual) in trace {
            // With negligible conduction and M=1, invert
            // Q = -CJO * VJ * ln(1 - Vj/VJ) = Idrive * t.
            let vj = -0.6 * (500e-6 * time / (1e-9 * 0.6)).exp_m1();
            let expected = vj - rs * 500e-6;
            assert!(
                (actual - expected).abs() < 1e-8,
                "Rs={rs}, t={time:e}: got {actual}, expected {expected}"
            );
        }
    }
}
