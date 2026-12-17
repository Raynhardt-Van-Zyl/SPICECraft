use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    expression::{evaluate_with_params, parse_behavioral_expr, parse_parameter_value, EvalContext},
    parser::{parse_netlist_document, NetlistParser},
};

#[test]
fn scalar_paths_apply_the_scale_before_rounding() {
    // The compiler rounds the equivalent scientific decimal directly to f64.
    // Multiplying a rounded coefficient by a rounded power of ten can differ
    // by one ulp, or even overflow/underflow before applying the suffix.
    for (literal, expected) in [
        ("913u", 913e-6),
        ("3n", 3e-9),
        ("-913U", -913e-6),
        ("+9.13E2us", 913e-6),
        ("1MEG", 1e6),
        ("4mEgOhm", 4e6),
        (".5M", 0.5e-3),
        ("1e-330T", 1e-318),
        ("1e310m", 1e307),
    ] {
        let context = EvalContext::default();
        let grouped = format!("{{{literal}}}");
        assert_eq!(NetlistParser::parse_value(literal), expected, "{literal}");
        assert_eq!(parse_parameter_value(literal), Some(expected), "{literal}");
        assert_eq!(
            evaluate_with_params(&grouped, &context.params),
            Some(expected),
            "{literal}"
        );
        assert_eq!(
            parse_behavioral_expr(&grouped).unwrap().evaluate(&context),
            Some(expected),
            "{literal}"
        );

        let deck = format!(
            ".PARAM A={literal} B={grouped} C={{{literal}+0}}\nV1 in 0 {{A}}\nR1 in 0 {{B}}\n"
        );
        let document = parse_netlist_document(&deck).unwrap();
        for name in ["A", "B", "C"] {
            assert_eq!(
                document.parameters.scalars[name], expected,
                "{name}={literal}"
            );
        }
    }
}

#[test]
fn parameterized_dc_grid_keeps_its_on_grid_stop() {
    let deck = ".PARAM STEP=3n END={9n}\nV1 in 0 0\nR1 in 0 1k\n.DC V1 0 {END} {STEP}\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep");
    };
    assert_eq!(result.source_values, [0., 3e-9, 6e-9, 9e-9]);
}

#[test]
fn prepared_nominal_and_replayed_literals_match() {
    let deck = ".PARAM RVAL=913u\nV1 in 0 913u\nR1 in 0 {RVAL}\n.STEP PARAM RVAL 913u 915u 1u\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep");
    };
    assert_eq!(result.step_values, [913e-6, 914e-6, 915e-6]);
}
