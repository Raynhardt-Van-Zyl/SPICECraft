use spice_core::{
    analysis::{
        noise::{KB, T},
        NoiseResult,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::AnalysisSpec,
    parser::{parse_netlist_document, parse_netlist_full, parse_prepared_netlist, AcSweep},
    SpicError,
};
use std::f64::consts::TAU;

const RC: &str = "V1 in 0 DC 3 AC 100\nR1 in out 1k\nC1 out 0 1u\n";

fn noise(output: RunOutput, nodes: (&str, &str)) -> Vec<NoiseResult> {
    let RunOutput::Noise {
        points,
        output_node,
        ref_node,
        results,
        ..
    } = output
    else {
        panic!("expected a noise analysis");
    };
    assert_eq!((output_node.as_str(), ref_node.as_str()), nodes);
    assert_eq!(points, results.len());
    results
}

fn infer(netlist: &str) -> spice_core::Result<RunOutput> {
    SimulationSession::from_netlist(netlist)?.run(AnalysisRequest::Infer)
}

#[test]
fn voltage_noise_is_output_referred_and_uses_ac_grids() {
    for (grid, count) in [("DEC 2 10 950", 4), ("OCT 2 8 34", 5), ("LIN 3 0 1k", 3)] {
        let results = noise(
            infer(&format!("{RC}.noise v(out) v1 {grid}\n")).unwrap(),
            ("out", "0"),
        );
        let RunOutput::Ac { results: ac, .. } = infer(&format!("{RC}.AC {grid}\n")).unwrap() else {
            panic!("expected AC");
        };
        assert_eq!(results.len(), count);
        assert_eq!(ac.len(), count);
        for (sample, reference) in results.iter().zip(ac) {
            assert_eq!(sample.frequency, reference.frequency);
            // Only R1 contributes. The independent AC drive is suppressed.
            let expected = (4. * KB * T * 1e3).sqrt() / (TAU * sample.frequency * 1e-3).hypot(1.);
            assert!((sample.total_noise / expected - 1.).abs() < 1e-7);
            assert_eq!(sample.noise_spectral_density, sample.total_noise);
            assert_eq!(sample.contributions.len(), 1);
            assert_eq!(sample.contributions[0].source_name, "R1");
        }
    }
}

#[test]
fn typed_differential_noise_survives_all_session_entry_points() {
    let deck = "I1 0 out DC 1m\nR1 out 0 100\nR2 ref 0 200\n.PARAM N=1\n\
                .NOISE V(OUT, ref) i1 oct {N+1} 8 34 ; stop is off-grid\n";
    let doc = parse_netlist_document(deck).unwrap();
    let parsed = parse_netlist_full(deck).unwrap();
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for mut session in [
        SimulationSession::from_document(&doc).unwrap(),
        SimulationSession::from_parsed(parsed).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
    ] {
        let [AnalysisSpec::NoiseSweep(spec)] = session.analyses() else {
            panic!("missing typed noise directive");
        };
        assert_eq!(spec.sweep, AcSweep::Octave);
        assert_eq!(spec.points, 2);
        assert_eq!(spec.input_source, "i1");
        let results = noise(session.run(AnalysisRequest::Infer).unwrap(), ("OUT", "ref"));
        assert_eq!(results.len(), 5);
        assert_eq!(results[4].frequency, 32.);
        let expected = (4. * KB * T * (100. + 200.)).sqrt();
        for sample in results {
            assert_eq!(sample.contributions.len(), 2);
            assert!((sample.total_noise / expected - 1.).abs() < 1e-7);
        }
    }
}

#[test]
fn legacy_total_count_and_raw_line_requests_still_work() {
    let mut session = SimulationSession::from_netlist(RC).unwrap();
    let legacy = noise(
        session
            .run(AnalysisRequest::Noise {
                start: 1.,
                stop: 100.,
                points: 3,
                output_node: "out".into(),
                ref_node: "0".into(),
            })
            .unwrap(),
        ("out", "0"),
    );
    assert_eq!(legacy.len(), 3);
    assert_eq!(legacy[1].frequency, 10.);
    let raw = AnalysisSpec::Noise(".NOISE V(0,out) V1 DEC 1 1 100".into());
    let reversed = noise(
        session
            .run(AnalysisRequest::infer_from_specs(&[raw]))
            .unwrap(),
        ("0", "out"),
    );
    assert_eq!(reversed.len(), legacy.len());
    for (a, b) in legacy.iter().zip(reversed) {
        assert_eq!(a.frequency, b.frequency);
        assert_eq!(a.total_noise, b.total_noise);
    }
}

#[test]
fn malformed_or_unsupported_noise_cards_report_parse_errors() {
    for args in [
        "",
        "I(V1) V1 LIN 1 1 1",
        "V() V1 LIN 1 1 1",
        "V(out,) V1 LIN 1 1 1",
        "V(out,0,in) V1 LIN 1 1 1",
        "V(out 0) V1 LIN 1 1 1",
        "V(out) DEC 2 1 10",
        "V(out) V1 1 10 2",
        "V(out) V1 AC 2 1 10",
        "V(out) V1 LIN 0 1 10",
        "V(out) V1 OCT 2.5 1 10",
        "V(out) V1 DEC 2 0 10",
        "V(out) V1 LIN 2 2 1",
        "V(out) V1 LIN 2 1 {missing}",
        "V(out) V1 LIN 2 1 10 1",
    ] {
        let deck = format!("{RC}.NOISE {args}\n");
        assert!(
            matches!(infer(&deck), Err(SpicError::Parse(msg)) if msg.contains(".NOISE")),
            "{args}"
        );
    }
}

#[test]
fn invalid_source_nodes_and_excessive_sweeps_fail_inference() {
    for (extra, args, expected) in [
        ("", "V(0) V1", "distinct"),
        ("", "V(out,OUT) V1", "distinct"),
        ("", "V(missing) V1", "missing"),
        ("", "V(out,missing) V1", "missing"),
        ("R2 OUT 0 1k", "V(out) V1", "Ambiguous"),
        ("", "V(out) V2", "not found"),
        ("", "V(out) R1", "independent"),
        ("G1 aux 0 in 0 1m", "V(out) G1", "independent"),
        ("B1 aux 0 DC 1", "V(out) B1", "independent"),
        ("v1 aux 0 DC 1", "V(out) v1", "Ambiguous"),
    ] {
        let error = infer(&format!("{RC}{extra}\n.NOISE {args} DEC 1 1 10\n")).unwrap_err();
        assert!(error.to_string().contains(expected), "{args}: {error}");
    }
    for grid in ["DEC 500000 1 1k", "LIN 1000001 1 10"] {
        let deck = format!("{RC}.NOISE V(out) V1 {grid}\n");
        assert!(matches!(infer(&deck), Err(SpicError::Analysis(msg)) if msg.contains("1000000")));
    }
}
