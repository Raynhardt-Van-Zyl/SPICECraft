use spice_core::{
    analysis::{measure::AnalysisKind, MeasureType, Measurement},
    SpicError,
};

#[test]
fn transient_operations_preserve_identifiers_and_normalize_differential_probes() {
    for operation in ["MAX", "MIN", "PP", "RMS", "AVG", "INTEG"] {
        let line = format!(
            "  .MeAsUrE \t TrAn Peak_2 {} v  (  X1.Out , Ref  ); comment AT=100n\r\n",
            operation.to_lowercase()
        );
        let measurement = Measurement::from_directive(&line).unwrap();
        assert_eq!(measurement.name, "Peak_2");
        assert_eq!(measurement.analysis_type, AnalysisKind::Tran);
        assert_eq!(measurement.expr, "V(X1.Out,Ref)");
        assert!(matches!(
            (operation, measurement.measure_type),
            ("MAX", MeasureType::Max)
                | ("MIN", MeasureType::Min)
                | ("PP", MeasureType::Pp)
                | ("RMS", MeasureType::Rms)
                | ("AVG", MeasureType::Avg)
                | ("INTEG", MeasureType::Integr)
        ));
    }
}

#[test]
fn find_at_parses_one_exactly_scaled_spice_literal() {
    for (operand, expected) in [
        ("at=0", 0.0),
        ("At = 9n", 9e-9),
        ("AT= +1.25e2us", 125e-6),
        ("at\t=.1m", 1e-4),
        ("AT=1e-325k", 1e-322),
    ] {
        let measurement = Measurement::from_directive(&format!(
            ".meas tran Vsample Find V( 0 , In )\t{operand} ; comment"
        ))
        .unwrap();
        assert_eq!(measurement.name, "Vsample");
        assert_eq!(measurement.analysis_type, AnalysisKind::Tran);
        assert_eq!(measurement.expr, "V(0,In)");
        let MeasureType::FindAt { expr, at } = measurement.measure_type else {
            panic!("expected FindAt");
        };
        assert_eq!(expr, measurement.expr);
        assert_eq!(at, expected);
    }
}

#[test]
fn ac_min_and_max_decode_single_and_differential_voltages() {
    let min = Measurement::from_directive(".MEAS AC floor min V(Out)").unwrap();
    assert_eq!(min.analysis_type, AnalysisKind::Ac);
    assert!(matches!(min.measure_type, MeasureType::Min));
    assert_eq!(min.expr, "V(Out)");
    let max = Measurement::from_directive(".measure ac peak MAX v(2, 0)").unwrap();
    assert_eq!(max.analysis_type, AnalysisKind::Ac);
    assert!(matches!(max.measure_type, MeasureType::Max));
    assert_eq!(max.expr, "V(2,0)");
}

fn rejects(line: &str) {
    let error = Measurement::from_directive(line).unwrap_err();
    assert!(
        matches!(&error, SpicError::Parse(msg) if msg.contains(".MEAS")),
        "{line}: {error}"
    );
}

#[test]
fn rejects_unsupported_analyses_operations_and_trailing_options() {
    for line in [
        "",
        "; only a comment",
        ".MEAS",
        "MEAS TRAN peak MAX V(out)",
        ".MEASURES TRAN peak MAX V(out)",
        ".MEAS DC peak MAX V(out)",
        ".MEAS TRAN MAX V(out)",
        ".MEAS TRAN x=1 MAX V(out)",
        ".MEAS TRAN x MAX",
        ".MEAS TRAN x SUM V(out)",
        ".MEAS TRAN x TRIG V(in) TARG V(out)",
        ".MEAS TRAN x RMS V(out) FROM=1n TO=3n",
        ".MEAS TRAN x MAX V(out) AT=1n",
        ".MEAS TRAN x MAX V(out) ; comment\n.MEAS AC y MAX V(out)",
        ".MEAS AC x PP V(out)",
        ".MEAS AC x FIND V(out) AT=1k",
        ".MEAS AC x MAX V(out) extra",
    ] {
        rejects(line);
    }
}

#[test]
fn rejects_malformed_or_unsupported_probes() {
    for probe in [
        "out",
        "v",
        "V()",
        "v( )",
        "v(,in)",
        "v(in,)",
        "v(in,ref,0)",
        "v(in ref)",
        "V(in",
        "V(in))",
        "V(V(in))",
        "V({in})",
        "V(in) + V(out)",
        "V(in) V(out)",
        "I(V1)",
        "VM(out)",
    ] {
        rejects(&format!(".MEASURE TRAN result AVG {probe}"));
    }
}

#[test]
fn rejects_nonliteral_invalid_or_extra_find_options() {
    for options in [
        "",
        "AT",
        "AT=",
        "AT 1",
        "AT==2",
        "AT=-1p",
        "AT=NaN",
        "AT=inf",
        "AT=1e-999",
        "AT=1e309",
        "AT=1e+",
        "AT=1n + 2n",
        "AT={tstop}",
        "AT=2ns AT=4ns",
        "AT=1 RISE=1",
        "WHEN V(a)=1",
    ] {
        rejects(&format!(".MEAS TRAN value FIND V(out) {options}"));
    }
    rejects(".MEAS TRAN value FIND V(out)AT=1n");
}
