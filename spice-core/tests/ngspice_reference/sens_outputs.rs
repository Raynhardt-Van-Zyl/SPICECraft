use super::{compare, ngspice, AnalysisRequest, RunOutput, SimulationSession};
use spice_core::analysis::{SensValue, SensitivityAnalysis};

fn ladder(pins: &str, voltage: f64, output: &str) -> String {
    format!(
        "* Loaded ladder\nV1 in 0 9\nVref ref 0 1\nI1 a 0 .5m\nR1 in a 1k\n\
         R2 a probe 2k\nVsense {pins} {voltage}\nR3 b ref 3k\n.SENS {output}\n"
    )
}

fn check_ladder(deck: &str, probe: &str, voltage: f64, bias: f64, slopes: &[SensValue]) {
    let reference = ngspice(
        deck,
        "op\nrun",
        [probe, "v1", "vref", "i1", "vsense", "r1", "r2", "r3"],
    );
    let parameters = [
        ("V1", 9.),
        ("Vref", 1.),
        ("I1", 0.5e-3),
        ("Vsense", voltage),
        ("R1", 1000.),
        ("R2", 2000.),
        ("R3", 3000.),
    ];
    check_report(probe, bias, slopes, &parameters, &reference, 2e-6);
}

fn check_report(
    probe: &str,
    bias: f64,
    slopes: &[SensValue],
    parameters: &[(&str, f64)],
    reference: &[f64],
    relative: f64,
) {
    assert_eq!(slopes.len(), parameters.len());
    assert_eq!(reference.len(), parameters.len() + 1);
    compare(&format!("{probe} bias"), bias, reference[0], 0., relative);
    for (&(name, value), &slope) in parameters.iter().zip(&reference[1..]) {
        let entry = slopes.iter().find(|s| s.element_name == name).unwrap();
        assert_eq!(entry.parameter, "VALUE");
        let label = format!("d({probe})/d{name}");
        compare(&label, entry.sensitivity, slope, 0., relative);
        compare(
            &format!("normalized {label}"),
            entry.normalized_sensitivity,
            value * slope / reference[0],
            0.,
            relative,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn differential_sensitivity_of_loaded_ladder() {
    for (output, probe, exact) in [
        ("V(a,b)", "op1.a - op1.b", 2.5),
        ("V(b,a)", "op1.b - op1.a", -2.5),
        ("V(0,b)", "-op1.b", -4.75),
    ] {
        let deck = ladder("probe b", 0.0, output);
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Sensitivity { result } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected differential sensitivity for {deck}")
        };
        assert_eq!(result.output_node, output);
        assert!((result.output_voltage - exact).abs() < 1e-7);
        check_ladder(
            &deck,
            probe,
            0.0,
            result.output_voltage,
            &result.sensitivities,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn floating_sensor_current_and_its_own_voltage_derivative() {
    for (pins, voltage, exact) in [
        ("probe b", 0.0, 1.25e-3),
        ("b probe", 0.0, -1.25e-3),
        ("probe b", 0.15, 1.225e-3),
    ] {
        let deck = ladder(pins, voltage, "I(vsense)");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::CurrentSensitivity { result } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected current sensitivity for {deck}")
        };
        assert_eq!(result.output_source, "Vsense");
        assert!((result.output_current - exact).abs() < 1e-10);
        // Reversing the sensor reverses the bias. Its own voltage derivative
        // stays −1/6000 S because both reference directions reverse.
        let sensor = result
            .sensitivities
            .iter()
            .find(|s| s.element_name == "Vsense")
            .unwrap();
        assert!((sensor.sensitivity + 1.0 / 6000.0).abs() < 1e-11);
        check_ladder(
            &deck,
            "op1.vsense#branch",
            voltage,
            result.output_current,
            &result.sensitivities,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn diode_voltage_and_branch_current_against_centered_dc_sweeps() {
    let deck = "* Diode with biased sensor\nV1 in 0 .8\nR1 in a 1k\n\
                D1 a b DM\nVsense b 0 .1\n.MODEL DM D(IS=1e-14)\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let analysis = SensitivityAnalysis::new();
    let voltage = analysis
        .run_differential(session.circuit_mut(), "a", "b")
        .unwrap();
    let current = analysis
        .run_current(session.circuit_mut(), "Vsense")
        .unwrap();
    assert_eq!(voltage.output_node, "V(a,b)");
    assert_eq!(current.output_source, "Vsense");

    // Perturb the two supplies by ±10 µV and the resistor by ±0.01 Ω.
    let reference = ngspice(
        deck,
        "op\ndc V1 .79999 .80001 .00001\ndc Vsense .09999 .10001 .00001\ndc R1 999.99 1000.01 .01",
        [
            "op1.a - op1.b",
            "(dc1.a[2]-dc1.b[2]-dc1.a[0]+dc1.b[0])/20u",
            "(dc2.a[2]-dc2.b[2]-dc2.a[0]+dc2.b[0])/20u",
            "(dc3.a[2]-dc3.b[2]-dc3.a[0]+dc3.b[0])/.02",
            "op1.vsense#branch",
            "(dc1.vsense#branch[2]-dc1.vsense#branch[0])/20u",
            "(dc2.vsense#branch[2]-dc2.vsense#branch[0])/20u",
            "(dc3.vsense#branch[2]-dc3.vsense#branch[0])/.02",
        ],
    );
    let parameters = [("V1", 0.8), ("Vsense", 0.1), ("R1", 1000.0)];
    check_report(
        "V(a,b)",
        voltage.output_voltage,
        &voltage.sensitivities,
        &parameters,
        &reference[..4],
        1e-5,
    );
    check_report(
        "I(Vsense)",
        current.output_current,
        &current.sensitivities,
        &parameters,
        &reference[4..],
        1e-5,
    );
}
