use spice_core::{
    analysis::MonteCarloAnalysis,
    circuit::{elements::VT, Circuit, Element, ElementState, ElementType},
    engine::SimulationSession,
    parser::{parse_netlist, parse_prepared_netlist},
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{any::Any, cell::Cell, rc::Rc};

const DIVIDER: &str = "V1 in 0 10\nRup in out 1k\nRdown out 0 1k\n";

// The first six SplitMix64 outputs from seed 0, converted to multipliers at ±10%.
const SCALE: [f64; 6] = [
    1.0766621616427285,
    0.986305599409702,
    0.9052867543185196,
    1.0941763956307657,
    0.9212693383134425,
    0.9654651528436251,
];

fn values(circuit: &Circuit) -> Vec<f64> {
    circuit.elements().iter().map(|e| e.get_value()).collect()
}

#[test]
fn signed_divider_draws_replay_in_order_with_identical_statistics() {
    let deck = DIVIDER.replace("V1 in 0", "V1 0 in");
    let mut circuit = parse_netlist(&deck).unwrap();
    let analysis = MonteCarloAnalysis::new().with_runs(23);
    let direct = analysis
        .run_seeded(&mut circuit, "out", Some(-5.), 0)
        .unwrap();
    assert_eq!(direct.seed, 0);
    assert_eq!(direct.tolerance, 0.1);
    assert_eq!(direct.limit, Some(-5.));
    assert_eq!(direct.voltages.len(), 23);
    for (trial, draw) in SCALE.as_chunks::<3>().0.iter().enumerate() {
        let (v, up, down) = (-10. * draw[0], 1e3 * draw[1], 1e3 * draw[2]);
        let expected = (v / up) / (up.recip() + down.recip() + 1e-12);
        assert!((direct.voltages[trial] - expected).abs() < 1e-11);
    }
    let summary = &direct.summary;
    let mean = direct.voltages.iter().sum::<f64>() / 23.;
    let variance = direct
        .voltages
        .iter()
        .map(|v| (v - mean).powi(2))
        .sum::<f64>()
        / 23.;
    let passing = direct.voltages.iter().filter(|&&v| v <= -5.).count();
    assert_eq!(summary.runs, 23);
    assert_eq!(summary.output_name, "out");
    assert!((summary.mean - mean).abs() < 1e-13);
    assert!((summary.std_dev - variance.sqrt()).abs() < 1e-13);
    assert_eq!(summary.yield_percent, passing as f64 / 23. * 100.);
    assert_eq!(
        summary.histogram.iter().map(|bin| bin.count).sum::<usize>(),
        23
    );

    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    for workers in [1, 2, 4, 4] {
        session.set_sweep_workers(workers).unwrap();
        let result = session
            .run_seeded_monte_carlo(&analysis, "out", Some(-5.), 0)
            .unwrap();
        assert_eq!(result, direct);
        assert_eq!(values(session.circuit()), [10., 1e3, 1e3]);
    }

    let short = analysis.with_runs(2);
    let prefix = session
        .run_seeded_monte_carlo(&short, "out", None, 0)
        .unwrap();
    assert_eq!(prefix.voltages, direct.voltages[..2]);
    let other = session
        .run_seeded_monte_carlo(&short, "out", None, u64::MAX)
        .unwrap();
    assert_ne!(other.voltages, prefix.voltages);
}

#[test]
fn current_polarity_and_nonlinear_bias_change_but_gain_and_model_stay_fixed() {
    // Each trial draws in I, D, E order. The latter two slots stay fixed.
    let deck = "I1 d 0 -1m\nD1 d 0 dm\nE1 out 0 0 d 3\n.MODEL dm D(IS=1p)";
    let mut session = SimulationSession::from_netlist_strict(deck, "diode.cir").unwrap();
    // Multiple trials per job require fresh bias and restoration between draws.
    let analysis = MonteCarloAnalysis::new().with_runs(41);
    let mut reference = None;
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let result = session
            .run_seeded_monte_carlo(&analysis, "out", None, 0)
            .unwrap();
        for (v, draw) in result.voltages.iter().zip(SCALE.as_chunks::<3>().0) {
            let expected = -3. * VT * (1e-3 * draw[0] / 1e-12).ln_1p();
            assert!((v - expected).abs() < 3e-7, "{v} vs {expected}");
        }
        assert_eq!(session.circuit().elements()[0].get_value(), -1e-3);
        if let Some(serial) = &reference {
            assert_eq!(&result, serial);
        } else {
            reference = Some(result);
        }
    }
}

#[test]
fn first_invalid_draw_wins_and_the_live_circuit_survives() {
    // At ±200%, seed 26 permits the first divider, then makes Rdown
    // negative in trial 1 and Rup negative in trial 2.
    let mut session = SimulationSession::from_netlist(DIVIDER).unwrap();
    let invalid = MonteCarloAnalysis::new().with_runs(4).with_tolerance(2.);
    for workers in [1, 2, 4] {
        session.set_sweep_workers(workers).unwrap();
        let error = session
            .run_seeded_monte_carlo(&invalid, "out", None, 26)
            .unwrap_err();
        assert!(
            matches!(error, SpicError::Analysis(ref message) if message.contains("reverses the sign") && message.contains("Rdown")),
            "{error}"
        );
        assert_eq!(values(session.circuit()), [10., 1e3, 1e3]);
        let prefix = MonteCarloAnalysis::new().with_runs(1).with_tolerance(2.);
        let result = session
            .run_seeded_monte_carlo(&prefix, "out", None, 26)
            .unwrap();
        assert_eq!(result.voltages.len(), 1);
    }
}

#[test]
fn singular_solver_errors_and_preflight_errors_keep_their_identity() {
    let mut session = SimulationSession::from_netlist("V1 out 0 1\nV2 out 0 1").unwrap();
    let analysis = MonteCarloAnalysis::new().with_runs(3);
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        assert!(matches!(
            session.run_seeded_monte_carlo(&analysis, "out", None, 42),
            Err(SpicError::SingularMatrix)
        ));
        assert_eq!(values(session.circuit()), [1., 1.]);
        assert!(
            matches!(session.run_seeded_monte_carlo(&analysis, "missing", None, 42),
                         Err(SpicError::NodeNotFound(node)) if node == "missing")
        );
        assert!(
            matches!(session.run_seeded_monte_carlo(&analysis, "out", Some(f64::NAN), 42),
                         Err(SpicError::Analysis(message)) if message.contains("limit"))
        );
        for tolerance in [-0.1, f64::NAN, f64::INFINITY] {
            let bad = MonteCarloAnalysis::new().with_tolerance(tolerance);
            assert!(
                matches!(session.run_seeded_monte_carlo(&bad, "out", None, 42),
                             Err(SpicError::Analysis(message)) if message.contains("tolerance"))
            );
        }
        for runs in [0, usize::MAX] {
            let bad = MonteCarloAnalysis::new().with_runs(runs);
            assert!(matches!(
                session.run_seeded_monte_carlo(&bad, "out", None, 42),
                Err(SpicError::Analysis(_))
            ));
        }
    }
}

#[test]
fn caller_edits_override_the_prepared_origin() {
    let mut session = SimulationSession::from_netlist("V1 out 0 1").unwrap();
    session.set_sweep_workers(4).unwrap();
    session.circuit_mut().elements_mut()[0].set_value(7.);
    let analysis = MonteCarloAnalysis::new().with_runs(3).with_tolerance(0.);
    let result = session
        .run_seeded_monte_carlo(&analysis, "out", Some(7.), 0)
        .unwrap();
    assert_eq!(result.voltages, [7.; 3]);
    assert_eq!(result.summary.yield_percent, 100.);
    assert_eq!(values(session.circuit()), [7.]);
}

// The custom stamp is deliberately thread-local and fails on its second draw.
struct Probe {
    value: f64,
    stamps: Rc<Cell<usize>>,
}

impl Element for Probe {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }
    fn get_nodes(&self) -> Vec<usize> {
        vec![1, 0]
    }
    fn get_name(&self) -> &str {
        "Rprobe"
    }
    fn stamp_dc(&self, eq: &mut EquationSystem) {
        let trial = self.stamps.get();
        self.stamps.set(trial + 1);
        assert_eq!(self.value, 10. * SCALE[trial]);
        eq.add_matrix(0, 0, 1.);
        eq.add_rhs(0, if trial == 1 { f64::NAN } else { self.value });
    }
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}
    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_value(&self) -> f64 {
        self.value
    }
    fn set_value(&mut self, value: f64) {
        self.value = value;
    }
}

#[test]
fn custom_stamps_run_serially_and_restore_the_original_value_on_failure() {
    let stamps = Rc::new(Cell::new(0));
    let mut circuit = Circuit::new("custom");
    assert_eq!(circuit.get_or_create_node("out"), 1);
    circuit.add_element(Box::new(Probe {
        value: 10.,
        stamps: stamps.clone(),
    }));
    let mut session = SimulationSession::new(circuit, vec![]);
    session.set_sweep_workers(4).unwrap();
    let analysis = MonteCarloAnalysis::new().with_runs(4);
    let result = session.run_seeded_monte_carlo(&analysis, "out", None, 0);
    assert!(matches!(result, Err(SpicError::Solver(_))));
    assert_eq!(stamps.get(), 2);
    assert_eq!(values(session.circuit()), [10.]);
}
