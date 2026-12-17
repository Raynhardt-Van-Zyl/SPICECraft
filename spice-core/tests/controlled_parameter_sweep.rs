use spice_core::{
    engine::{AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};

fn prepared_session(deck: &str) -> SimulationSession {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    assert!(prepared.document().source_text.is_empty());
    SimulationSession::from_prepared(prepared).unwrap()
}

fn close(actual: f64, expected: f64) {
    // Allow for the 1 pS shunt on each node with a 1 kΩ load.
    assert!(
        (actual - expected).abs() < 1e-8 * expected.abs().max(1.),
        "got {actual}, expected {expected}"
    );
}

fn nominal_output(session: &mut SimulationSession) -> f64 {
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected nominal operating point")
    };
    voltages[out]
}

#[test]
fn each_source_operand_alone_can_bind_a_signed_sweep_target() {
    // Every expression contains the same signed factor 1 - 2*trim.
    // Vdrive supplies its 1 kΩ load, so I(Vdrive) is -2 mA. F sinks
    // a multiple of this current, while H sets its output voltage directly.
    for (source, scale) in [
        ("Vpos out 0 {-(2 * trim - 1)}", 1.),
        ("Vrev 0 out dC {-(2 * trim - 1)}", -1.),
        ("Ifeed 0 out {-(2 * trim - 1) * 1m}", 1.),
        ("Isink out 0 DC {-(2 * trim - 1) * 1m}", -1.),
        ("Eout out 0 in 0 {-(2 * trim - 1)}", 2.),
        ("Gout out 0 in 0 {-(2 * trim - 1) * 1m}", -2.),
        ("Fout out 0 vDRIVE {-(2 * trim - 1)}", 2.),
        ("Hout out 0 vDRIVE {-(2 * trim - 1) * 1k}", -2.),
    ] {
        let mut session = prepared_session(&format!(
            ".PARAM trim=.75\n{source} ; signed scale\nRout out 0 1k\n\
             Vdrive in 0 DC 2\nRin in 0 1k\n.STEP PARAM tRiM -0.5 1.5 .5\n.OP\n"
        ));
        let RunOutput::ParameterSweep { nodes, result, .. } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a sweep for {source}")
        };
        let out = nodes.iter().position(|n| n == "out").unwrap();
        assert_eq!(result.step_values, [-0.5, 0., 0.5, 1., 1.5]);
        assert_eq!(result.node_voltages.len(), 5);
        for (row, trim) in result.node_voltages.iter().zip(result.step_values) {
            assert_eq!(row.len(), nodes.len());
            close(row[out], scale * (1. - 2. * trim));
        }
        close(nominal_output(&mut session), -0.5 * scale);
    }
}

#[test]
fn derived_parameters_update_gains_and_forward_referenced_voltage_branches() {
    // All references to the swept root are indirect. F and H refer forward
    // to E and H by name. The two G control terminals both change with root.
    let deck = ".PARAM root=.875\n.PARAM pair={2 * root} gain={pair - 1}\n\
        .PARAM trans={-gain * 1k}\n\
        Fcopy f 0 hDrV {gain + 1}\nRf f 0 1k\n\
        Hcopy out 0 HDRV {trans + 500}\nRout out 0 1k\n\
        Ftap tap 0 EDRV {gain - 1}\nRtap tap 0 1k\n\
        Hdrv h 0 eDrv {trans}\nRh h 0 1k\n\
        Gload g 0 e vin {gain * 1m}\nRg g 0 1k\n\
        Edrv e 0 vin 0 {gain}\nRe e 0 1k\n\
        Vin vin 0 DC {gain + .5}\n.STEP PARAM ROOT 1.5 -.5 -.5\n";
    for mut session in [
        SimulationSession::from_netlist(deck).unwrap(),
        prepared_session(deck),
    ] {
        let RunOutput::ParameterSweep { nodes, result, .. } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a derived parameter sweep")
        };
        assert_eq!(result.step_values, [1.5, 1., 0.5, 0., -0.5]);
        assert_eq!(result.node_voltages.len(), 5);
        let load = 1e-3 + 1e-12;
        for (row, root) in result.node_voltages.iter().zip(result.step_values) {
            let gain = 2. * root - 1.;
            let trans = -gain * 1e3;
            let vin = gain + 0.5;
            let e = gain * vin;
            let h = -load * e * trans;
            for (name, expected) in [
                ("vin", vin),
                ("e", e),
                ("g", -(e - vin) * gain * 1e-3 / load),
                ("h", h),
                ("tap", e * (gain - 1.)),
                ("f", h * (gain + 1.)),
                ("out", -load * h * (trans + 500.)),
            ] {
                let index = nodes.iter().position(|node| node == name).unwrap();
                close(row[index], expected);
            }
        }
        // Nominal gain 0.75 drives E at 0.9375 V, then H at 0.703125 V.
        close(nominal_output(&mut session), 0.703125 * 0.25);
    }
}

#[test]
fn missing_or_non_voltage_sense_branches_fail_even_for_zero_gain() {
    for name in ["Fbad", "Hbad"] {
        for control in ["Vmissing", "Emissing", "Hmissing", "Rin", "Idrive"] {
            let deck = format!(
                ".PARAM gain=1\nIdrive 0 in 1m\nRin in 0 1k\n{name} out 0 {control} {{gain}}\n\
                 Rout out 0 1k\n.STEP PARAM gain 0 0 1\n"
            );
            let mut session = prepared_session(&deck);
            let error = session
                .run(AnalysisRequest::Infer)
                .unwrap_err()
                .to_string()
                .to_ascii_lowercase();
            assert!(
                error.contains("branch")
                    && error.contains(&name.to_ascii_lowercase())
                    && error.contains(&control.to_ascii_lowercase()),
                "{error}"
            );
        }
    }
}

fn first_two_trials() -> AnalysisRequest {
    AnalysisRequest::ParameterSweep {
        sweep: ParameterSweepKind::Parameter {
            target: "trim".into(),
        },
        start: 1.,
        stop: 2.,
        points: 2,
    }
}

#[test]
fn nonfinite_final_operand_reports_its_source_and_preserves_the_nominal_bias() {
    // Each row produces 1/(3 - trim) volts regardless of the source type.
    for source in [
        "Vbad out 0 DC {1 / (3 - trim)}",
        "Ibad 0 out {1m / (3 - trim)}",
        "Ebad out 0 in 0 {1 / (3 - trim)}",
        "Gbad 0 out in 0 {1m / (3 - trim)}",
        "Fbad out 0 Vdrive {1 / (3 - trim)}",
        "Hbad out 0 Vdrive {-1k / (3 - trim)}",
    ] {
        let mut session = prepared_session(&format!(
            ".PARAM trim=.5\nVdrive in 0 1\nRin in 0 1k\n{source}\nRout out 0 1k\n\
             .STEP PARAM trim 1 3 1\n"
        ));
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let RunOutput::ParameterSweep { result, .. } = session.run(first_two_trials()).unwrap()
        else {
            panic!("expected the first two trials for {source}")
        };
        close(result.node_voltages[0][out], 0.5);
        close(result.node_voltages[1][out], 1.);
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(
            error.contains(source.split_whitespace().next().unwrap()),
            "{source}: {error}"
        );
        close(nominal_output(&mut session), 0.4);
    }
}

#[test]
fn a_singular_feedback_trial_does_not_leave_its_gain_in_the_session() {
    // V(out) = gain * (V(out) - 1) has no solution at unit gain.
    let mut session = prepared_session(
        ".PARAM gain=.25\nVref ref 0 1\nEfb out 0 out ref {gain}\nRout out 0 1k\n\
         .STEP PARAM gain -.5 1 .5\n",
    );
    close(nominal_output(&mut session), -1. / 3.);
    let error = session.run(AnalysisRequest::Infer).unwrap_err();
    assert!(matches!(error, SpicError::SingularMatrix), "{error}");
    close(nominal_output(&mut session), -1. / 3.);
}
