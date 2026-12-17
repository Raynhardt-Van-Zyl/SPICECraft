use spice_core::{
    analysis::{
        measure::{AnalysisKind, Edge, WindowStatistic},
        MeasureType, Measurement,
    },
    SpicError,
};

#[test]
fn statistics_preserve_identifiers_and_normalize_differential_probes() {
    for (analysis, kind) in [
        ("TrAn", AnalysisKind::Tran),
        ("Dc", AnalysisKind::Dc),
        ("aC", AnalysisKind::Ac),
    ] {
        for operation in ["MAX", "MIN", "PP", "RMS", "AVG", "INTEG"] {
            let line = format!(
                "  .MeAsUrE \t {analysis} Peak_2 {} v  (  X1.Out , Ref  ); comment AT=100n\r\n",
                operation.to_lowercase()
            );
            let measurement = Measurement::from_directive(&line).unwrap();
            assert_eq!(measurement.name, "Peak_2");
            assert_eq!(measurement.analysis_type, kind);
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
}

#[test]
fn sweep_statistics_keep_signed_dc_windows_and_increasing_ac_frequencies() {
    for (operation, expected) in [
        ("MAX", WindowStatistic::Max),
        ("MIN", WindowStatistic::Min),
        ("PP", WindowStatistic::PeakToPeak),
        ("RMS", WindowStatistic::Rms),
        ("AVG", WindowStatistic::Average),
        ("INTEG", WindowStatistic::Integral),
    ] {
        for (analysis, options, start, end) in [
            ("DC", "FROM=-2m TO=-7m", Some(-0.002), Some(-0.007)),
            ("DC", "TO=0 FROM=-1", Some(-1.), Some(0.)),
            ("DC", "FROM=-5", Some(-5.), None),
            ("DC", "TO=-3", None, Some(-3.)),
            ("AC", "tO=2MegHz FrOm = 1kHz", Some(1e3), Some(2e6)),
            ("AC", "FROM=0", Some(0.), None),
            ("AC", "TO=2MegHz", None, Some(2e6)),
        ] {
            let line = format!(".MEAS {analysis} x {operation} V(Out) {options}");
            let MeasureType::Window {
                statistic,
                from,
                to,
            } = Measurement::from_directive(&line).unwrap().measure_type
            else {
                panic!("expected a window for {line}");
            };
            assert_eq!((statistic, from, to), (expected, start, end), "{line}");
        }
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

#[test]
fn ac_projections_apply_to_both_find_and_crossing_probes() {
    for function in ["v", "Vm", "vDb", "vr", "Vi", "vP"] {
        let line = format!(".measure AC x FIND {function} ( X.Out , Ref ) AT = 0");
        let request = Measurement::from_directive(&line).unwrap();
        let expected = format!("{}(X.Out,Ref)", function.to_ascii_uppercase());
        assert_eq!(request.expr, expected);
        assert!(
            matches!(request.measure_type, MeasureType::FindAt { expr, at: 0. } if expr == expected)
        );

        let line = format!(".meas ac y FIND vP(Out) when {function}(X.Out, Ref) = -3 fall=LAST");
        let request = Measurement::from_directive(&line).unwrap();
        assert_eq!(request.expr, "VP(Out)");
        let MeasureType::When { condition, find } = request.measure_type else {
            panic!("expected a FIND WHEN");
        };
        assert_eq!(find.as_deref(), Some("VP(Out)"));
        assert_eq!(condition.probe, expected);
        assert_eq!(condition.threshold, -3.);
        assert!(matches!(condition.edge, Edge::Falling));
        assert_eq!(condition.count, None);
        assert_eq!(condition.delay, None);
    }
}

#[test]
fn ac_current_projections_preserve_branch_names_and_accept_mixed_crossings() {
    for function in ["i", "Im", "iDb", "ir", "Ii", "iP"] {
        let line = format!(".measure AC y FIND {function} ( X1.Vsense ) WHEN vr(out)=0");
        let request = Measurement::from_directive(&line).unwrap();
        let expected = format!("{}(X1.Vsense)", function.to_ascii_uppercase());
        assert_eq!(request.expr, expected);
        assert!(
            matches!(request.measure_type, MeasureType::When { condition, find }
            if condition.probe == "VR(out)" && find == Some(expected))
        );
    }
}

#[test]
fn find_at_and_when_decode_signed_dc_values_and_ac_frequencies() {
    for (analysis, at, expected, probe) in [
        ("DC", "-1.5m", -1.5e-3, "V(Out)"),
        ("AC", "3.25kHz", 3250., "VR(Out)"),
    ] {
        let line = format!(".MEASURE {analysis} x find {probe} at={at}");
        let request = Measurement::from_directive(&line).unwrap();
        assert!(
            matches!(request.measure_type, MeasureType::FindAt { expr, at } if expr == probe && at == expected)
        );
        for (prefix, expected_find) in [("", None), ("FIND V(Y) ", Some("V(Y)"))] {
            let line = format!(".MEAS {analysis} x {prefix}WHEN {probe}=-3m RISE=2");
            let request = Measurement::from_directive(&line).unwrap();
            let MeasureType::When { condition, find } = request.measure_type else {
                panic!("expected a crossing for {line}");
            };
            assert_eq!(find.as_deref(), expected_find);
            assert_eq!(condition.probe, probe);
            assert_eq!(condition.threshold, -3e-3);
            assert!(matches!(condition.edge, Edge::Rising));
            assert_eq!(condition.count, Some(2));
        }
    }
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
        ".MEAS NOISE peak MAX V(out)",
        ".MEAS TRAN MAX V(out)",
        ".MEAS TRAN x=1 MAX V(out)",
        ".MEAS TRAN x MAX",
        ".MEAS TRAN x SUM V(out)",
        ".MEAS TRAN x TRIG V(in) TARG V(out)",
        ".MEAS TRAN x RMS V(out) FROM=3n TO=1n",
        ".MEAS TRAN x MAX V(out) AT=1n",
        ".MEAS TRAN x MAX V(out) ; comment\n.MEAS AC y MAX V(out)",
        ".MEAS AC x PP V(out) FROM=2k TO=1k",
        ".MEAS AC x FIND V(out) AT=-1k",
        ".MEAS AC x MAX V(out) extra",
    ] {
        rejects(line);
    }
}

#[test]
fn sweeps_reject_invalid_windows_and_transient_timing_options() {
    for analysis in ["AC", "DC"] {
        for query in [
            "TRIG AT=0 TARG AT=1",
            "TRIG V(a) RISE=1 TARG V(b) RISE=1",
            "WHEN V(a)=2 TD=0",
            "FIND V(out) WHEN V(in)=1 RISE=1 TD=1n",
            "MAX V(a) FROM=1 TO=1",
            "PP V(a) TO=1 TO=2",
            "RMS V(a) FROM=1e999",
            "INTEG V(a) TO={end}",
            "FIND V(a) AT=1e-999",
        ] {
            rejects(&format!(".MEAS {analysis} x {query}"));
        }
    }
    for query in [
        "MIN V(a) FROM=-1",
        "AVG V(a) TO=-1",
        "WHEN VDB(,a)=-3",
        "FIND VP(a) WHEN VI(a,,b)=1",
        "MAX V DB(a)",
        "MAX VMAG(a)",
        "MAX VDB(V(a))",
        "MAX I()",
        "MAX I(Va,Vb)",
        "MAX IR(Va Vb)",
        "MAX IM(I(V1))",
        "MAX I({Vs})",
        "FIND V(a) WHEN IP(V1))=0",
        "MAX Idbx(V1)",
    ] {
        rejects(&format!(".MEAS AC x {query}"));
    }
    for analysis in ["DC", "TRAN"] {
        for function in ["VM", "VDB", "VR", "VI", "VP"] {
            rejects(&format!(".MEAS {analysis} x MAX {function}(a)"));
            rejects(&format!(
                ".MEAS {analysis} x FIND V(a) WHEN {function}(b)=2"
            ));
        }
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
        "I(V1,V2)",
        "IM(V1)",
        "I()",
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
        "WHEN V(a)=",
    ] {
        rejects(&format!(".MEAS TRAN value FIND V(out) {options}"));
    }
    rejects(".MEAS TRAN value FIND V(out)AT=1n");
}
