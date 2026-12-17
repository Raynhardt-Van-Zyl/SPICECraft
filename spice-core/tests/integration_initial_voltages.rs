use spice_core::{
    analysis::{TransientAnalysis, TransientResult},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
};

fn transient(session: &mut SimulationSession) -> TransientResult {
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient")
    };
    assert_eq!(result.time_points.first(), Some(&0.));
    assert_eq!(result.time_points.last(), Some(&1e-3));
    assert_eq!(result.num_nodes(), session.circuit().node_count() - 1);
    result
}

fn column(session: &SimulationSession, node: &str) -> usize {
    session.circuit().get_node_index(node).unwrap() - 1
}

// All RC and L/R time constants below are 1 ms. A 1 µs maximum step
// limits the startup Euler error to 2.5 µV for a 5 V swing.
fn check_response(
    session: &SimulationSession,
    trace: &TransientResult,
    node: &str,
    initial: f64,
    settled: f64,
) {
    let index = column(session, node);
    for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
        let expected = settled + (initial - settled) * (-time / 1e-3).exp();
        assert!(
            (row[index] - expected).abs() < 4e-6,
            "V({node}) at {time} s, got {}, expected {expected}",
            row[index]
        );
    }
}

#[test]
fn initial_bias_pins_only_the_named_node_and_releases_it_after_time_zero() {
    let deck = "V1 src 0 5\nR1 src mid 1k\nR2 mid out 1k\nC1 out 0 500n IC=-4\n\
                .IC V(out)=-1 V(0)=0\n.ic v(OUT)=2\n.TRAN 1u 1m 0 1u\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let result = transient(&mut session);
    // The last node assignment wins. The midpoint is determined by KCL.
    check_response(&session, &result, "out", 2., 5.);
    check_response(&session, &result, "mid", 3.5, 5.);

    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected an operating point")
    };
    for node in ["out", "mid"] {
        assert!((voltages[column(&session, node)] - 5.).abs() < 1e-7);
    }
    // Neither the bias trial nor the subsequent DC solve consumes the IC.
    let repeated = transient(&mut session);
    check_response(&session, &repeated, "out", 2., 5.);
}

#[test]
fn dc_operating_point_and_legacy_zero_start_ignore_initial_voltages() {
    let deck = "V1 src 0 4\nR1 src out 1k\nC1 out 0 1u\n.IC V(out)=2\n.OP\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point")
    };
    assert!((voltages[column(&session, "out")] - 4.).abs() < 1e-7);
    let mut analysis = TransientAnalysis::new(1e-3, 1e-6);
    analysis.timestep_controller.max_timestep = 1e-6;
    let result = analysis.run(session.circuit()).unwrap();
    assert!(result.voltages[0].iter().all(|v| *v == 0.));
    check_response(&session, &result, "out", 0., 4.);
}

#[test]
fn a_pinned_inductor_terminal_sets_the_initial_dc_current() {
    let deck = "V1 src 0 4\nR1 src a 100\nL1 a b 200m IC=-10m\nR2 b 0 100\n\
                .IC V(a)=3\n.TRAN 1u 1m 0 1u\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let trace = transient(&mut session);
    // The shorted winding starts at 3 V on both ends and carries 30 mA
    // through R2. After release the series current settles at 20 mA.
    let a = column(&session, "a");
    assert!((trace.voltages[0][a] - 3.).abs() < 1e-8);
    check_response(&session, &trace, "b", 3., 2.);
    let b = column(&session, "b");
    for row in &trace.voltages[1..] {
        assert!((row[a] + row[b] - 4.).abs() < 1e-7);
    }
}

#[test]
fn uic_forms_a_floating_capacitor_voltage_from_the_terminal_difference() {
    for terminals in ["a b", "b a"] {
        let deck = format!(
            "Ra a 0 250\nRb b 0 750\nC1 {terminals} 1u\n\
             .IC V(a)=3 V(b)=-1\n.TRAN 1u 1m 0 1u UIC\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let trace = transient(&mut session);
        // Only Va - Vb = 4 V is imposed. KCL requires Va/250 + Vb/750 = 0.
        check_response(&session, &trace, "a", 1., 0.);
        check_response(&session, &trace, "b", -3., 0.);
    }
}

#[test]
fn uic_treats_an_unassigned_terminal_as_zero_even_when_a_source_drives_it() {
    for (mode, extra, initial) in [("", "", 3.), ("UIC", "", 5.), ("UIC", "V(ref)=2", 3.)] {
        let deck = format!(
            "Vref ref 0 2\nR1 out 0 1k\nC1 ref out 1u\n\
             .IC V(out)=3 {extra}\n.TRAN 1u 1m 0 1u {mode}\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let trace = transient(&mut session);
        // UIC without V(ref) gives V(ref,out) = 0 - 3. The supply then
        // imposes V(ref) = 2 V, so the actual output starts at 5 V.
        check_response(&session, &trace, "out", initial, 0.);
    }
}

#[test]
fn uic_honors_explicit_device_values_including_zero_and_defaults_inductor_current() {
    let deck = "V1 src 0 3\nR1 src a 1k\nC1 a 0 1u IC=0\nR2 src b 1k\nC2 0 b 1u IC=1\n\
                R3 src c 100\nL1 c 0 100m IC=10m\nR4 src d 100\nL2 0 d 100m\n\
                .IC V(a)=2 V(b)=2 V(c)=1 V(d)=-1\n.TRAN 1u 1m 0 1u UIC\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let trace = transient(&mut session);
    check_response(&session, &trace, "a", 0., 3.);
    check_response(&session, &trace, "b", -1., 3.);
    check_response(&session, &trace, "c", 2., 0.);
    check_response(&session, &trace, "d", 3., 0.);
}

#[test]
fn initial_voltage_and_ideal_source_constraints_must_agree() {
    for (mode, directive) in [("", ".IC"), ("UIC", ".TRAN UIC")] {
        let deck = format!("V1 out 0 2\nC1 out 0 1u\n.IC V(out)=2\n.TRAN 1u 1m 0 1u {mode}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let trace = transient(&mut session);
        check_response(&session, &trace, "out", 2., 2.);
        let mut conflict =
            SimulationSession::from_netlist(&deck.replace("V(out)=2", "V(out)=3")).unwrap();
        let error = conflict.run(AnalysisRequest::Infer).unwrap_err();
        assert!(
            matches!(&error, spice_core::SpicError::Analysis(reason) if reason.contains(directive)),
            "{error}"
        );
        let RunOutput::OperatingPoint { voltages, .. } =
            conflict.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected an operating point after the failed transient")
        };
        assert!((voltages[0] - 2.).abs() < 1e-8);
    }
}

#[test]
fn initial_voltage_cards_reject_unknown_nodes_and_nonzero_ground() {
    for (assignment, node) in [("V(missing)=2", "missing"), ("V(0)=-1", "0")] {
        let deck = format!("R1 out 0 1k\nC1 out 0 1u\n.IC {assignment}\n.TRAN 1u 1m\n");
        let message = SimulationSession::from_netlist(&deck)
            .and_then(|mut session| session.run(AnalysisRequest::Infer))
            .unwrap_err()
            .to_string();
        assert!(
            message.contains(".IC") && message.contains(node),
            "{message}"
        );
    }
}

#[test]
fn replacing_initial_voltages_is_atomic_and_clearing_removes_every_assignment() {
    let mut circuit = spice_core::circuit::Circuit::new("initial voltages");
    let out = circuit.get_or_create_node("Out");
    let tap = circuit.get_or_create_node("Tap");
    circuit.get_or_create_node("A");
    circuit.get_or_create_node("a");
    circuit
        .set_initial_voltages(&[("out".into(), -1.), ("OUT".into(), 2.)])
        .unwrap();
    for (invalid, value) in [
        ("missing", 3.),
        ("A", 3.),
        ("0", -3.),
        ("Out", f64::NAN),
        ("Tap", f64::INFINITY),
    ] {
        assert!(circuit
            .set_initial_voltages(&[("tap".into(), 1.), (invalid.into(), value)])
            .is_err());
        assert_eq!(circuit.initial_voltage(out), Some(2.));
        assert_eq!(circuit.initial_voltage(tap), None);
    }
    circuit.set_initial_voltages(&[("tap".into(), 0.)]).unwrap();
    assert_eq!(circuit.initial_voltage(out), None);
    assert_eq!(circuit.initial_voltage(tap), Some(0.));
    circuit.set_initial_voltages(&[]).unwrap();
    assert_eq!(circuit.initial_voltage(tap), None);
}
