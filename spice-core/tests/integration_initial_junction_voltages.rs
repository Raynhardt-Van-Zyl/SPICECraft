use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

fn initial_response(deck: &str) -> Vec<(f64, f64)> {
    let mut session =
        SimulationSession::from_netlist(&format!("{deck}\n.TRAN 1n 1u 0 1n UIC\n")).unwrap();
    let out = session.circuit().get_node_index("out").unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient output");
    };
    assert_eq!(result.time_points.first(), Some(&0.0));
    assert_eq!(result.time_points.last(), Some(&1e-6));
    result.node_voltage(out)
}

#[test]
fn node_difference_sets_diffusion_charge_behind_the_series_resistor() {
    // The node card describes the junction's stored charge. The actual
    // cathode bias and the full terminal current then set the anode voltage.
    let vj = 0.025 * 4001_f64.ln();
    let deck = format!(
        "V1 cathode 0 1\nI1 cathode out 1m\nD1 out cathode DM\n\
         .MODEL DM D(IS=1u VT=25m N=1 RS=100 TT=1u)\n\
         .IC V(out)={} V(cathode)=0.2",
        vj + 0.2
    );
    let samples = initial_response(&deck);
    assert!((samples[0].1 - (1.1 + vj)).abs() < 1e-9);
    for (time, actual) in samples {
        // Ij + TT*dIj/dt = 1 mA starting from Ij = 4 mA.
        let current = 1e-3 + 3e-3 * (-time / 1e-6).exp();
        let expected = 1.1 + 0.025 * (current / 1e-6).ln_1p();
        assert!(
            (actual - expected).abs() < 2e-8,
            "{time}: {actual} vs {expected}"
        );
    }
}

#[test]
fn transistor_storage_uses_the_physical_terminals_for_both_polarities() {
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        let deck = format!(
            "V1 supply 0 {}\nR1 out 0 100k\nQ1 supply out 0 QMOD\n\
             .MODEL QMOD {kind}(IS=1e-16 CJE=10p MJE=0)\n.IC V(out)={}",
            2. * sign,
            -0.2 * sign
        );
        for (time, actual) in initial_response(&deck) {
            let expected = -sign * 0.2 * (-time / 1e-6).exp();
            assert!(
                (actual - expected).abs() < 2e-7,
                "{kind} {time}: {actual} vs {expected}"
            );
        }
    }
    for (kind, sign) in [("NJF", 1.), ("PJF", -1.)] {
        let deck = format!(
            "V1 supply 0 {}\nR1 out 0 100k\nJ1 supply out 0 JMOD\n\
             .MODEL JMOD {kind}(IS=1e-16 CGS=10p PB=.8)\n.IC V(out)={}",
            2. * sign,
            -0.2 * sign
        );
        // For a graded junction u = sqrt(1 - V/PB), du/dx=(1-u²)/2.
        // Here u starts above one, with x measured in R*CGS.
        let offset = (1.25_f64.sqrt().recip()).atanh();
        for (time, actual) in initial_response(&deck) {
            let u = (offset + time / 2e-6).tanh().recip();
            let expected = sign * 0.8 * (1. - u * u);
            assert!(
                (actual - expected).abs() < 2e-7,
                "{kind} {time}: {actual} vs {expected}"
            );
        }
    }
}
