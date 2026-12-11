use proptest::prelude::*;
use spice_core::parser::NetlistParser;

fn assert_close(actual: f64, expected: f64) {
    let tolerance = (expected.abs() * 1e-10).max(1e-18);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected:e}, got {actual:e}, tolerance {tolerance:e}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn spice_suffix_values_scale_numeric_prefix(
        magnitude in 1.0e-9f64..1.0e9f64,
        (suffix, multiplier) in prop::sample::select(vec![
            ("T", 1.0e12),
            ("G", 1.0e9),
            ("MEG", 1.0e6),
            ("K", 1.0e3),
            ("M", 1.0e-3),
            ("U", 1.0e-6),
            ("N", 1.0e-9),
            ("P", 1.0e-12),
            ("F", 1.0e-15),
        ]),
    ) {
        let source = format!("{magnitude:.12}{suffix}");
        assert_close(NetlistParser::parse_value(&source), magnitude * multiplier);
    }

    #[test]
    fn spice_suffix_values_are_case_insensitive(
        magnitude in 1.0e-9f64..1.0e9f64,
        (suffix, multiplier) in prop::sample::select(vec![
            ("t", 1.0e12),
            ("g", 1.0e9),
            ("meg", 1.0e6),
            ("k", 1.0e3),
            ("m", 1.0e-3),
            ("u", 1.0e-6),
            ("n", 1.0e-9),
            ("p", 1.0e-12),
            ("f", 1.0e-15),
        ]),
    ) {
        let source = format!("  {magnitude:.12}{suffix}  ");
        assert_close(NetlistParser::parse_value(&source), magnitude * multiplier);
    }

    #[test]
    fn plain_numeric_values_parse_without_suffix(value in -1.0e9f64..1.0e9f64) {
        let source = format!("{value:.12}");
        assert_close(NetlistParser::parse_value(&source), value);
    }
}
