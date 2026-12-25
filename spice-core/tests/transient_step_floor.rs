use spice_core::{
    analysis::{TransientAnalysis, TransientStartup::UseInitialConditions, TransientStepCounts},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    SpicError,
};
use std::{
    io::Write,
    ops::ControlFlow::{Break, Continue},
    process::{Command, Output, Stdio},
};

const FLOOR: f64 = 1e-13;
const STEP: f64 = 20e-9;
const STOP: f64 = 2e-6;

fn windings(k: f64) -> String {
    format!(
        "V1 in 0 1\nR1 in p 1k\nL1 p 0 1m\nR2 s 0 1k\nL2 s 0 1m\nK1 L1 L2 {k}\n.tran 20n 2u UIC"
    )
}

// Configure the underlying integrator directly, independently of CLI/session options.
fn reference(session: &SimulationSession, k: f64) -> (Vec<[f64; 5]>, TransientStepCounts) {
    let mut analysis = TransientAnalysis::new(STOP, STEP);
    analysis.timestep_controller.min_timestep = FLOOR;
    let circuit = session.circuit();
    let [p, s] = ["p", "s"].map(|name| circuit.get_node_index(name).unwrap() - 1);
    let mut rows = Vec::new();
    let mut counts = TransientStepCounts::default();
    let mut peak = [0_f64; 4];
    let flow = analysis
        .visit_window_with_counts(
            circuit,
            0.,
            None,
            UseInitialConditions,
            &mut counts,
            |point| {
                let t = point.time;
                let row = [
                    t,
                    point.voltages[p],
                    point.voltages[s],
                    point.branch_currents["l1"],
                    point.branch_currents["l2"],
                ];
                // Sum and difference modes decay with L(1±k) times each node's
                // total shunt admittance. Currents enter the first winding pins.
                let y = 1e-3 + 1e-12;
                let decay = |factor: f64| (-t / (1e-3 * y * factor)).exp();
                let a = decay(1. + k);
                let b = decay(1. - k);
                let vp = (a + b) / (2000. * y);
                let vs = (a - b) / (2000. * y);
                for (i, exact) in [vp, vs, 1e-3 - y * vp, -y * vs].into_iter().enumerate() {
                    peak[i] = peak[i].max((row[i + 1] - exact).abs());
                }
                rows.push(row);
                Ok(Continue(()))
            },
        )
        .unwrap();
    assert_eq!(flow, Continue(()));
    assert_eq!(rows.last().unwrap()[0], STOP);
    assert_eq!(rows.len(), counts.accepted + 1);
    assert!(rows[1][0] > FLOOR);
    assert!(!counts.startup_at_minimum);
    assert!(counts.startup_rejections > 0);
    assert_eq!(counts.estimate_solves, 2 * (counts.startup_rejections + 1));
    assert!(peak[0].max(peak[1]) < 4e-6, "{peak:?}");
    assert!(peak[2].max(peak[3]) < 4e-9, "{peak:?}");
    (rows, counts)
}

fn cli(options: &[&str], deck: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(options)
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

#[test]
fn winding_samples_match_the_direct_solver_in_sessions_and_csv() {
    for k in [0.9999, -0.9999] {
        let deck = windings(k);
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let (rows, expected) = reference(&session, k);
        session.set_transient_min_step(Some(FLOOR)).unwrap();
        let request = AnalysisRequest::infer_from_specs(session.analyses());
        let mut counts = TransientStepCounts::default();
        let mut index = 0;
        let flow = session
            .visit_transient_with_counts(request, &mut counts, |sample| {
                assert_eq!(
                    [
                        sample.time,
                        sample.voltages[1],
                        sample.voltages[2],
                        sample.branch_currents["l1"],
                        sample.branch_currents["l2"]
                    ],
                    rows[index]
                );
                index += 1;
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(flow, Continue(()));
        assert_eq!(index, rows.len());
        assert_eq!(counts, expected);
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient");
        };
        assert_eq!(result.time_points.len(), rows.len());
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(result.time_points[index], row[0]);
            assert_eq!(&result.voltages[index].as_slice()[1..], &row[1..3]);
        }

        let probes = k < 0.;
        let output = if probes {
            cli(
                &[
                    "--tran-probe",
                    "V(s)",
                    "--tran-min-step",
                    "1e-13",
                    "--tran-stats",
                    "--tran-probe",
                    "I(L2)",
                    "--strict",
                ],
                &deck,
            )
        } else {
            cli(&["--strict", "--tran-min-step", "1e-13"], &deck)
        };
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(output.status.success(), "{stderr}");
        if probes {
            assert!(
                stderr.contains(&format!(" accepted={} ", expected.accepted)),
                "{stderr}"
            );
            assert!(stderr.contains("startup_at_minimum=false"), "{stderr}");
        } else {
            assert!(stderr.is_empty());
        }
        let mut lines = std::str::from_utf8(&output.stdout).unwrap().lines();
        let header = if probes {
            "Time (s),V(s) (V),I(L2) (A)"
        } else {
            "Time (s),in,p,s"
        };
        assert_eq!(lines.next(), Some(header));
        for [time, p, s, _, i2] in rows {
            let actual: Vec<f64> = lines
                .next()
                .unwrap()
                .split(',')
                .map(|v| v.parse().unwrap())
                .collect();
            if probes {
                assert_eq!(actual, [time, s, i2]);
            } else {
                assert_eq!(actual, [time, 1., p, s]);
            }
        }
        assert!(lines.next().is_none());
    }
}

#[test]
fn setting_is_validated_per_request_and_can_be_reset() {
    let mut session = SimulationSession::from_netlist(&windings(0.9999)).unwrap();
    assert_eq!(session.transient_min_step(), None);
    let default = TransientAnalysis::new(STOP, STEP)
        .timestep_controller
        .min_timestep;
    session.set_transient_min_step(Some(default)).unwrap();
    for value in [0., -0., -1e-13, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let error = session.set_transient_min_step(Some(value)).unwrap_err();
        assert!(matches!(error, SpicError::Analysis(_)));
        assert_eq!(session.transient_min_step(), Some(default));
    }

    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let first = |session: &SimulationSession| {
        let mut counts = TransientStepCounts::default();
        let flow = session
            .visit_transient_with_counts(request.clone(), &mut counts, |point| {
                if point.time == 0. {
                    return Ok(Continue(()));
                }
                assert_eq!(point.time, default);
                Ok(Break(()))
            })
            .unwrap();
        assert_eq!(flow, Break(()));
        assert!(counts.startup_at_minimum);
        counts
    };
    let mut counts = first(&session);
    // The same floor exceeds the default for a shorter TSTEP.
    let short = AnalysisRequest::Transient {
        time_step: 1e-9,
        stop_time: 2e-9,
    };
    let error = session
        .visit_transient_with_counts(short, &mut counts, |_| unreachable!())
        .unwrap_err();
    assert!(error.to_string().contains("transient minimum step"));
    assert_eq!(counts, TransientStepCounts::default());
    session
        .set_transient_min_step(Some(default.next_up()))
        .unwrap();
    let error = session.run(AnalysisRequest::Infer).unwrap_err();
    assert!(error.to_string().contains("transient minimum step"));
    // The error has the line of the analysis card, but the setting is wrong.
    assert!(error.to_string().contains("Lower --tran-min-step"));
    session.run(AnalysisRequest::OperatingPoint).unwrap();
    session.set_transient_min_step(None).unwrap();
    assert_eq!(session.transient_min_step(), None);
    assert_eq!(first(&session).accepted, 1);
}

#[test]
fn explicit_maximum_preserves_the_requested_first_step() {
    let deck = windings(0.9999).replace("20n 2u UIC", "20n 20n 0 20n UIC");
    let old = cli(&["--tran-stats"], &deck);
    let new = cli(&["--tran-min-step", "1e-13", "--tran-stats"], &deck);
    assert!(old.status.success() && new.status.success());
    assert_eq!(new.stdout, old.stdout);
    assert_eq!(new.stderr, old.stderr);
    let stats = std::str::from_utf8(&new.stderr).unwrap();
    assert!(stats.contains(" accepted=1 "));
    assert!(stats.contains(" estimate_solves=0 "));
    assert!(stats.contains("startup_at_minimum=false"));
}

#[test]
fn cli_rejects_malformed_options_before_reading_a_deck() {
    let flag = "--tran-min-step";
    for args in [
        &[flag][..],
        &[flag, "-"],
        &[flag, "1e-13", flag, "1e-13", "-"],
        &[flag, "0", "-"],
        &[flag, "-1e-13", "-"],
        &[flag, "1e-500", "-"],
        &[flag, "NaN", "-"],
        &[flag, "inf", "-"],
        &[flag, "1p", "-"],
        &[flag, "1e-13", "--ac-probe", "V(p)", "-"],
        &[flag, "1e-13", "--monte-carlo", "p", "-"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty());
        assert!(std::str::from_utf8(&output.stderr).unwrap().contains(flag));
    }
}

#[test]
fn cli_requires_one_transient_and_rejects_oversize_before_any_output() {
    for spec in [
        "",
        ".op",
        ".ac lin 2 1 2",
        ".tran 1 2\n.tran 1 3",
        ".tran 1 2\n.op",
        ".tran 1 2\n.meas tran peak MAX V(p)",
        ".tran 1 2\n.four 1 V(p)",
        ".tran 1 2\n.control\nrun\n.endc",
    ] {
        let deck = format!("V1 p 0 1\nR1 p 0 1k\n{spec}");
        let output = cli(&["--tran-min-step", "1e-13"], &deck);
        assert_eq!(output.status.code(), Some(1), "{spec}: {output:?}");
        assert!(output.stdout.is_empty());
        let error = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            error.contains("--tran-min-step") || error.contains(".CONTROL"),
            "{spec}: {error}"
        );
    }
    for extra in [
        &[][..],
        &["--tran-stats"],
        &["--tran-probe", "V(p)"],
        &["--tran-stats", "--tran-probe", "V(p)"],
    ] {
        let output = cli(
            &[&["--tran-min-step", "21e-12"][..], extra].concat(),
            &windings(0.9999),
        );
        assert_eq!(output.status.code(), Some(1), "{extra:?}: {output:?}");
        assert!(output.stdout.is_empty());
        let error = std::str::from_utf8(&output.stderr).unwrap();
        assert!(error.contains("transient minimum step"), "{error}");
        assert!(!error.contains("attempted="));
    }
}

#[test]
fn a_late_failure_keeps_accepted_probe_rows_and_stats() {
    let deck = "B1 out 0 V={1/(2-TIME)}\nR1 out 0 1k\n.tran 1 2 1 1";
    let args = &["--tran-probe", "V(out)", "--tran-stats"][..];
    let old = cli(args, deck);
    let lowered = cli(&[args, &["--tran-min-step", "1e-13"]].concat(), deck);
    assert_eq!(lowered.status.code(), Some(1));
    // A lower bound allows more accepted samples approaching the pole.
    // The first saved sample is at 1 s, so each accepted step has a row.
    let csv = std::str::from_utf8(&lowered.stdout).unwrap();
    let rows = csv.lines().skip(1).count();
    assert!(
        rows > std::str::from_utf8(&old.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .count()
    );
    for line in csv.lines().skip(1) {
        let (t, v) = line.split_once(',').unwrap();
        assert!((1.0..2.0).contains(&t.parse::<f64>().unwrap()));
        assert!(v.parse::<f64>().unwrap().is_finite());
    }
    let diagnostic = std::str::from_utf8(&lowered.stderr).unwrap();
    assert_eq!(
        diagnostic.lines().last(),
        std::str::from_utf8(&old.stderr).unwrap().lines().last()
    );
    assert!(
        diagnostic.contains(&format!(" accepted={rows} ")) && diagnostic.contains("B1"),
        "{diagnostic}"
    );
}

#[test]
fn a_session_report_uses_the_configured_floor() {
    let deck = format!("{}\n.meas tran early FIND V(s) AT=20p", windings(0.9999));
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let mut read = |floor| {
        session.set_transient_min_step(floor).unwrap();
        let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a measurement");
        };
        results[0].value
    };
    let coarse = read(None);
    let fine = read(Some(FLOOR));
    assert!((coarse - 0.083328).abs() < 2e-6);
    assert!((fine - 0.090630).abs() < 4e-6);
    assert_eq!(read(None), coarse);
}
