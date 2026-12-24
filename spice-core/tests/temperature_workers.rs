//! Temperature workers must preserve the live serial sweep's grid, bias and errors.
use spice_core::{
    analysis::{DCAnalysis, StepResult, StepType},
    engine::{AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession},
    parser::{parse_netlist_full, parse_prepared_netlist},
};
use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn prepared(deck: &str) -> SimulationSession {
    let typed = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(typed).unwrap()
}

fn cli(deck: &str, workers: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(["--strict", "--workers", workers, "-"])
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

fn sweep(
    session: &mut SimulationSession,
    request: AnalysisRequest,
    bounds: (f64, f64),
    expected: &[f64],
) -> StepResult {
    let mut serial: Option<StepResult> = None;
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::ParameterSweep {
            nodes,
            start,
            stop,
            result,
        } = session.run(request.clone()).unwrap()
        else {
            panic!("expected a temperature sweep");
        };
        assert_eq!(nodes, session.node_names());
        assert_eq!((start, stop), bounds);
        assert!(matches!(result.step_type, StepType::Temp));
        assert_eq!(result.step_values.len(), expected.len());
        assert_eq!(result.node_voltages.len(), expected.len());
        for (i, temperature) in expected.iter().enumerate() {
            assert_eq!(result.step_values[i].to_bits(), temperature.to_bits());
            let row = &result.node_voltages[i];
            assert_eq!(row.len(), nodes.len());
            if let Some(reference) = &serial {
                for (a, b) in row.iter().zip(&reference.node_voltages[i]) {
                    assert_eq!(a.to_bits(), b.to_bits(), "trial {i} at {temperature} °C");
                }
            }
        }
        serial.get_or_insert(result);
    }
    serial.unwrap()
}

#[test]
fn repeated_list_keeps_signed_zero_local_models_and_switch_transitions() {
    let deck = ".param nominal=1p tc=3.9083m setpoint=35
.temp {setpoint}
It 0 t 1m
Rt t 0 100 alloy
.model alloy R(TNOM=0 TC1={tc} TC2=-577.5n)
Vdd vdd 0 1
S1 vdd trip t 0 SW1
Rload trip 0 1k
.model SW1 SW(RON=10 ROFF=1meg VT=.105)
Isi 0 si 1m
Dsi si 0 DM
.model DM D(IS={nominal} EG=1.11)
Xge ge cell
.subckt cell n
I1 0 n 1m
D1 n 0 DM
.model DM D(IS={nominal*2} N=1.2 EG=.67)
.ends
.step temp list 85 -40 -0 +0 0.1 0.2 85 35
.op";
    let mut session = prepared(deck);
    let grid = [85., -40., -0., 0., 0.1, 0.2, 85., 35.];
    let result = sweep(&mut session, AnalysisRequest::Infer, (85., 35.), &grid);
    assert_eq!(session.circuit().ambient_temperature_c(), Some(35.));
    for (t, row) in grid.into_iter().zip(result.node_voltages) {
        let v = |name| row[session.circuit().get_node_index(name).unwrap() - 1];
        let resistance = 100. * (1. + t * (3.9083e-3 - 577.5e-9 * t));
        let sensor = 1e-3 / (1. / resistance + 1e-12);
        let switch = if sensor > 0.105 { 10. } else { 1e6 };
        assert!((v("t") - sensor).abs() < 1e-12);
        assert!((v("trip") - 1. / (1. + switch * (1e-3 + 1e-12))).abs() < 1e-11);
        // The two scopes deliberately use the same model name.
        let vt = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
        let ratio = (t + 273.15) / 300.15;
        for (node, is, n, eg) in [("si", 1e-12, 1., 1.11), ("ge", 2e-12, 1.2, 0.67)] {
            let scaled = is * ratio.powf(3. / n) * (eg * (1. - 1. / ratio) / (n * vt)).exp();
            let expected = n * vt * ratio * (1e-3 / scaled).ln_1p();
            assert!((v(node) - expected).abs() < 1e-7, "{node} at {t}");
        }
    }
    let serial = cli(deck, "1");
    assert!(
        serial.status.success() && !serial.stdout.is_empty(),
        "{serial:?}"
    );
    assert_eq!(cli(deck, "4"), serial);
}

#[test]
fn descending_steps_and_fixed_requests_respect_ambient_and_live_edits() {
    // The model would have negative resistance if rebound at the default 27 °C.
    let deck = ".param setpoint=95 alpha=.02
.temp {setpoint}
I1 0 out 1m
R1 out 0 1k native
.model native R(TNOM=100 TC1={alpha})
.step temp 90.3 89.85 -100m";
    for mut session in [
        prepared(deck),
        SimulationSession::from_parsed(parse_netlist_full(deck).unwrap()).unwrap(),
    ] {
        let decimal = [90.3, 90.2, 90.1, 90., 89.9];
        let fixed = [120., 110., 100., 90., 80.];
        let request = AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Temperature,
            start: 120.,
            stop: 80.,
            points: 5,
        };
        for nominal in [1000., 2000.] {
            if nominal == 2000. {
                let resistor = &mut session.circuit_mut().elements_mut()[1];
                resistor.set_value(nominal);
                resistor.set_temperature(85.);
            }
            for result in [
                sweep(
                    &mut session,
                    AnalysisRequest::Infer,
                    (90.3, 89.85),
                    &decimal,
                ),
                sweep(&mut session, request.clone(), (120., 80.), &fixed),
            ] {
                for (t, row) in result.step_values.into_iter().zip(result.node_voltages) {
                    let resistance = nominal * (1. + (t - 100.) * 0.02);
                    assert!((row[0] - 1e-3 / (1. / resistance + 1e-12)).abs() < 1e-11);
                }
            }
            assert_eq!(session.circuit().ambient_temperature_c(), Some(95.));
        }
        assert_eq!(session.circuit().elements()[1].get_temperature(), 85.);
    }
}

#[test]
fn first_trial_failure_wins_but_the_whole_grid_is_validated_first() {
    for (tail, expected) in [
        ("-50 -273", "Rhot"),
        ("-273 -50", "D1"),
        ("-50 -274", "absolute zero"),
    ] {
        let deck = format!(
            "I1 0 d 1m
D1 d 0 DM
.model DM D(IS=1p)
V1 in 0 1
Rhot in out 1k TC1=.02
R2 out 0 1k
.temp 55
.step temp list 35 40 25 50 12 5 20 {tail}"
        );
        let mut session = prepared(&deck);
        let nominal = DCAnalysis::new().run(session.circuit()).unwrap();
        let serial = cli(&deck, "1");
        assert!(
            !serial.status.success() && serial.stdout.is_empty(),
            "{serial:?}"
        );
        assert_eq!(cli(&deck, "4"), serial);
        for workers in [1, 4] {
            session.set_sweep_workers(workers).unwrap();
            let error = session.run(AnalysisRequest::Infer).unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
            assert_eq!(
                String::from_utf8_lossy(&serial.stderr),
                // The command also names the source of a line.
                format!("spicecraft: {error}\n").replace("error: line ", "error: <stdin>:")
            );
            assert_eq!(session.circuit().ambient_temperature_c(), Some(55.));
            assert_eq!(DCAnalysis::new().run(session.circuit()).unwrap(), nominal);
        }
    }
}
