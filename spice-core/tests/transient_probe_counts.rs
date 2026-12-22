use spice_core::{
    analysis::TransientStepCounts,
    engine::{AnalysisRequest, SimulationSession},
    export::{
        write_ac_probe_csv, write_csv, write_transient_csv_with_counts, write_transient_probe_csv,
        write_transient_probe_csv_with_counts,
    },
};
use std::io::{self, Write};

const WINDOW: &str = "V1 out 0 1\nR1 out 0 1k\n.tran 1 6 3 1";

#[test]
fn all_nodes_stream_the_ordinary_csv_including_escaped_names() {
    for timing in ["1 6 3 1", "1n 5n 2n 1n UIC"] {
        let mut session = SimulationSession::from_netlist(&format!(
            "V1 a,b 0 1\nR1 a,b Tap\"1 1k\nC1 Tap\"1 0 1n\n.tran {timing}"
        ))
        .unwrap();
        let mut expected = Vec::new();
        write_csv(&mut expected, &session.run(AnalysisRequest::Infer).unwrap()).unwrap();
        assert!(expected.starts_with(b"Time (s),\"a,b\",\"Tap\"\"1\"\n"));
        let mut actual = Vec::new();
        let mut counts = TransientStepCounts::default();
        write_transient_csv_with_counts(&mut actual, &session, &mut counts).unwrap();
        assert_eq!(actual, expected);
        let retained = std::str::from_utf8(&actual)
            .unwrap()
            .lines()
            .skip(1)
            .count();
        assert!(counts.accepted > retained);
    }
}

#[test]
fn probes_preserve_the_window_and_count_work_before_it() {
    let session = SimulationSession::from_netlist(WINDOW).unwrap();
    let expressions = ["V(0,out)", "I(v1)"];
    let mut expected = Vec::new();
    write_transient_probe_csv(&mut expected, &session, &expressions).unwrap();
    let mut actual = Vec::new();
    let mut counts = TransientStepCounts::default();
    write_transient_probe_csv_with_counts(&mut actual, &session, &expressions, &mut counts)
        .unwrap();
    assert_eq!(actual, expected);
    let lines = std::str::from_utf8(&actual)
        .unwrap()
        .lines()
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 5);
    assert!(lines[1].starts_with("3e0,-1e0,"));
    assert_eq!((counts.attempted, counts.accepted), (6, 6));
}

#[test]
fn broken_pipe_stops_at_the_first_retained_sample() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            panic!("writer must not be flushed after failure")
        }
    }
    let session = SimulationSession::from_netlist(WINDOW).unwrap();
    let mut counts = TransientStepCounts::default();
    for probes in [true, false] {
        let result = if probes {
            write_transient_probe_csv_with_counts(&mut Closed, &session, &["V(out)"], &mut counts)
        } else {
            write_transient_csv_with_counts(&mut Closed, &session, &mut counts)
        };
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert_eq!((counts.attempted, counts.accepted), (3, 3));
    }
}

#[test]
fn rejected_requests_clear_old_counts_without_starting_or_writing() {
    let valid = SimulationSession::from_netlist(WINDOW).unwrap();
    let mut bytes = Vec::new();
    let mut counts = TransientStepCounts::default();
    for expressions in [&[][..], &["V(missing)"], &["V(out)", "v(OUT)"]] {
        counts.accepted = 7;
        counts.startup_at_minimum = true;
        assert!(write_transient_probe_csv_with_counts(
            &mut bytes,
            &valid,
            expressions,
            &mut counts
        )
        .is_err());
        assert_eq!(counts, TransientStepCounts::default());
    }
    for extra in [
        ".op",
        ".tran 1 2",
        ".step param k 1 2 1",
        ".meas tran peak max v(out)",
        ".four 1 v(out)",
        ".control\nrun\n.endc",
    ] {
        let session = SimulationSession::from_netlist(&format!("{WINDOW}\n{extra}")).unwrap();
        counts.attempted = 7;
        assert!(write_transient_csv_with_counts(&mut bytes, &session, &mut counts).is_err());
        assert_eq!(counts, TransientStepCounts::default());
        counts.attempted = 7;
        assert!(write_transient_probe_csv_with_counts(
            &mut bytes,
            &session,
            &["V(out)"],
            &mut counts
        )
        .is_err());
        assert_eq!(counts, TransientStepCounts::default());
    }
    assert!(bytes.is_empty());
}

#[test]
fn streaming_cannot_hide_a_deferred_analysis_error() {
    let mut bytes = Vec::new();
    let mut counts = TransientStepCounts::default();
    let session =
        SimulationSession::from_netlist(&format!(".param k=1\n{WINDOW}\n.ac bad")).unwrap();
    counts.accepted = 7;
    let error = write_transient_csv_with_counts(&mut bytes, &session, &mut counts).unwrap_err();
    assert!(error.to_string().contains(".AC"));
    assert_eq!(counts, TransientStepCounts::default());
    counts.attempted = 7;
    let error =
        write_transient_probe_csv_with_counts(&mut bytes, &session, &["V(out)"], &mut counts)
            .unwrap_err();
    assert!(error.to_string().contains(".AC"));
    assert_eq!(counts, TransientStepCounts::default());

    let session =
        SimulationSession::from_netlist(".param k=1\nV1 out 0 AC 1\n.ac lin 2 1 2\n.tran bad")
            .unwrap();
    let error = write_ac_probe_csv(&mut bytes, &session, &["VM(out)"]).unwrap_err();
    assert!(error.to_string().contains(".TRAN"));
    assert!(bytes.is_empty());
}

#[test]
fn a_late_invalid_probe_keeps_the_prefix_and_counts_the_accepted_step() {
    let session = SimulationSession::from_netlist(
        "V1 a 0 PWL(0 0 1 1e308)\nV2 b 0 PWL(0 0 1 -1e308)\n.tran 1 1",
    )
    .unwrap();
    let mut bytes = Vec::new();
    let mut counts = TransientStepCounts::default();
    let error =
        write_transient_probe_csv_with_counts(&mut bytes, &session, &["V(a,b)"], &mut counts)
            .unwrap_err();
    assert!(error.to_string().contains("sample 1"));
    assert_eq!(bytes, b"Time (s),\"V(a,b) (V)\"\n0e0,0e0\n");
    assert_eq!((counts.attempted, counts.accepted), (1, 1));
}

#[test]
fn all_nodes_keep_the_prefix_and_rejections_on_late_solver_failure() {
    let session =
        SimulationSession::from_netlist("B1 out 0 V={1/(2-TIME)}\nR1 out 0 1k\n.tran 1 2 1 1")
            .unwrap();
    let mut bytes = Vec::new();
    let mut counts = TransientStepCounts::default();
    let error = write_transient_csv_with_counts(&mut bytes, &session, &mut counts).unwrap_err();
    assert!(error.to_string().contains("B1"));
    assert!(bytes.starts_with(b"Time (s),out\n1e0,"));
    assert!(bytes.ends_with(b"\n"));
    assert!(counts.accepted > 0 && counts.rejected() > 0);
}
