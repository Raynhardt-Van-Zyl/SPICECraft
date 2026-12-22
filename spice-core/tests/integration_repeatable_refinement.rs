use spice_core::{
    analysis::{ACAnalysis, MonteCarloAnalysis},
    engine::SimulationSession,
};

// The floating sources force refinement to resolve the shunt current at ref.
// Refinement recomputes every row, including the independent differential
// amplifier. Both pairs cancel exactly, leaving the 1 nV input at f.
const DECK: &str = "Vg g ref .4 AC .4
Rref ref 0 100
Vx a ref .2 AC .2
V1 b 0 1 AC 1
V2 c 0 1 AC 1
V3 d 0 .14 AC .14
V4 e 0 .14 AC .14
V5 f 0 1n AC 1n
B1 out 0 V={1e8*(V(b)-V(c)+V(d)-V(e))+V(f)}";

#[test]
fn identical_trials_have_identical_yield_at_the_inclusive_limit() {
    let mut session = SimulationSession::from_netlist(DECK).unwrap();
    let study = MonteCarloAnalysis::new().with_runs(32).with_tolerance(0.);
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let result = session
            .run_seeded_monte_carlo(&study, "out", Some(1e-9), 5)
            .unwrap();
        assert_eq!(result.voltages, [1e-9; 32]);
        assert_eq!(result.summary.yield_percent, 100.);
    }
}

#[test]
fn purely_real_frequency_independent_drive_remains_identical_after_refinement() {
    let session = SimulationSession::from_netlist(DECK).unwrap();
    let circuit = session.circuit();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for sample in ACAnalysis::new(1., 100., 32).run(circuit).unwrap() {
        assert_eq!(sample.voltages[out].re, 1e-9);
        assert_eq!(sample.voltages[out].im, 0.);
    }
}
