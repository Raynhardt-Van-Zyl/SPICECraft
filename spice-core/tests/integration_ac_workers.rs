use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, ACSweepMode, SweepExecutor},
    circuit::{
        elements::{Capacitor, Resistor, VoltageSource, VT},
        Circuit, Element, ElementState, ElementType,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{any::Any, cell::RefCell, f64::consts::TAU, rc::Rc, thread};

// A caller can retain thread-local device state. Only the completed matrix
// may cross the worker boundary.
struct ProbeCapacitor {
    capacitor: Capacitor,
    caller: thread::ThreadId,
    stamps: Rc<RefCell<Vec<f64>>>,
}

impl Element for ProbeCapacitor {
    fn element_type(&self) -> ElementType {
        ElementType::Capacitor
    }

    fn get_nodes(&self) -> Vec<usize> {
        self.capacitor.get_nodes()
    }

    fn get_name(&self) -> &str {
        self.capacitor.get_name()
    }

    fn stamp_dc(&self, _: &mut EquationSystem) {
        assert_eq!(thread::current().id(), self.caller);
        assert!(
            self.stamps.borrow().is_empty(),
            "bias repeated during sweep"
        );
    }

    fn stamp_ac(&self, equations: &mut ComplexEquationSystem, omega: f64) {
        assert_eq!(thread::current().id(), self.caller);
        self.stamps.borrow_mut().push(omega);
        self.capacitor.stamp_ac(equations, omega);
    }

    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {
        unreachable!()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn add_probe(circuit: &mut Circuit, node: usize, value: f64) -> Rc<RefCell<Vec<f64>>> {
    let stamps = Rc::new(RefCell::new(Vec::new()));
    circuit.add_element(Box::new(ProbeCapacitor {
        capacitor: Capacitor::new("Cprobe", node, 0, value),
        caller: thread::current().id(),
        stamps: Rc::clone(&stamps),
    }));
    stamps
}

#[test]
fn nonlinear_bias_and_ordered_stamps_stay_on_the_caller_thread() {
    let mut circuit =
        parse_netlist("Vdrive a 0 DC 0.5 AC 0.75 -37\nD1 a 0 D\n.MODEL D D(IS=1e-14)\n").unwrap();
    let a = circuit.get_node_index("a").unwrap();
    let stamps = add_probe(&mut circuit, a, 47e-9);
    let workers = SweepExecutor::new(2).unwrap();
    let results = ACAnalysis::new(0., 1600., 17)
        .with_sweep_mode(ACSweepMode::Linear)
        .run_with_executor(&circuit, &workers)
        .unwrap();

    let drive = Complex64::from_polar(0.75, (-37_f64).to_radians());
    let conductance = 1e-14 * (0.5 / VT).exp() / VT;
    assert_eq!(results.len(), 17);
    assert_eq!(stamps.borrow().len(), results.len());
    for (i, sample) in results.iter().enumerate() {
        assert_eq!(sample.frequency, 100. * i as f64);
        assert_eq!(sample.omega, TAU * sample.frequency);
        assert_eq!(stamps.borrow()[i], sample.omega);
        let admittance = Complex64::new(conductance + 1e-12, sample.omega * 47e-9);
        assert!((sample.voltages[a - 1] - drive).norm() < 1e-12);
        assert!((sample.branch_currents["vdrive"] + drive * admittance).norm() < 1e-12);
    }
}

#[test]
fn sparse_sweep_preserves_serial_grid_and_complex_outputs() {
    let mut circuit = Circuit::new("parallel RC loads");
    let input = circuit.get_or_create_node("in");
    circuit.add_element(Box::new(VoltageSource::ac("Vin", input, 0, 1., 45.)));
    // Exceed the default sparse threshold of 100 unknowns.
    for i in 1..=100 {
        let node = circuit.get_or_create_node(&format!("out{i}"));
        circuit.add_element(Box::new(Resistor::new(format!("R{i}"), input, node, 1e3)));
        circuit.add_element(Box::new(Capacitor::new(
            format!("C{i}"),
            node,
            0,
            i as f64 * 1e-9,
        )));
    }
    let sweep = ACAnalysis::new(10., 1e5, 9);
    let expected = sweep.run(&circuit).unwrap();
    let workers = SweepExecutor::new(2).unwrap();
    let actual = sweep.run_with_executor(&circuit, &workers).unwrap();
    assert_eq!(actual.len(), expected.len());
    for (a, b) in actual.iter().zip(expected) {
        assert_eq!(a.frequency, b.frequency);
        assert_eq!(a.omega, b.omega);
        assert!((&a.voltages - b.voltages).norm() < 1e-12);
        assert!((a.branch_currents["vin"] - b.branch_currents["vin"]).norm() < 1e-12);
    }
}

#[test]
fn custom_storage_in_a_sparse_rl_bank_still_stamps_each_frequency_on_the_caller() {
    let mut deck = String::from("V1 in 0 AC 1\n");
    // The drive and 49 output voltages plus 50 branches reach 100 unknowns.
    for i in 0..49 {
        deck.push_str(&format!("L{i} in n{i} 2m\nR{i} n{i} 0 1k\n"));
    }
    let mut circuit = parse_netlist(&deck).unwrap();
    let node = circuit.get_node_index("n0").unwrap();
    let stamps = add_probe(&mut circuit, node, 1e-6);
    let results = ACAnalysis::new(100., 500., 5)
        .with_sweep_mode(ACSweepMode::Linear)
        .run_with_executor(&circuit, &SweepExecutor::new(3).unwrap())
        .unwrap();
    assert_eq!(stamps.borrow().len(), results.len());
    for (row, omega) in results.iter().zip(stamps.borrow().iter()) {
        assert_eq!(*omega, row.omega);
        let load = Complex64::new(1e-3 + 1e-12, row.omega * 1e-6);
        let expected = load / (1. + Complex64::i() * row.omega * 2e-3 * load);
        assert!((row.branch_currents["l0"] - expected).norm() < 1e-12);
    }
}

#[test]
fn inferred_octaves_preserve_the_grid_and_skip_unneeded_singular_dc_bias() {
    let mut session =
        SimulationSession::from_netlist("V1 a 0 AC 1\nL1 a 0 1m\n.AC OCT 1 100 1800\n").unwrap();
    session.set_sweep_workers(2).unwrap();
    let RunOutput::Ac {
        points, results, ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected AC results")
    };
    let grid = [100., 200., 400., 800., 1600.];
    assert_eq!(points, grid.len());
    assert_eq!(results.len(), points);
    for (sample, frequency) in results.iter().zip(grid) {
        assert_eq!(sample.frequency, frequency);
        let current = Complex64::new(0., -1. / (TAU * frequency * 1e-3));
        assert!((sample.branch_currents["l1"] - current).norm() < 1e-12);
        assert!((sample.branch_currents["v1"] + current + 1e-12).norm() < 1e-12);
    }
}

#[test]
fn first_frequency_error_is_deterministic_and_stops_later_batches() {
    let mut circuit = Circuit::new("overflow at 3 Hz");
    let out = circuit.get_or_create_node("out");
    // 2πfC first overflows at 3 Hz. All later frequencies also fail.
    let stamps = add_probe(&mut circuit, out, 1e307);
    let sweep = ACAnalysis::new(1., 1000., 1000).with_sweep_mode(ACSweepMode::Linear);
    let serial = sweep.run(&circuit).unwrap_err();
    assert!(matches!(&serial, SpicError::Solver(message) if message.contains("3 Hz")));
    assert_eq!(stamps.borrow().len(), 3);
    let workers = SweepExecutor::new(2).unwrap();
    for _ in 0..4 {
        stamps.borrow_mut().clear();
        let error = sweep.run_with_executor(&circuit, &workers).unwrap_err();
        assert_eq!(error.to_string(), serial.to_string());
        // Only the batch with the first failing point may be stamped ahead.
        assert!((3..3 + workers.workers()).contains(&stamps.borrow().len()));
    }
}

#[test]
fn ac_visitor_break_stops_at_the_caller_and_never_stamps_another_batch() {
    use std::ops::ControlFlow::{Break, Continue};
    for workers in [1, 3] {
        let mut session =
            SimulationSession::from_netlist("V1 in 0 AC 1\nR1 in out 1k\n.AC LIN 13 100 1300")
                .unwrap();
        let out = session.circuit().get_node_index("out").unwrap();
        let stamps = add_probe(session.circuit_mut(), out, 1e-6);
        session.set_sweep_workers(workers).unwrap();
        let request = AnalysisRequest::infer_from_specs(session.analyses());
        let caller = thread::current().id();
        let delivered = Rc::new(RefCell::new(Vec::new()));
        let flow = session
            .visit_ac(request, |point| {
                assert_eq!(thread::current().id(), caller);
                delivered.borrow_mut().push(point.frequency);
                Ok(if point.frequency == 400. {
                    Break(())
                } else {
                    Continue(())
                })
            })
            .unwrap();
        assert_eq!(flow, Break(()));
        assert_eq!(&*delivered.borrow(), &[100., 200., 300., 400.]);
        assert_eq!(stamps.borrow().len(), if workers == 1 { 4 } else { 6 });
    }
}
