use spice_core::{
    analysis::{ParamSweepAnalysis, StepResult},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
};

// SI thermal voltage at the default 27 °C.
const VT: f64 = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;

fn session(deck: &str) -> SimulationSession {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

fn sweep(session: &mut SimulationSession, expected_grid: &[f64]) -> (Vec<String>, StepResult) {
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep");
    };
    assert_eq!(result.step_values, expected_grid);
    assert_eq!(result.node_voltages.len(), expected_grid.len());
    assert!(result
        .node_voltages
        .iter()
        .all(|row| row.len() == nodes.len()));
    (nodes, result)
}

fn nominal(session: &mut SimulationSession) -> f64 {
    let RunOutput::OperatingPoint { nodes, voltages } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected a nominal operating point");
    };
    assert_eq!(nodes, ["out"]);
    voltages[0]
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-8, "{actual} vs {expected}");
}

fn diode_voltage(i: f64, saturation: f64, ideality: f64, series: f64) -> f64 {
    ideality * VT * (i / saturation).ln_1p() + i * series
}

#[test]
fn derived_globals_rebind_a_diode_model_without_reparsing_the_deck() {
    let deck = ".PARAM trim=2 factor={trim * trim} leakage={factor * 1p}
I1 0 out 1m
D1 out 0 junction
.MODEL Junction D(IS={leakage / 100} N={1 + factor / 40}
+ RS='3 * factor')
.STEP PARAM trim LIST 3 1 2 3
";
    // The only uses of trim outside .PARAM are indirect, in the model.
    let voltage = |factor| diode_voltage(1e-3, factor * 1e-14, 1. + factor / 40., 3. * factor);
    let mut session = session(deck);
    let (_, result) = sweep(&mut session, &[3., 1., 2., 3.]);
    for (sample, factor) in result.node_voltages.iter().zip([9., 1., 4., 9.]) {
        close(sample[0], voltage(factor));
    }
    close(nominal(&mut session), voltage(4.));
}

#[test]
fn diode_connected_transistors_use_each_trial_gain_and_preserve_polarity() {
    let mut session = session(
        ".PARAM trim=2 beta={trim + 1}
In 0 n 500u
Ip p 0 500u
Qn n n 0 forward
Qp p p 0 0 mirror
.MODEL forward NPN(IS=2e-14 BF={2 * beta})
.MODEL mirror PNP(IS=2e-14 BF=beta)
.STEP PARAM TRIM 3 1 -1
",
    );
    let (nodes, result) = sweep(&mut session, &[3., 2., 1.]);
    let n = nodes.iter().position(|name| name == "n").unwrap();
    let p = nodes.iter().position(|name| name == "p").unwrap();
    // Tying collector and base fixes Vbc=0. The input supplies both the
    // transport current and its fraction 1/BF flowing into the base.
    let vbe = |gain: f64| VT * (500e-6 / (2e-14 * (1. + gain.recip()))).ln_1p();
    for (row, beta) in result.node_voltages.iter().zip([4., 3., 2.]) {
        close(row[n], vbe(2. * beta));
        close(row[p], -vbe(beta));
    }
}

#[test]
fn last_early_voltage_assignment_sets_the_collector_current() {
    for aliases in ["VA=1k VAF={scale * 10}", "VAF=1k VA={scale * 10}"] {
        let mut session = session(&format!(
            ".PARAM scale=2
Vb b 0 .6
Vc c 0 2
Q1 c b 0 active
F1 out 0 Vc 1
R1 out 0 1k
.MODEL active NPN(IS=2e-14 BR=2 {aliases})
.STEP PARAM scale 1 3 1
"
        ));
        let (nodes, result) = sweep(&mut session, &[1., 2., 3.]);
        let out = nodes.iter().position(|name| name == "out").unwrap();
        // With both junction voltages fixed, the only variable is the
        // forward Early factor. F1 copies the collector current into 1 kΩ.
        let forward = 2e-14 * (0.6 / VT).exp_m1();
        let reverse = 2e-14 * (-1.4 / VT).exp_m1();
        for (row, early) in result.node_voltages.iter().zip([10., 20., 30.]) {
            let ic = (forward - reverse) * (1. + 1.4 / early) - reverse / 2.;
            close(row[out], 1000. * ic);
        }
    }
}

#[test]
fn resistor_trials_preserve_model_alias_order_and_explicit_instance_zero() {
    for coefficients in ["TC=9m TC1={trim * 1m}", "TC1=9m TC={trim * 1m}"] {
        let mut session = session(&format!(
            ".PARAM trim=2 curve={{trim * trim * 5u}}
.TEMP 47
Ia 0 a 1m
Ib 0 b 1m
Ra a 0 1k alloy
Rb b 0 ALLOY 2k TC1=0
.MODEL Alloy RES({coefficients} TC2=curve TNOM={{27 - trim}})
.STEP PARAM trim 1 3 1
"
        ));
        let (nodes, result) = sweep(&mut session, &[1., 2., 3.]);
        let a = nodes.iter().position(|name| name == "a").unwrap();
        let b = nodes.iter().position(|name| name == "b").unwrap();
        for (row, trim) in result.node_voltages.iter().zip([1., 2., 3.]) {
            let delta = 20. + trim;
            let quadratic = trim * trim * 5e-6 * delta * delta;
            close(row[a], 1. + 1e-3 * trim * delta + quadratic);
            close(row[b], 2. * (1. + quadratic));
        }
    }
}

#[test]
fn literal_diode_model_is_biased_again_for_each_external_drive() {
    let mut session = session(
        ".PARAM drive=1m
I1 0 out DC {drive}
D1 out 0 clip
.MODEL clip D(IS=2e-14 N=1.2 RS=10)
.STEP PARAM drive LIST 2m 250u 1m 500u
",
    );
    let (_, result) = sweep(&mut session, &[2e-3, 250e-6, 1e-3, 500e-6]);
    for (row, drive) in result.node_voltages.iter().zip(result.step_values) {
        close(row[0], diode_voltage(drive, 2e-14, 1.2, 10.));
    }
    close(nominal(&mut session), diode_voltage(1e-3, 2e-14, 1.2, 10.));
}

#[test]
fn unused_models_and_shadowed_aliases_do_not_register_parameter_dependencies() {
    for cards in [
        "R1 out 0 1k\n.MODEL spare D(IS={factor * 1p})",
        "R1 out 0 1k active\n.MODEL active R(TC={factor * 1m} TC1=0)",
        "R1 out 0 1k active\n.MODEL active R(TC1={factor * 1m} TC=0)",
        "R1 out 0 1k active TC1=0\n.MODEL active R(TC={factor * 1m})",
        "R1 out 0 1k active\n.MODEL active R(TC={factor * 1m})\n.MODEL ACTIVE R(TC=0)",
    ] {
        let mut session = session(&format!(
            ".PARAM trim=2 factor={{trim + 1}}\n.TEMP 47\nI1 0 out 1m\n{cards}\n.STEP PARAM trim 1 3 1\n"
        ));
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains("not used"), "{cards}: {error}");
        close(nominal(&mut session), 1.);
    }
}

#[test]
fn a_late_invalid_model_fails_the_sweep_and_preserves_the_nominal_solution() {
    for (device, model, owner) in [
        (
            "D1 out 0 junction",
            "junction D(IS={1p * (3 - trim)})",
            "junction",
        ),
        (
            "D1 out 0 junction",
            "junction D(N={1 / (3 - trim)})",
            "junction",
        ),
        ("Q1 out out 0 gain", "gain NPN(BF={3 - trim})", "gain"),
        (
            "Rload out 0 1k metal",
            "metal R(TC1={-20m * trim} TNOM=7)",
            "Rload",
        ),
    ] {
        let deck = format!(
            ".PARAM trim=1\nI1 0 out 1m\n{device}\n.MODEL {model}\n.STEP PARAM trim 1 3 1\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        // The first two trials solve. Only the final trial has zero IS,
        // division by zero, zero beta, or nonpositive resistance.
        let prefix = ParamSweepAnalysis::new()
            .sweep_prepared(&prepared, "trim", 1., 2., 2)
            .unwrap();
        assert_eq!(prefix.node_voltages.len(), 2);
        assert_ne!(prefix.node_voltages[0], prefix.node_voltages[1]);
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let reference = nominal(&mut session);
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(
            error
                .to_ascii_uppercase()
                .contains(&owner.to_ascii_uppercase()),
            "{device}: {error}"
        );
        close(nominal(&mut session), reference);
    }
}
