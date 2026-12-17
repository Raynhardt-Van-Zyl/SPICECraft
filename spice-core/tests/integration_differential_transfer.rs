use spice_core::{
    analysis::{DCAnalysis, TransferFunctionAnalysis},
    parser::parse_netlist,
};

fn close(actual: f64, expected: f64) {
    // The 1 pS shunts perturb the unloaded resistor formulas slightly.
    assert!(
        (actual / expected - 1.).abs() < 1e-8,
        "{actual} vs {expected}"
    );
}

const BRIDGE: &str = "* Unbalanced resistive bridge
    V1 in 0 5
    R1 in a 1k
    R2 a 0 3k
    R3 in b 3k
    R4 b 0 1k
    R5 a b 1.5k";

#[test]
fn loaded_bridge_gain_reverses_but_port_resistance_does_not() {
    let mut circuit = parse_netlist(BRIDGE).unwrap();
    for (p, n, sign) in [("a", "b", 1.), ("b", "a", -1.)] {
        let result = TransferFunctionAnalysis::new()
            .run_differential(&mut circuit, "v1", p, n)
            .unwrap();
        // Before R5 is attached the open-circuit gain is 3/4 − 1/4.
        // Each midpoint has 750 Ω to AC ground. The 1.5 kΩ load halves
        // the gain and is parallel to the two midpoint resistances in series.
        close(result.gain, sign * 0.25);
        close(result.output_impedance, 750.);
        // Va = 5/8 Vin and Vb = 3/8 Vin give Iin = 7/12000 Vin.
        close(result.input_impedance, 12000. / 7.);
        assert_eq!(result.output_node, format!("V({p},{n})"));
        assert_eq!(result.input_source, "v1");
    }
}

#[test]
fn ground_and_coincident_terminals_preserve_single_ended_semantics() {
    let mut circuit = parse_netlist(BRIDGE).unwrap();
    let analysis = TransferFunctionAnalysis::new();
    let single = analysis.run(&mut circuit, "V1", "a").unwrap();
    assert_eq!(single.output_node, "a");
    for (p, n, sign) in [("a", "0", 1.), ("0", "a", -1.)] {
        let port = analysis.run_differential(&mut circuit, "V1", p, n).unwrap();
        assert_eq!(port.output_node, format!("V({p},{n})"));
        close(port.gain, sign * single.gain);
        close(port.output_impedance, single.output_impedance);
        close(port.input_impedance, single.input_impedance);
    }
    let same = analysis
        .run_differential(&mut circuit, "V1", "a", "a")
        .unwrap();
    assert_eq!(same.gain, 0.);
    assert_eq!(same.output_impedance, 0.);
}

#[test]
fn floating_current_drive_has_signed_transresistance() {
    let mut circuit = parse_netlist("I1 n p 2m\nRp p 0 1k\nRn n 0 2k\nRload p n 3k\n").unwrap();
    let result = TransferFunctionAnalysis::new()
        .run_differential(&mut circuit, "I1", "n", "p")
        .unwrap();
    // The load is parallel to the series path through ground.
    // Positive I1 withdraws current from n, making V(n,p) negative.
    close(result.gain, -1500.);
    close(result.input_impedance, 1500.);
    close(result.output_impedance, 1500.);
}

#[test]
fn diode_and_reference_arms_use_the_same_operating_point_for_both_tests() {
    let mut circuit = parse_netlist(
        "V1 in 0 1\nR1 in d 1k\nD1 d 0 DM\nR2 in ref 2k\nR3 ref 0 2k\n\
        .MODEL DM D(IS=1e-14 N=1)\n",
    )
    .unwrap();
    let before = DCAnalysis::new().run(&circuit).unwrap();
    let result = TransferFunctionAnalysis::new()
        .run_differential(&mut circuit, "V1", "d", "ref")
        .unwrap();

    // Solve (1 − Vd)/R = Is (exp(Vd/VT) − 1) + Gmin Vd independently.
    let vt = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..60 {
        let v = lo.midpoint(hi);
        if 1e-14 * (v / vt).exp_m1() + v * 1e-12 < (1. - v) / 1e3 {
            lo = v;
        } else {
            hi = v;
        }
    }
    let gd = 1e-14 / vt * (lo / vt).exp();
    let rd = 1. / (1e-3 + gd + 1e-12);
    let reference = 1. / (1e-3 + 1e-12);
    close(result.gain, rd / 1e3 - reference / 2e3);
    close(result.output_impedance, rd + reference);
    assert_eq!(circuit.elements()[0].get_value(), 1.);
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), before);
}

#[test]
fn missing_terminals_and_invalid_drives_are_reported() {
    let mut circuit = parse_netlist(BRIDGE).unwrap();
    for (drive, p, n) in [
        ("V1", "missing", "a"),
        ("V1", "a", "missing"),
        ("Vbad", "a", "b"),
        ("R1", "a", "b"),
    ] {
        assert!(TransferFunctionAnalysis::new()
            .run_differential(&mut circuit, drive, p, n)
            .is_err());
    }
}
