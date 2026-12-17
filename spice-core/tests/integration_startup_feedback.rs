use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

// Each output obeys V(g) = 1 V + 1 kΩ * I(drive), with current positive
// into the driver. A reference to that current can be outside the path
// from g to ground, including in the control circuit of an ideal buffer.
const DRIVERS: [&str; 6] = [
    "Bdrive g 0 V={1+1k*I(Bdrive)}",
    "Bdrive g 0 V={V(ctrl)}\nBctrl ctrl 0 V={1+1k*I(Bdrive)}",
    "Edrive g 0 ctrl 0 1\nBctrl ctrl 0 V={1+1k*I(Edrive)}",
    "Edrive out 0 ctrl 0 1\nVsense out g 0\nBctrl ctrl 0 V={1-1k*I(Vsense)}",
    "Edrive g 0 ctrl 0 1\nFcopy 0 ctrl Edrive 1\nRctrl ctrl in 1k\nVin in 0 1",
    "Vin in 0 1\nHdrive g in Vmon 1k\nFcopy 0 ctrl Hdrive 1\nVmon ctrl 0 0",
];

fn check_charging(driver: &str, storage: &str, mode: &str) {
    let deck = format!("{driver}\n{storage}\n.TRAN 1n 250n 0 1n {mode}\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::Transient { result, .. } = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{deck}\n{error}"))
    else {
        panic!("expected a transient")
    };

    let gate = session.circuit().get_node_index("g").unwrap();
    assert_eq!(result.time_points.first(), Some(&0.));
    assert_eq!(result.time_points.last(), Some(&2.5e-7));
    for (time, actual) in result.node_voltage(gate) {
        // 1 nF charges through 1 kΩ. Allow for the first Euler step at dt/RC = .001.
        let expected = 1. - 0.75 * (-time / 1e-6).exp();
        let tolerance = if time == 0. { 1e-10 } else { 1e-6 };
        assert!(
            (actual - expected).abs() < tolerance,
            "{deck}\nV(g) at {time} s: {actual} vs {expected}"
        );
    }
}

#[test]
fn feedback_preserves_node_and_capacitor_initial_conditions() {
    for driver in DRIVERS {
        check_charging(driver, "C1 g 0 1n\n.IC V(g)=.25", "");
        check_charging(driver, "C1 0 g 1n IC=-.25\n.IC V(g)=.5", "UIC");
    }
}

#[test]
fn feedback_preserves_initial_charge_on_a_reverse_biased_junction() {
    for driver in DRIVERS {
        check_charging(
            driver,
            "D1 0 g DM\n.MODEL DM D(IS=1e-18 CJO=1n M=0)\n.IC V(g)=.25",
            "UIC",
        );
    }
}

#[test]
fn feedback_and_ideal_drives_can_coexist_at_startup() {
    // The clamp on fixed is redundant. The one on g is independent.
    let driver = "Edrive g 0 ctrl 0 1\nBctrl ctrl 0 V={1+1k*I(Edrive)}\n\
                  Vrail rail 0 1\nEfixed fixed 0 rail 0 2\nCfixed fixed 0 5p IC=2";
    check_charging(driver, "C1 g 0 1n\n.IC V(g)=.25 V(fixed)=2", "");
    check_charging(driver, "C1 g 0 1n IC=.25", "UIC");
}
