use super::*;
use crate::expression::{parse_behavioral_checked, parse_behavioral_expr};

fn table(name: &str, values: &[f64]) -> Table {
    Table::new(name, values).unwrap_or_else(|(index, reason)| panic!("{index}: {reason}"))
}

fn refusal(name: &str, values: &[f64]) -> (usize, String) {
    Table::new(name, values)
        .err()
        .expect("the table must be refused")
}

#[test]
fn a_table_is_straight_between_points_and_constant_outside() {
    let table = table("TABLE", &[-1.0, 4.0, 1.0, 0.0, 2.0, 10.0]);
    for (x, value, slope) in [
        (-5.0, 4.0, 0.0),
        (-1.0, 4.0, -2.0),
        (0.0, 2.0, -2.0),
        (1.0, 0.0, 10.0),
        (1.5, 5.0, 10.0),
        (2.0, 10.0, 0.0),
        (9.0, 10.0, 0.0),
        (f64::INFINITY, 10.0, 0.0),
        (f64::NEG_INFINITY, 4.0, 0.0),
    ] {
        assert_eq!(table.at(x), (value, slope), "{x}");
    }
    assert!(table.at(f64::NAN).0.is_nan());
}

#[test]
fn pwl_goes_on_with_the_outer_slopes() {
    let table = table("pwl", &[0.0, 0.0, 1.0, 10.0, 2.0, 12.0]);
    for (x, value, slope) in [
        (-1.0, -10.0, 10.0),
        (0.0, 0.0, 10.0),
        (1.0, 10.0, 2.0),
        (2.0, 12.0, 2.0),
        (3.0, 14.0, 2.0),
    ] {
        assert_eq!(table.at(x), (value, slope), "{x}");
    }
}

#[test]
fn the_last_value_counts_at_and_after_a_jump() {
    let table = table("TABLE", &[0.0, 1.0, 0.0, 2.0, 1.0, 3.0, 1.0, 7.0, 1.0, 5.0]);
    let below = 1.0_f64.next_down();
    assert_eq!(table.at(-1e-300), (1.0, 0.0));
    assert_eq!(table.at(0.0), (2.0, 1.0));
    assert!((table.at(below).0 - 3.0).abs() < 1e-15);
    assert_eq!(table.at(1.0), (5.0, 0.0));
    let jumps = |x| table.jumps(x).collect::<Vec<_>>();
    assert_eq!(jumps(-1.0), [false; 3]);
    assert_eq!(jumps(0.5), [true, false, false]);
    assert_eq!(jumps(1.0), [true; 3]);
}

#[test]
fn a_fault_names_the_value() {
    for (values, index, reason) in [
        (
            &[0.0, 1.0, 2.0][..],
            2,
            "the table has 3 values, write pairs",
        ),
        (&[], 0, "the table needs at least two points"),
        (&[0.0, 1.0], 1, "the table needs at least two points"),
        (
            &[0.0, 1.0, 2.0, 0.0, 1.0, 5.0],
            4,
            "the table input 1e0 comes after 2e0, sort the points",
        ),
        (
            &[0.0, -1e308, 1.0, 1e308],
            2,
            "the table has no finite slope between 0e0 and 1e0",
        ),
        (
            &[-1e308, 0.0, 1e308, 1.0],
            2,
            "the table has no finite slope between -1e308 and 1e308",
        ),
    ] {
        assert_eq!(refusal("TABLE", values), (index, reason.into()));
        assert_eq!(refusal("PWL", values), (index, reason.into()));
    }
}

#[test]
fn only_pwl_needs_a_slope_at_its_ends() {
    let first = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let last = [0.0, 0.0, 1.0, 1.0, 1.0, 2.0];
    let reason = "the table pwl() cannot start or end with a jump";
    assert_eq!(refusal("PWL", &first), (2, reason.into()));
    assert_eq!(refusal("PWL", &last), (4, reason.into()));
    assert_eq!(table("TABLE", &first).at(-1.0), (0.0, 0.0));
    assert_eq!(table("TABLE", &last).at(1.0), (2.0, 0.0));
    let inside = [0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0];
    assert_eq!(table("PWL", &inside).at(1.0), (2.0, 0.0));
}

#[test]
fn calls_take_any_number_of_values() {
    let context = EvalContext::default();
    for count in [2, 3, 5, 8, 100, 1000] {
        let mut text = "table(41/2".to_string();
        for index in 0..count {
            text += &format!(",{index},{}", 3 * index);
        }
        let call = parse_behavioral_expr(&(text + ")")).unwrap();
        assert_eq!(call.requires_runtime_values(&context), Ok(false));
        let expected = f64::min(61.5, 3.0 * (count - 1) as f64);
        assert_eq!(call.evaluate(&context), Some(expected), "{count}");
    }
    let long = format!("table(1{})", ",1".repeat(2100));
    assert!(parse_behavioral_checked(&long).is_err());
    for text in [
        "table()",
        "table(,0)",
        "table(1,0",
        "pwl(1,0,,2)",
        "table(1,)",
    ] {
        assert!(parse_behavioral_expr(text).is_none(), "{text}");
    }
}

#[test]
fn a_call_with_a_fault_has_no_value() {
    let context = EvalContext::default();
    for (text, reason) in [
        ("table(1)", TOO_FEW),
        ("table(1,2)", "the table has 1 values, write pairs"),
        ("table(1,0,0,1)", "the table has 3 values, write pairs"),
        (
            "table(1,0,0,1/0,1)",
            "a point of the table has no finite value",
        ),
        (
            "table(1,0,0,V(a),1)",
            "the points of a table must be constant",
        ),
        (
            "table(1,0,0,1,TIME)",
            "the points of a table must be constant",
        ),
    ] {
        let call = parse_behavioral_expr(text).unwrap();
        let error = call.requires_runtime_values(&context).unwrap_err();
        assert!(error.contains(reason), "{text}: {error}");
        assert_eq!(call.evaluate(&context), None, "{text}");
    }
}

#[test]
fn parameters_have_no_tables() {
    for name in ["TABLE", "PWL"] {
        let call = parse_behavioral_expr(&format!("1+{name}(1,0,0,2,4)")).unwrap();
        let error = call.evaluate_constant(&EvalContext::default()).unwrap_err();
        let expected = format!("function '{name}' is only available in behavioral sources");
        assert_eq!(error, expected);
    }
}
