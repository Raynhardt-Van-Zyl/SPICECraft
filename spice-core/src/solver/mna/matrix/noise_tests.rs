use super::*;
use crate::parser::parse_netlist;

/// A source of 10 V whose ends each have only 100 megohm to ground.
const FLOATING: &str = "V1 a b 10\nRs a c .5\nR1 c 0 100meg\nR2 b 0 100meg\n";

fn noise(deck: &str) -> Vec<f64> {
    let circuit = parse_netlist(deck).unwrap();
    let mut matrix = MNAMatrix::stamp_dc(&circuit);
    let solution = matrix.solve_dc().unwrap();
    let rhs = matrix.eq.rhs.clone();
    let noise = matrix.rounding_noise(&solution).unwrap();
    assert_eq!(matrix.eq.rhs, rhs);
    ["a", "b", "c"]
        .map(|name| noise[circuit.get_node_index(name).unwrap() - 1])
        .into()
}

#[test]
fn rounding_moves_a_floating_source_by_the_digits_of_its_series_current() {
    // Two equations have two terms of 2 S times 5 V. Twenty nanosiemens hold
    // the source against one rounding of each.
    let expected = 4.0 * 2.0 * 5.0 * f64::EPSILON / 20e-9;
    for value in noise(FLOATING) {
        assert!((value / expected - 1.0).abs() < 1e-3, "{value} {expected}");
    }
    // Ground at one end leaves nothing to move.
    for value in noise(&FLOATING.replace("R2 b 0 100meg", "R2 b 0 1m")) {
        assert!(value < 1e-13, "{value}");
    }
}

#[test]
fn a_current_through_another_source_does_not_count() {
    let alone = noise(FLOATING);
    let beside = noise(&format!("{FLOATING}V2 d 0 1\nR3 d 0 1e-20\n"));
    for (a, b) in alone.iter().zip(&beside) {
        // The largest voltage is the same, so the estimate is too.
        assert!((a / b - 1.0).abs() < 1e-6, "{a} {b}");
    }
}
