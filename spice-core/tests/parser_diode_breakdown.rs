use spice_core::{
    circuit::{elements::Diode, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document, assemble_document_with_source_fallback},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist_strict},
};

fn diode(circuit: &Circuit) -> &Diode {
    circuit
        .elements()
        .iter()
        .find_map(|d| d.as_any().downcast_ref::<Diode>())
        .unwrap()
}

#[test]
fn absent_bv_disables_breakdown_and_bv_alone_inherits_n() {
    for (fields, bv) in [("N=1.2", None), ("N=1.2 bV=4.7", Some(4.7))] {
        let circuit = parse_netlist(&format!("D1 0 x M\n.MODEL M D({fields})")).unwrap();
        let d = diode(&circuit);
        assert_eq!((d.bv, d.ibv, d.nbv, d.n), (bv, 1e-3, None, 1.2));
    }
}

#[test]
fn nested_diode_retains_grouped_values_without_source_text() {
    let deck = "X1 n load\n.SUBCKT load p\nD1 0 p dz\n.ENDS\n\
                .MODEL Dz DIODE(bv=6 BV={2 * nominal} ibv='nominal * 1m'\n\
                + n=1.4 nBv={nominal / 2})\n.PARAM nominal=2.5";
    let prepared = parse_prepared_netlist_strict(deck, "nested.cir")
        .unwrap()
        .without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let d = diode(session.circuit());
    assert_eq!(d.name, "X1.D1");
    assert_eq!(
        (d.bv, d.ibv, d.nbv, d.n),
        (Some(5.), 2.5e-3, Some(1.25), 1.4)
    );
}

#[test]
fn typed_edits_override_valid_text_and_reject_invalid_values_before_fallback() {
    let mut doc = parse_netlist_document("D1 0 x M\n.MODEL M D(IS=1e-14)").unwrap();
    let params = &mut doc.models[0].parameters;
    params.insert("Bv".into(), 6.);
    params.insert("ibv".into(), 1e-4);
    params.insert("NBV".into(), 1.1);
    let assembled = assemble_document(&doc).unwrap();
    let d = diode(&assembled.circuit);
    assert_eq!((d.bv, d.ibv, d.nbv), (Some(6.), 1e-4, Some(1.1)));
    for field in ["Bv", "ibv", "NBV"] {
        for invalid in [-1., 0., f64::NAN, f64::INFINITY] {
            let mut edited = doc.clone();
            edited.models[0].parameters.insert(field.into(), invalid);
            let error = assemble_document_with_source_fallback(&edited)
                .err()
                .unwrap()
                .to_string();
            assert!(
                error.contains(&field.to_uppercase()) && error.contains("D1"),
                "{error}"
            );
        }
    }
    doc.models[0].parameters.insert("BV".into(), 5.);
    assert!(assemble_document(&doc).is_err());
    doc.models[0].parameters.remove("BV");
    doc.models[0].parameters.remove("Bv");
    assert!(assemble_document_with_source_fallback(&doc).is_err());
}

#[test]
fn both_import_modes_require_physical_parameters_at_the_selected_temperature() {
    let deck = |fields: &str, temp| format!(".TEMP {temp}\nD1 0 n DM\n.MODEL DM D({fields})");
    for fields in [
        "IBV=1m",
        "NBV=1",
        "BV=0",
        "BV=5 IBV=-1",
        "BV=5 NBV=0",
        "BV=5 IS=0",
        "BV=5 NBV=1e999",
        "BV=.01",
        "BV=1 NBV=2",
    ] {
        let input = deck(fields, 27);
        assert!(parse_netlist(&input).is_err(), "{fields}");
        assert!(
            SimulationSession::from_netlist_strict(&input, "bad.cir").is_err(),
            "{fields}"
        );
    }
    // A tiny IBV keeps the onset at BV. With constant IS the boundary
    // 3*N*VT crosses 80 mV between these two operating temperatures.
    let fields = "IS=1p BV=.08 IBV=1f EG=0 XTI=0";
    parse_netlist(&deck(fields, 27)).unwrap();
    assert!(parse_netlist(&deck(fields, 85)).is_err());
    // Compatibility mode ignores unknown numeric fields. Strict mode refuses them.
    let input = deck("BV=5 TCV=1m", 27);
    assert_eq!(diode(&parse_netlist(&input).unwrap()).bv, Some(5.));
    assert!(parse_prepared_netlist_strict(&input, "tcv.cir").is_err());
}

fn study(fields: &str, grid: &str) -> SimulationSession {
    let deck = format!(
        ".PARAM k=2\nI1 0 out 2m\nD1 0 out DM\n\
        .MODEL DM DIODE(IS=1e-14 VT=.025 RS=10 {fields})\n.STEP PARAM k LIST {grid}"
    );
    let prepared = parse_prepared_netlist_strict(&deck, "sweep.cir")
        .unwrap()
        .without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

fn nominal(session: &mut SimulationSession) -> f64 {
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected operating point")
    };
    voltages[0]
}

#[test]
fn each_coefficient_replays_in_order_including_n_as_the_default_nbv() {
    fn check(fields: &str, coefficients: impl Fn(f64) -> (f64, f64, f64)) {
        let mut session = study(fields, "3 1 2 3");
        let reference = nominal(&mut session);
        for workers in [1, 3] {
            session.set_sweep_workers(workers).unwrap();
            let RunOutput::ParameterSweep { result, .. } =
                session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected parameter sweep")
            };
            assert_eq!(result.step_values, [3., 1., 2., 3.]);
            for (row, k) in result.node_voltages.iter().zip(result.step_values) {
                let (bv, ibv, nbv) = coefficients(k);
                // With IS=10 fA, the knee correction and 1 pS shunt
                // shift the inverse-exponential estimate by less than 1 nV.
                let expected = bv + nbv * 0.025 * (2e-3 / ibv).ln() + 2e-3 * 10.;
                assert!(
                    (row[0] - expected).abs() < 1e-8,
                    "{fields} at {k}: {} vs {expected}",
                    row[0]
                );
            }
            assert_eq!(nominal(&mut session), reference);
        }
    }
    check("BV={4 + k} IBV=1m NBV=1.25", |k| (4. + k, 1e-3, 1.25));
    check("BV=5 IBV={k * .25m} NBV=1.25", |k| (5., 0.25e-3 * k, 1.25));
    check("BV=5 IBV=1m NBV={k / 2}", |k| (5., 1e-3, k / 2.));
    check("BV=5 N={k / 2}", |k| (5., 1e-3, k / 2.));
}

#[test]
fn invalid_late_trials_leave_the_nominal_session_reusable() {
    for (fields, token) in [
        ("BV={2 * k}", "BV"),
        ("BV=5 IBV={k * 1m}", "IBV"),
        ("BV=5 NBV={k}", "NBV"),
        ("BV=5 IBV={1m / k}", "IBV"),
    ] {
        let mut session = study(fields, "2 1 0");
        let reference = nominal(&mut session);
        session.set_sweep_workers(3).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains(token) && error.contains("DM"), "{error}");
        assert_eq!(nominal(&mut session), reference);
    }
}
