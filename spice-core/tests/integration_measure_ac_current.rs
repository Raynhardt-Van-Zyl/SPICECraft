use spice_core::{
    analysis::{measure::AnalysisKind, ACAnalysis, MeasureEvaluator, Measurement},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, parse_prepared_netlist},
};
use std::{
    f64::consts::FRAC_PI_4,
    io::Write,
    process::{Command, Output, Stdio},
};

fn cli(deck: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn prepared(deck: &str) -> SimulationSession {
    let input = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(input).unwrap()
}

fn check_report(deck: &str, expected: &[(&str, f64)]) {
    let mut session = prepared(deck);
    let RunOutput::Measurements { analysis, results } = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{deck}\n{error}"))
    else {
        panic!("expected an AC measurement report");
    };
    assert_eq!(analysis, AnalysisKind::Ac);
    assert_eq!(results.len(), expected.len());
    let output = cli(deck);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let csv = String::from_utf8(output.stdout).unwrap();
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("Name,Value"));
    for (result, &(name, value)) in results.iter().zip(expected) {
        let (label, field) = rows.next().unwrap().split_once(',').unwrap();
        assert_eq!(label, name);
        assert_eq!(result.name, name);
        // Allow for each non-ground node's 1 pS shunt.
        for actual in [result.value, field.parse::<f64>().unwrap()] {
            assert!(
                (actual - value).abs() < 1e-14 + 1e-8 * value.abs(),
                "{name}: {actual} vs {value}"
            );
        }
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn all_six_current_projections_observe_sensor_orientation_and_use_a_separate_namespace() {
    // The short carries 3 + 4j mA into its positive pin, or the negation
    // when reversed. A separate node named Vsense is fixed at 7 V.
    for (pins, sign) in [("port 0", 1_f64), ("0 port", -1.)] {
        let deck = format!(
            "Ireal 0 port AC 3m
Iimag 0 port AC 4m 90
Vsense {pins} 0
Vother Vsense 0 AC 7
Vzero off 0 0
.AC LIN 3 1k 3k
.MEAS AC mag MAX I(vSENSE)
.MEASURE AC explicit MIN im ( Vsense )
.MEAS AC real FIND IR(Vsense) AT=1.5k
.MEAS AC imag AVG II(Vsense)
.MEAS AC phase FIND IP(Vsense) AT=2k
.MEAS AC level FIND iDb(Vsense) AT=2.5k
.MEAS AC node MAX VM(Vsense)
.MEAS AC idle MAX I(Vzero)
.MEAS AC reconstructed PARAM='sqrt(real * real + imag * imag)'"
        );
        check_report(
            &deck,
            &[
                ("mag", 5e-3),
                ("explicit", 5e-3),
                ("real", sign * 3e-3),
                ("imag", sign * 4e-3),
                ("phase", (sign * 4.).atan2(sign * 3.)),
                ("level", 20. * 0.005_f64.log10()),
                ("node", 7.),
                ("idle", 0.),
                ("reconstructed", 5e-3),
            ],
        );
    }
}

#[test]
fn series_inductor_measurements_interpolate_projections_and_cross_between_current_and_voltage() {
    // L = 1/(2π) H. At 0, 1 and 2 kHz the inductor currents in mA are
    // 1, 0.5 - 0.5j, 0.2 - 0.4j. The source current points the other way.
    let deck = "Vin in 0 AC 1
R1 in out 1k
Lcoil out 0 0.15915494309189535
.AC LIN 3 0 2k
.MEAS AC peak MAX I(Lcoil)
.MEAS AC span PP II(Lcoil)
.MEAS AC trough MIN_AT II(Lcoil)
.MEAS AC mean AVG IR(Lcoil) FROM=500 TO=1.5k
.MEAS AC rms RMS IR(Lcoil) FROM=500 TO=1.5k
.MEAS AC area INTEG II(Lcoil) FROM=500 TO=1.5k
.MEAS AC angle FIND IP(Lcoil) AT=1k
.MEAS AC reverse FIND IP(Vin) AT=1k
.MEAS AC edge WHEN IR(Lcoil)=350u FALL=1
.MEAS AC drop FIND VI(in,out) WHEN IR(lCOIL)=350u FALL=LAST
.MEAS AC magnitude FIND IM(Lcoil) WHEN VR(in,out)=.35 CROSS=1
.MEAS AC db FIND IDB(Vin) WHEN IR(Lcoil)=350u FALL=1
.MEAS AC slope PARAM={span / edge}";
    // Clip the real trace to 0.75, 0.5, 0.35 mA. Its mean square is
    // (0.75² + 0.75·0.5 + 0.5² + 0.5² + 0.5·0.35 + 0.35²)/6.
    let lo = 1e-3 / 2_f64.sqrt();
    let hi = 1e-3 / 5_f64.sqrt();
    check_report(
        deck,
        &[
            ("peak", 1e-3),
            ("span", 0.5e-3),
            ("trough", 1000.),
            ("mean", 0.525e-3),
            ("rms", 1e-3 * (1.735_f64 / 6.).sqrt()),
            ("area", -0.425),
            ("angle", -FRAC_PI_4),
            ("reverse", 3. * FRAC_PI_4),
            ("edge", 1500.),
            ("drop", -0.45),
            ("magnitude", (lo + hi) / 2.),
            ("db", 10. * (lo.log10() + hi.log10())),
            ("slope", 0.5e-3 / 1500.),
        ],
    );
}

#[test]
fn hierarchical_controlled_voltage_branches_use_their_recorded_currents() {
    let deck = "Vin in 0 AC 1
Xstage in gain
.SUBCKT gain input
Eamp mid 0 input 0 2
R1 mid 0 1k
Bcopy out 0 V={V(mid)}
R2 out 0 2k
.ENDS
.AC LIN 2 10 20
.MEAS AC amplifier FIND IR(Xstage.Eamp) AT=10
.MEAS AC copy FIND IR(xSTAGE.bCOPY) AT=20
.MEAS AC ratio PARAM={amplifier / copy}";
    check_report(
        deck,
        &[("amplifier", -2e-3), ("copy", -1e-3), ("ratio", 2.)],
    );
}

#[test]
fn unavailable_or_undefined_current_projections_publish_no_partial_measurements() {
    for bad in [
        "MAX I(missing)",
        "MIN IM(Rload)",
        "FIND IR(Idrive) AT=1k",
        "FIND VM(in) WHEN II(missing)=0",
        "MAX IDB(Vzero)",
        "MAX IP(Vzero)",
    ] {
        let deck = format!(
            "Idrive 0 in AC 1m\nRload in 0 1k\nVzero off 0 0\n.AC LIN 2 1k 2k\n\
             .MEAS AC ok MAX VM(in)\n.MEAS AC bad {bad}"
        );
        let mut session = prepared(&deck);
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{bad}");
        let plot = AnalysisRequest::infer_from_specs(session.analyses());
        assert!(matches!(session.run(plot).unwrap(), RunOutput::Ac { .. }));
        let failure = cli(&deck);
        assert!(!failure.status.success(), "{bad}");
        assert!(failure.stdout.is_empty(), "{bad}");
        assert!(!failure.stderr.is_empty(), "{bad}");
    }
}

#[test]
fn a_missing_or_nonfinite_branch_sample_clears_a_previously_valid_report() {
    let circuit = parse_netlist("Vin in 0 AC 1\nR1 in 0 1k").unwrap();
    let mut samples = ACAnalysis::new(1., 10., 2).run(&circuit).unwrap();
    let mut evaluator = MeasureEvaluator::new();
    for directive in [".MEAS AC node MAX V(in)", ".MEAS AC source AVG I(Vin)"] {
        evaluator.add_measurement(Measurement::from_directive(directive).unwrap());
    }
    let last = samples[1].branch_currents.clone();
    for missing in [true, false] {
        samples[1].branch_currents.clone_from(&last);
        evaluator
            .evaluate_ac_with_circuit(&circuit, &samples)
            .unwrap();
        assert_eq!(evaluator.results.len(), 2);
        if missing {
            samples[1].branch_currents.clear();
        } else {
            samples[1].branch_currents.get_mut("vin").unwrap().im = f64::NAN;
        }
        assert!(evaluator
            .evaluate_ac_with_circuit(&circuit, &samples)
            .is_err());
        assert!(evaluator.results.is_empty());
    }
}

#[test]
fn scalar_voltage_branch_keeps_the_phase_of_the_external_ac_drive() {
    check_report(
        "Boffset out 0 V=2u\nVin in 0 AC 2u 45\nRlink in out 1u\n\
         .AC LIN 3 100 300\n.MEAS AC amp MAX I(Boffset)\n.MEAS AC angle FIND IP(boffset) AT=200",
        &[("amp", 1.), ("angle", FRAC_PI_4)],
    );
}
