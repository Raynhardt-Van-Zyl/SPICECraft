//! A 100 fs switched pole with a default 2 ps minimum integration step.
use spice_core::{
    analysis::TransientStepCounts,
    engine::{AnalysisRequest, SimulationSession},
};
use std::ops::ControlFlow::Continue;

const EDGE: f64 = 105e-9;
const GMIN: f64 = 1e-12;

fn check_edge(closing: bool) {
    // Both ramps cross the threshold at 105 ns. On opening, use a 1 Ω load
    // to discharge the capacitor as quickly as the 1 Ω switch charged it.
    let (ramp, threshold, load) = if closing {
        ("0 0 200n 1", 0.525, 1e5)
    } else {
        ("0 1 200n 0", 0.475, 1.)
    };
    let deck = format!(
        "Vs vdd 0 1\nVg g 0 PWL({ramp})\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT={threshold})\n\
         R1 out 0 {load}\nC1 out 0 100f\n.tran 2n 105.01n\n"
    );
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let [gate, out] = ["g", "out"].map(|name| session.circuit().get_node_index(name).unwrap() - 1);

    let conductance = |closed| if closed { 1. } else { 1e-12 };
    let shunt = 1. / load + GMIN;
    let steady = |g: f64| g / (g + shunt);
    let initial = steady(conductance(!closing));
    let final_v = steady(conductance(closing));
    let tau = 100e-15 / (conductance(closing) + shunt);

    // Exercise the same session setting as --tran-min-step, then remove
    // the override. Check every sample against its own physical time.
    for floor in [Some(1e-15), None] {
        session.set_transient_min_step(floor).unwrap();
        let mut counts = TransientStepCounts::default();
        let mut previous = initial;
        let mut last_time = -1.;
        let mut peak = 0_f64;
        let mut reversal = 0_f64;
        let mut resolved_pole = false;
        let flow = session
            .visit_transient_with_counts(request.clone(), &mut counts, |sample| {
                let t = sample.time;
                assert!(t > last_time);
                last_time = t;
                let v = sample.voltages[out];
                let elapsed = (t - EDGE).max(0.) / tau;
                let exact = final_v + (initial - final_v) * (-elapsed).exp();
                resolved_pole |= (0.5..=2.).contains(&elapsed);
                peak = peak.max((v - exact).abs());
                reversal = reversal.max(if closing { previous - v } else { v - previous });
                previous = v;

                // Current into the positive supply terminal has opposite
                // sign to the switch current and the rail's 1 pS shunt.
                let g = conductance(sample.voltages[gate] > threshold);
                let balance = sample.branch_currents["vs"] + g * (1. - v) + GMIN;
                assert!(balance.abs() < 1e-12, "{t} s, imbalance {balance} A");
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(flow, Continue(()));
        assert_eq!(last_time, 105.01e-9);
        let case = format!("closing={closing}, floor={floor:?}, {counts:?}");
        // Include the first conducting or isolating step in the error bound.
        assert!(peak < 3e-4, "{case}, peak error {peak} V");
        assert!(resolved_pole, "{case}, no samples near one time constant");
        assert!(reversal < 1e-6, "{case}, reversal {reversal} V");
        assert!(
            (previous - final_v).abs() < 1e-6,
            "{case}, final {previous} V"
        );
        // Count retries too. Both ramps normally take under 1,600 attempts.
        assert!(counts.attempted < 3000, "{case}");
    }
}

#[test]
fn charging_through_a_closing_switch_tracks_the_fast_pole() {
    check_edge(true);
}

#[test]
fn discharging_after_opening_a_switch_tracks_the_fast_pole() {
    check_edge(false);
}
