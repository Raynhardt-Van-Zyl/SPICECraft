use nalgebra::DVector;
use spice_core::{
    analysis::{
        measure::AnalysisKind, DCSweepResult, MeasureEvaluator, MeasureResult, Measurement,
    },
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};

fn check(results: &[MeasureResult], expected: &[(&str, f64)]) {
    assert_eq!(results.len(), expected.len());
    for (result, &(name, coordinate)) in results.iter().zip(expected) {
        assert_eq!(result.name, name);
        assert!(
            (result.value - coordinate).abs() <= 1e-12 * coordinate.abs(),
            "{name} gave {}, expected {coordinate}",
            result.value
        );
    }
}

fn report(deck: &str, kind: AnalysisKind, expected: &[(&str, f64)]) {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected measurement report");
    };
    assert_eq!(analysis, kind);
    check(&results, expected);
}

#[test]
fn transient_returns_absolute_times_for_negative_differential_extrema() {
    // V(sig,ref) never exceeds -1 V. Both peaks and the flat minimum
    // are ties, including where a bound cuts through the plateau.
    let deck = "Vsig sig 0 PWL(0 0 2u 4 3u -1 5u -1 7u 4 8u 1)
Vref ref 0 5
.TRAN 100n 8u 1u
.measure tran LastPeak mAx_At v ( sig , ref )
.MEAS TRAN trough MIN_AT V(sig,ref)
.MEAS TRAN early MAX_AT V(sig,ref) TO=6u
.MEAS TRAN flat MIN_AT V(sig,ref) FROM=2.1u TO=4.375u
.MEAS TRAN tail MIN_AT V(ref,sig) FROM=7.125u
.MEAS TRAN start MAX_AT V(ref,sig) TO=1.75u";
    report(
        deck,
        AnalysisKind::Tran,
        &[
            ("LastPeak", 7e-6),
            ("trough", 5e-6),
            ("early", 2e-6),
            ("flat", 4.375e-6),
            ("tail", 7.125e-6),
            ("start", 1e-6),
        ],
    );
}

#[test]
fn descending_dc_uses_last_tied_knot_in_traversal_order_even_for_reversed_bounds() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("out");
    circuit.get_or_create_node("ref");
    let sweep = DCSweepResult {
        source_name: "V1".into(),
        source_values: vec![4., 2., 1., -1., -3., -6., -7., -8.],
        // The two last values miss the extremes by one representable
        // step and must not replace the exact ties at -3 and -6.
        node_voltages: [
            -4.,
            -1.,
            -6.,
            -3.,
            -1.,
            -6.,
            (-1_f64).next_down(),
            (-6_f64).next_up(),
        ]
        .into_iter()
        .map(|value| DVector::from_vec(vec![value + 2., 2.]))
        .collect(),
    };
    let mut evaluator = MeasureEvaluator::new();
    for query in [
        "high MAX_AT V(out,ref)",
        "low MIN_AT V(out,ref)",
        "boundedHigh MAX_AT V(out,ref) FROM=3 TO=-4",
        "boundedLow MIN_AT V(out,ref) FROM=-6.1 TO=1.5",
        "firstHigh MAX_AT V(out,ref) TO=-2",
        "firstLow MIN_AT V(out,ref) TO=-4",
    ] {
        evaluator
            .add_measurement(Measurement::from_directive(&format!(".MEAS DC {query}")).unwrap());
    }
    let results = evaluator
        .evaluate_dc_with_circuit(&circuit, &sweep)
        .unwrap();
    check(
        &results,
        &[
            ("high", -3.),
            ("low", -6.),
            ("boundedHigh", -3.),
            ("boundedLow", -6.),
            ("firstHigh", 2.),
            ("firstLow", 1.),
        ],
    );
}

#[test]
fn dc_uses_actual_sweep_coordinates_including_singletons_and_clipped_ties() {
    // Neither endpoint in the clipped window was a recorded sample.
    let deck = "V1 in 0 9
V2 ref 0 -4
.DC V1 2 -3.8 -1
.MEAS DC clippedHigh MAX_AT V(in) FROM=-1.75 TO=-1.25
.MEAS DC clippedLow MIN_AT V(in) FROM=-1.25 TO=-1.75
.MEAS DC tiedHigh MAX_AT V(ref) FROM=-1.75 TO=-1.25
.MEAS DC tiedLow MIN_AT V(ref) TO=-2.75
.MEAS DC last MAX_AT V(ref) FROM=0";
    report(
        deck,
        AnalysisKind::Dc,
        &[
            ("clippedHigh", -1.25),
            ("clippedLow", -1.75),
            ("tiedHigh", -1.75),
            ("tiedLow", -2.75),
            ("last", -3.),
        ],
    );
    report(
        "I1 0 out 0\nR1 out 0 1k\n.DC I1 -2m -1.5m 1m\n\
         .MEAS DC hi MAX_AT V(out)\n.MEAS DC lo MIN_AT V(out)",
        AnalysisKind::Dc,
        &[("hi", -0.002), ("lo", -0.002)],
    );
}

#[test]
fn ac_reports_hertz_for_extrema_of_each_projected_phasor() {
    // H = 1/(1+j f/10). The most negative imaginary part occurs at
    // 10 Hz, while magnitude and phase both decrease monotonically.
    let deck = "Vin in 0 AC 1
R1 in out 1
C1 out 0 0.015915494309189534
.AC DEC 1 1 100
.MEAS AC mag MAX_AT V(out)
.MEAS AC diff MAX_AT VM(in,out)
.MEAS AC imag MIN_AT VI(out)
.MEAS AC reverse MAX_AT VI(in,out) FROM=4 TO=50
.MEAS AC real MIN_AT VR(out) TO=42
.MEAS AC level MAX_AT VDB(out) FROM=3.5
.MEAS AC phase MIN_AT VP(out)
.MEAS AC tied MIN_AT V(in) FROM=5 TO=85";
    report(
        deck,
        AnalysisKind::Ac,
        &[
            ("mag", 1.),
            ("diff", 100.),
            ("imag", 10.),
            ("reverse", 10.),
            ("real", 42.),
            ("level", 3.5),
            ("phase", 100.),
            ("tied", 85.),
        ],
    );
}

#[test]
fn invalid_extremum_windows_fail_instead_of_extrapolating_or_ignoring_options() {
    for line in [
        ".MEAS TRAN x MAX_AT V(out) FROM=4 TO=2",
        ".MEAS AC x MIN_AT VP(out) FROM=-1",
        ".MEAS DC x MIN_AT V(out) FROM=-2 TO=-2",
        ".MEAS DC x MAX_AT V(out) TO=1 TO=2",
        ".MEAS TRAN x MAX_AT V(out) AT=1u",
    ] {
        assert!(
            matches!(Measurement::from_directive(line), Err(SpicError::Parse(_))),
            "{line}"
        );
    }
    for (analysis, query) in [
        (".TRAN 1u 4u 2u", "TRAN x MIN_AT V(out) FROM=1u"),
        (".AC LIN 2 1 10", "AC x MAX_AT VM(out) TO=11"),
        (".DC V1 2 -3.8 -1", "DC x MIN_AT V(out) TO=-3.5"),
        (".DC V1 2 -3.8 -1", "DC x MAX_AT V(out) FROM=-3"),
    ] {
        let deck = format!("V1 out 0 DC 1 AC 1\n{analysis}\n.MEAS {query}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        assert!(
            matches!(
                session.run(AnalysisRequest::Infer),
                Err(SpicError::Analysis(_))
            ),
            "{query}"
        );
    }
}
