use super::{compare, ngspice, AnalysisRequest, RunOutput, SimulationSession};
use spice_core::analysis::TransferFunctionAnalysis;

fn check_transfer(circuit: &str, input: &str, sense: &str, rel: f64) -> [f64; 3] {
    let deck = format!("* Current transfer\n{circuit}\n.TF I({sense}) {input}\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::TransferFunction { result } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected transfer function for {deck}")
    };
    let direct = TransferFunctionAnalysis::new()
        .run_current(session.circuit(), input, sense)
        .unwrap();
    let actual = [result.gain, result.input_impedance, result.output_impedance];
    assert_eq!(
        actual,
        [direct.gain, direct.input_impedance, direct.output_impedance]
    );

    // ngspice 44.2 often reports 1e20 Ω for a distinct current output.
    // Use the first run's gain and Rin, then drive the sense branch itself
    // to measure its port resistance with the original input increment zero.
    let reference = ngspice(
        &deck,
        &format!("run\ntf i({sense}) {sense}"),
        [
            "tf1.transfer_function".to_owned(),
            format!("tf1.{}#input_impedance", input.to_ascii_lowercase()),
            format!("{}#input_impedance", sense.to_ascii_lowercase()),
        ],
    );
    for ((name, value), sample) in ["gain", "Rin", "Rout"]
        .into_iter()
        .zip(actual)
        .zip(reference)
    {
        compare(
            &format!(".TF I({sense}) {input} {name}"),
            value,
            sample,
            0.0,
            rel,
        );
    }
    actual
}

fn check_linear(circuit: &str, input: &str, sense: &str, expected: [f64; 3]) {
    let actual = check_transfer(circuit, input, sense, 1e-8);
    for (value, exact) in actual.into_iter().zip(expected) {
        assert!(
            (value - exact).abs() < exact.abs() * 1e-8,
            "{circuit}: {value} vs {exact}"
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn floating_sense_branch_and_reversed_input_or_output() {
    // The input sees 1 kΩ + (2 kΩ || 4 kΩ). With the drive zeroed,
    // the sense port sees 2 kΩ plus either (1 kΩ || 4 kΩ) or 4 kΩ.
    for (drive, input, gain, rout) in [
        ("Vin in 0 3", "Vin", 1.0 / 3500.0, 2800.0),
        ("Vin 0 in 3", "Vin", -1.0 / 3500.0, 2800.0),
        ("Iin 0 in 1m", "Iin", 2.0 / 3.0, 6000.0),
        ("Iin in 0 1m", "Iin", -2.0 / 3.0, 6000.0),
    ] {
        for (pins, sign) in [("mid out", 1.0), ("out mid", -1.0)] {
            let circuit =
                format!("{drive}\nR1 in mid 1k\nVsense {pins} 0\nR2 out 0 2k\nR3 mid 0 4k");
            check_linear(&circuit, input, "Vsense", [sign * gain, 7000.0 / 3.0, rout]);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn same_branch_gain_is_negative_reciprocal_of_resistance() {
    check_linear(
        "Vin in 0 3\nR1 in 0 2k",
        "Vin",
        "Vin",
        [-0.0005, 2000., 2000.],
    );
    check_linear(
        "Vin in 0 3\nG1 0 in in 0 1m",
        "Vin",
        "Vin",
        [0.001, -1000., -1000.],
    );
}

#[test]
#[ignore = "requires ngspice"]
fn active_output_preserves_negative_resistance() {
    // With Vin shorted R1 contributes 1 mS to the −2 mS output.
    // With Iin open only the negative conductance remains.
    for (drive, input, gain, rout) in [
        ("Vin in 0 3", "Vin", 0.001, -1000.0),
        ("Iin 0 in 1m", "Iin", 1.0, -500.0),
    ] {
        let circuit = format!("{drive}\nR1 in out 1k\nGneg 0 out out 0 2m\nVsense out 0 0");
        check_linear(&circuit, input, "Vsense", [gain, 1000.0, rout]);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn nonzero_sense_voltage_sets_the_diode_bias() {
    let circuit = "Vin in 0 .7\nR1 in mid 1k\nD1 mid out DM\nVsense out 0 .1\n\
                   .MODEL DM D(IS=1e-14)";
    let [gain, rin, rout] = check_transfer(circuit, "Vin", "Vsense", 1e-5);
    // Both ports see the resistor in series with the diode's dynamic resistance.
    assert!((gain * rin - 1.0).abs() < 1e-8);
    assert!((rout / rin - 1.0).abs() < 1e-8);
}
