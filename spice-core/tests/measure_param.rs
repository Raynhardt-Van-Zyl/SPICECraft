use nalgebra::DVector;
use num_complex::Complex64;
use spice_core::{
    analysis::{
        measure::AnalysisKind::{Ac, Dc, Tran},
        ACResult, DCSweepResult, MeasureEvaluator, MeasureType, Measurement, TransientResult,
    },
    expression::MAX_EXPRESSION_DEPTH,
    parser::parse_netlist,
    SpicError,
};

fn transient(peak: f64) -> TransientResult {
    TransientResult {
        time_points: vec![0., 1.],
        voltages: vec![DVector::from_element(1, 0.), DVector::from_element(1, peak)],
    }
}

#[test]
fn param_forms_preserve_name_and_analysis_and_accept_whitespace() {
    for (analysis, kind) in [("TRAN", Tran), ("dc", Dc), ("Ac", Ac)] {
        for clause in [
            "PARAM=2*3",
            "PARAM = 2 * 3",
            "param= '2 * 3'",
            "pArAm ={max(3, 2) * 2}",
        ] {
            let line = format!(".measure {analysis} MyResult {clause} ; ignored = option");
            let request = Measurement::from_directive(&line).unwrap();
            assert_eq!(request.name, "MyResult");
            assert_eq!(request.analysis_type, kind);
            assert!(matches!(request.measure_type, MeasureType::Param));
            let mut evaluator = MeasureEvaluator::new();
            evaluator.add_measurement(Measurement {
                analysis_type: Tran,
                ..request
            });
            assert_eq!(evaluator.evaluate_transient(&transient(1.))[0].value, 6.);
        }
    }
}

#[test]
fn malformed_or_live_expressions_fail_during_decoding() {
    for clause in [
        "PARAM",
        "PARAM 'a + b'",
        "PARAM =",
        "PARAM==3",
        "PARAM=''",
        "PARAM='a + b",
        "PARAM=a'",
        "PARAM='a' + 'b'",
        "PARAM={a + b",
        "PARAM=foo +",
        "PARAM=2 FROM=1",
        "PARAM='2' trailing",
        "PARAM=1e-999",
        "PARAM=V(out)",
        "PARAM=2 * I(V1)",
        "PARAM=TIME",
        "PARAM=TIME(0)",
    ] {
        let line = format!(".MEAS TRAN Bad {clause}");
        assert!(
            matches!(Measurement::from_directive(&line), Err(SpicError::Parse(e)) if e.contains("PARAM")),
            "{clause}"
        );
    }
    let line = format!(".MEAS DC x PARAM={}1", "-".repeat(MAX_EXPRESSION_DEPTH + 1));
    assert!(Measurement::from_directive(&line).is_err());
}

#[test]
fn typed_parameters_shadow_globals_locally_and_recompute_on_every_call() {
    let circuit = parse_netlist(".param Scale=3 Offset=500m\nV1 x 0 2").unwrap();
    let mut eval = MeasureEvaluator::new();
    eval.add_measurement(Measurement::new_param("Before", "scale", Tran));
    eval.add_measurement(Measurement::new_max("sCaLe", "x"));
    eval.add_measurement(Measurement::new_param("_Delta", "ScaLE - offset", Tran));
    eval.add_measurement(Measurement::new_param(
        "Power",
        "'_DELTA ^ 2 * before'",
        Tran,
    ));
    for peak in [4., 2.] {
        let results = eval
            .evaluate_transient_with_circuit(&circuit, &transient(peak))
            .unwrap();
        assert_eq!(results[0].value, 3.);
        assert_eq!(results[1].value, peak);
        assert_eq!(results[2].value, peak - 0.5);
        assert_eq!(results[3].value, 3. * (peak - 0.5).powi(2));
        assert!(matches!(results[3].measure_type, MeasureType::Param));
        assert_eq!(eval.get_result("Power"), Some(results[3].value));
        assert_eq!(eval.get_result("Offset"), None);
        assert_eq!(circuit.parameters()["SCALE"], 3.);
    }
    // The last result of a previous call must never satisfy a forward reference.
    eval.measurements.swap(2, 3);
    let error = eval
        .evaluate_transient_with_circuit(&circuit, &transient(5.))
        .unwrap_err();
    assert!(error.to_string().contains("_DELTA"), "{error}");
    assert!(eval.results.is_empty());
}

#[test]
fn dc_and_ac_share_request_names_but_never_each_others_results() {
    let circuit = parse_netlist("V1 x 0 0").unwrap();
    let mut eval = MeasureEvaluator::new();
    eval.add_measurement(Measurement::new_ac_max("Peak", "x"));
    eval.add_measurement(Measurement::new_param("Gain", "peak / 2", Ac));
    eval.add_measurement(Measurement::new_param("Gain", "3", Dc));
    let ac = [ACResult {
        frequency: 1.,
        omega: std::f64::consts::TAU,
        voltages: DVector::from_element(1, Complex64::new(3., 4.)),
        branch_currents: Default::default(),
    }];
    let dc = DCSweepResult {
        source_name: "V1".to_owned(),
        source_values: vec![1.],
        node_voltages: vec![DVector::from_element(1, 1.)],
    };
    assert_eq!(
        eval.evaluate_ac_with_circuit(&circuit, &ac).unwrap()[1].value,
        2.5
    );
    assert_eq!(
        eval.evaluate_dc_with_circuit(&circuit, &dc).unwrap()[0].value,
        3.
    );
    assert!(eval.get_result("Peak").is_none());
    eval.add_measurement(Measurement::new_param("Extra", "Gain + Peak", Dc));
    assert!(eval.evaluate_dc_with_circuit(&circuit, &dc).is_err());
    assert!(eval.results.is_empty());
}

#[test]
fn typed_failures_report_the_request_and_never_publish_a_partial_result() {
    let circuit = parse_netlist("V1 x 0 0").unwrap();
    for (name, formula, reason) in [
        ("Bad", "Bad + 1", "BAD"),
        ("Bad", "Missing", "MISSING"),
        ("Bad", "2 *", "expression"),
        ("Bad", "peak / 0", "finite"),
        ("Bad", "1e309", "finite"),
        ("Bad", "1e308 * peak", "finite"),
        ("Bad", "sqrt(-1)", "finite"),
        ("Bad", "V(x)", "circuit"),
        ("Bad", "time", "time"),
        ("pEaK", "1", "duplicate"),
    ] {
        let mut eval = MeasureEvaluator::new();
        eval.add_measurement(Measurement::new_max("Peak", "x"));
        eval.add_measurement(Measurement::new_param(name, formula, Tran));
        let err = eval
            .evaluate_transient_with_circuit(&circuit, &transient(4.))
            .unwrap_err();
        assert!(
            matches!(&err, SpicError::Analysis(message) if message.contains(name) && message.contains(reason)),
            "{formula}: {err}"
        );
        assert!(eval.results.is_empty());
    }
}
