//! Sparse transient cache coverage, including variable coefficients and failed trials.
use super::*;
use crate::{
    circuit::{elements::Resistor, Element, ElementType},
    solver::sparse_solver::take_factorization_counts,
    stamping::{ComplexEquationSystem, EquationSystem},
};
use std::{any::Any, cell::RefCell, rc::Rc, time::Instant};

fn filters(n: usize) -> Circuit {
    let mut circuit = Circuit::new("Parallel RLC filters");
    let input = circuit.get_or_create_node("in");
    circuit.add_element(Box::new(VoltageSource::dc("Vin", input, 0, 1.)));
    // The input and its branch take two unknowns. Each filter adds
    // an output voltage and a signed current through its inductor.
    for i in 0..(n - 2) / 2 {
        let output = circuit.get_or_create_node(&format!("out{i}"));
        let (p, m) = if i % 2 == 0 {
            (input, output)
        } else {
            (output, input)
        };
        circuit.add_element(Box::new(Inductor::new(format!("L{i}"), p, m, 1e-3)));
        circuit.add_element(Box::new(Capacitor::new(format!("C{i}"), output, 0, 1e-9)));
        circuit.add_element(Box::new(Resistor::new(format!("R{i}"), output, 0, 1e3)));
    }
    if n % 2 == 1 {
        let extra = circuit.get_or_create_node("extra");
        circuit.add_element(Box::new(Resistor::new("Rextra", extra, 0, 1e3)));
    }
    circuit
}

type Sample = (DVector<f64>, HashMap<String, f64>);

// Replay a grid with ordinary stamping. The cold reference calls the
// public standalone solver on a new matrix for every step.
fn replay(circuit: &Circuit, method: IntegrationMethod, grid: &[f64], reuse: bool) -> Vec<Sample> {
    let (initial, mut state) = TransientStartup::Zero.initialize(circuit, false).unwrap();
    state.integration.method = method;
    TransientAnalysis::update_device_state(circuit, &initial, grid[0], &mut state, false).unwrap();
    let mut workspace = SparseSolver::default();
    let mut samples = Vec::with_capacity(grid.len());
    for &time in grid {
        let dt = time - state.time;
        state.time = time;
        let nodes = if reuse {
            TransientAnalysis::solve_step(circuit, dt, &mut state, false, &mut workspace).unwrap()
        } else {
            let mut matrix = MNAMatrix::stamp_transient(circuit, dt, &state, &state).unwrap();
            let solution = matrix.solve_dc().unwrap();
            state.branch_currents = matrix.branch_current_solution(&solution);
            matrix.node_solution(&solution)
        };
        TransientAnalysis::update_device_state(circuit, &nodes, dt, &mut state, false).unwrap();
        samples.push((nodes, state.branch_currents.clone()));
    }
    samples
}

#[test]
fn changing_rlc_timesteps_keep_one_symbolic_analysis_per_sparse_run() {
    for n in [99, 100, 101] {
        let circuit = filters(n);
        for method in [
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Gear,
        ] {
            let mut analysis = TransientAnalysis::new(4e-6, 1e-6).with_method(method);
            analysis.timestep_controller.min_timestep = 0.25e-6;
            let mut grid = Vec::new();
            let mut actual = Vec::new();
            take_factorization_counts();
            let flow = analysis
                .visit_window(&circuit, 0., None, TransientStartup::Zero, |sample| {
                    if sample.time > 0. {
                        grid.push(sample.time);
                        actual.push((
                            DVector::from_column_slice(sample.voltages),
                            sample.branch_currents.clone(),
                        ));
                    }
                    Ok(ControlFlow::Continue(()))
                })
                .unwrap();
            assert!(flow.is_continue());
            assert_eq!(*grid.last().unwrap(), analysis.stop_time);
            assert!(grid[1] - grid[0] < grid[0]);
            let count = grid.len();
            assert_eq!(
                take_factorization_counts(),
                if n >= 100 { (1, count) } else { (0, 0) }
            );
            assert_eq!(actual, replay(&circuit, method, &grid, false));
            assert_eq!(
                take_factorization_counts(),
                if n >= 100 { (count, count) } else { (0, 0) }
            );
        }
    }
}

// Report a familiar device type while stamping time-dependent entries and
// private branch unknowns. Every attempt must still invoke the custom stamp.
struct ChangingStamp {
    calls: Rc<RefCell<Vec<(f64, f64)>>>,
}

impl Element for ChangingStamp {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }
    fn get_nodes(&self) -> Vec<usize> {
        vec![1, 2, 3]
    }
    fn get_name(&self) -> &str {
        "varying"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn stamp_dc(&self, _: &mut EquationSystem) {
        unreachable!()
    }
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {
        unreachable!()
    }
    fn stamp_transient(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        let t = state.time;
        self.calls.borrow_mut().push((t, dt));
        if t == 4. && dt == 2. {
            eq.add_rhs(0, f64::NAN);
            return;
        }
        eq.add_rhs(0, t);
        match t as usize {
            2 | 3 => eq.add_matrix(1, 0, t),
            4 => eq.add_matrix(2, 0, t),
            7 | 8 => {
                let row = eq.register_branch_current("extra");
                eq.add_matrix(row, row, 2.);
                eq.add_rhs(row, t);
            }
            _ => {
                eq.add_matrix(1, 0, t);
                eq.add_matrix(1, 0, -t);
            }
        }
    }
}

#[test]
fn retries_restamp_custom_devices_and_changed_patterns_invalidate_the_cache() {
    let mut circuit = Circuit::new("Changing stamp");
    for i in 0..100 {
        let node = circuit.get_or_create_node(&format!("n{i}"));
        circuit.add_element(Box::new(Resistor::new(format!("R{i}"), node, 0, 1.)));
    }
    let calls = Rc::new(RefCell::new(Vec::new()));
    circuit.add_element(Box::new(ChangingStamp {
        calls: Rc::clone(&calls),
    }));
    let mut analysis = TransientAnalysis::new(9., 2.);
    analysis.timestep_controller.grow_factor = 1.;
    analysis.timestep_controller.reltol = 10.;
    take_factorization_counts();
    let mut delivered = Vec::new();
    let flow = analysis
        .visit_window(&circuit, 0., None, TransientStartup::Zero, |row| {
            let t = row.time;
            delivered.push(t);
            let conductance = 1. + 1e-12;
            let v = t / conductance;
            assert!((row.voltages[0] - v).abs() < 1e-12);
            let driven = -t * v / conductance;
            for i in [1, 2] {
                let active = (i == 1 && (t == 2. || t == 3.)) || (i == 2 && t == 4.);
                let expected = if active { driven } else { 0. };
                assert!((row.voltages[i] - expected).abs() < 1e-12);
            }
            assert_eq!(
                row.branch_currents.get("extra").copied(),
                (t == 7. || t == 8.).then_some(t * 0.5)
            );
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    assert!(flow.is_continue());
    assert_eq!(delivered, [0., 2., 3., 4., 5., 6., 7., 8., 9.]);
    assert_eq!(
        *calls.borrow(),
        [
            (2., 2.),
            (4., 2.),
            (3., 1.),
            (4., 1.),
            (5., 1.),
            (6., 1.),
            (7., 1.),
            (8., 1.),
            (9., 1.)
        ]
    );
    // The failed RHS never reaches LU. The remaining patterns are
    // A A B C C D D C, including a moved entry, cancellation and resize.
    assert_eq!(take_factorization_counts(), (5, 8));
}

#[test]
#[ignore = "manual release profile, see benchmarks/transient_sparse.md"]
fn profile_transient_symbolic() {
    let mut t = 0.;
    let grid: Vec<_> = (0..48)
        .map(|i| {
            t += if i % 2 == 0 { 0.25e-6 } else { 0.5e-6 };
            t
        })
        .collect();
    println!("n,cold_ms,reuse_ms,cold_mad,reuse_mad,speedup");
    for n in [99, 100, 512, 1024] {
        let circuit = filters(n);
        let run = |reuse| replay(&circuit, IntegrationMethod::Trapezoidal, &grid, reuse);
        let reference = run(false);
        let mut timings = [[0.; 7]; 2];
        for pair in 0..=7 {
            for side in [pair % 2, 1 - pair % 2] {
                take_factorization_counts();
                let start = Instant::now();
                let samples = run(side == 1);
                if pair > 0 {
                    timings[side][pair - 1] = start.elapsed().as_secs_f64() * 1e3;
                }
                let expected = match (n >= 100, side) {
                    (false, _) => (0, 0),
                    (true, 0) => (grid.len(), grid.len()),
                    (true, _) => (1, grid.len()),
                };
                assert_eq!(take_factorization_counts(), expected);
                assert_eq!(samples, reference);
            }
        }
        let median = |mut samples: [f64; 7]| {
            samples.sort_by(f64::total_cmp);
            samples[3]
        };
        let [cold, reuse] = timings.map(median);
        let [cold_mad, reuse_mad] = timings.map(|samples| {
            let center = median(samples);
            median(samples.map(|time| (time - center).abs()))
        });
        println!(
            "{n},{cold:.3},{reuse:.3},{cold_mad:.3},{reuse_mad:.3},{:.3}",
            cold / reuse
        );
    }
}
