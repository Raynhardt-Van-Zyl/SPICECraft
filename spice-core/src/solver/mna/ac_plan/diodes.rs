//! Fixed-bias diode sweeps at the boundary between dense and sparse AC.
use super::*;
use crate::{
    analysis::{ACAnalysis, ACSweepMode, DCAnalysis, SweepExecutor},
    circuit::{Element, ElementType},
    parser::parse_netlist,
    solver::sparse_solver::take_factorization_counts,
    stamping::EquationSystem,
};
use std::{any::Any, cell::RefCell, f64::consts::TAU, fmt::Write, ops::ControlFlow, rc::Rc};

fn bank(n: usize) -> Circuit {
    // The first diode precedes the source. Each arm adds a public voltage
    // and a private junction, so the bias remains dense even at 101 AC rows.
    let mut deck = String::from(
        "D0 out0 0 DCAP\nVin in 0 DC 0.35 AC 1 23\nR0 in out0 1k\n\
         .model DCAP D(RS=80 CJO=70p)\n.model DTT D(RS=15 TT=12n)\n",
    );
    for i in 1..(n - 2) / 2 {
        writeln!(deck, "R{i} in out{i} 1k\nD{i} 0 out{i} DTT").unwrap();
    }
    if n % 2 == 1 {
        deck.push_str("Rextra in extra 1k\n");
    }
    parse_netlist(&deck).unwrap()
}

fn bias(circuit: &Circuit) -> ElementState {
    DCAnalysis::new().operating_point_state(circuit).unwrap().1
}

#[test]
fn hidden_anodes_set_the_sparse_threshold_and_share_one_symbolic_analysis() {
    let sweep = ACAnalysis::new(0., 2e6, 5).with_sweep_mode(ACSweepMode::Linear);
    let pool = SweepExecutor::new(3).unwrap();
    for n in [99, 100, 101] {
        let circuit = bank(n);
        let state = bias(&circuit);
        assert!(AcPlan::compile(&circuit).is_none());
        let plan = AcPlan::compile_with_bias(&circuit, Some(&state));
        assert_eq!(plan.is_some(), n >= 100);
        let public = circuit.node_count() - 1;
        if let Some(plan) = plan {
            assert_eq!(plan.equations.num_nodes, n);
            assert_eq!(plan.equations.branch_current_index("Vin"), Some(public));
            assert_eq!(plan.equations.diode_anode(0), Some(public + 2));
        }

        take_factorization_counts();
        let points = sweep.run_with_executor(&circuit, &pool).unwrap();
        // Every reactive entry also has a DC conductance. Neither the
        // zero-frequency sample nor a new worker needs a different pattern.
        assert_eq!(take_factorization_counts(), (usize::from(n >= 100), 0));
        assert_eq!(
            pool.take_factorization_counts(),
            (0, if n >= 100 { 5 } else { 0 })
        );
        for point in points {
            let mut cold =
                MNAMatrixComplex::stamp_ac_operating_point(&circuit, point.omega, &state);
            assert_eq!(cold.eq.num_nodes, n);
            let solution = cold.solve_ac().unwrap();
            assert_eq!(point.voltages.len(), public);
            assert_eq!(point.branch_currents.len(), 1);
            assert_eq!(point.voltages, cold.node_solution(&solution));
            assert_eq!(
                point.branch_currents,
                cold.branch_current_solution(&solution)
            );
        }
    }
}

fn bits(z: Complex64) -> (u64, u64) {
    (z.re.to_bits(), z.im.to_bits())
}

#[test]
fn mixed_stamps_retain_exact_device_order_and_rebuild_after_breakdown_edits() {
    let mut circuit = bank(100);
    let input = circuit.get_node_index("in").unwrap();
    let out = circuit.get_node_index("out0").unwrap();
    // Interleave storage with ordinary capacitors on the same off-diagonal.
    circuit.add_element(Box::new(Capacitor::new("Ca", input, out, 37e-12)));
    let mut direct = Diode::new("Ddirect", out, input);
    direct.cjo = 9e-12;
    direct.tt = 1.1e-9;
    circuit.add_element(Box::new(direct));
    circuit.add_element(Box::new(Capacitor::new("Cb", out, input, 71e-12)));
    circuit.add_element(Box::new(Diode::new("Dplain", out, 0)));
    let high = circuit.get_or_create_node("high");
    let mut drive = VoltageSource::ac("Vhigh", high, 0, 0.75, -30.);
    drive.value = 5.1;
    circuit.add_element(Box::new(drive));
    let mut currents = Vec::new();
    for bv in [Some(5.1), None, Some(5.1)] {
        let mut diode = Diode::with_params("Dz", 0, high, 1e-14, 0.025, 1., 10.);
        diode.bv = bv;
        diode.cjo = 1e-10;
        diode.tt = 3e-9;
        circuit.add_element(Box::new(diode));
        let state = bias(&circuit);
        let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
        let mut workspace = SparseSolver::default();
        for omega in [0., f64::from_bits(1), 0.1234567, TAU * 23e6] {
            let mut cold = MNAMatrixComplex::stamp_ac_operating_point(&circuit, omega, &state);
            let expected = cold.solve_ac().unwrap();
            let actual = plan.solve(omega, &mut workspace).unwrap();
            assert_eq!(actual.map(bits), expected.map(bits));
            assert_eq!(plan.equations.rhs.map(bits), cold.eq.rhs.map(bits));
            let values = plan.coefficients(omega).unwrap();
            for (r, c, value) in plan.columns.ac_entries(&values) {
                if value != Complex64::ZERO {
                    assert_eq!(
                        bits(value),
                        bits(cold.eq.matrix_entries.remove(&(r, c)).unwrap())
                    );
                }
            }
            assert!(cold.eq.matrix_entries.is_empty());
        }
        let rows = ACAnalysis::new(1., 1e6, 2).run(&circuit).unwrap();
        currents.push(rows[0].branch_currents["vhigh"]);
        circuit.elements_mut().pop();
    }
    assert_ne!(currents[0], currents[1]);
    assert_eq!(currents[0], currents[2]);
}

#[test]
fn zero_slope_is_static_and_only_temporary_zeros_require_a_second_pattern() {
    let mut circuit = Circuit::new("static");
    let input = circuit.get_or_create_node("in");
    circuit.add_element(Box::new(VoltageSource::ac("V1", input, 0, 1., 0.)));
    for i in 0..98 {
        let pin = circuit.get_or_create_node(&format!("p{i}"));
        circuit.add_element(Box::new(Resistor::new(format!("R{i}"), input, pin, 1e3)));
    }
    let mut diode = Diode::with_params("Dzero", input, 0, 0., 0.025, 1., 10.);
    diode.tt = 1e-8;
    circuit.add_element(Box::new(diode));
    assert!(AcPlan::compile_with_bias(&circuit, Some(&bias(&circuit))).is_none());
    // A junction with only depletion charge couples two rows only at
    // positive frequencies where its susceptance is representable.
    let p = circuit.get_node_index("p0").unwrap();
    let q = circuit.get_node_index("p1").unwrap();
    let mut capacitive = Diode::with_params("Dcap", p, q, 0., 0.025, 1., 0.);
    capacitive.cjo = 1e-11;
    circuit.add_element(Box::new(capacitive));
    let state = bias(&circuit);
    take_factorization_counts();
    let plan = AcPlan::compile_with_bias(&circuit, Some(&state)).unwrap();
    let mut workspace = SparseSolver::default();
    let grid = [0., f64::from_bits(1), 1e7];
    let solutions = grid.map(|omega| plan.solve(omega, &mut workspace).unwrap());
    assert_eq!(take_factorization_counts(), (2, grid.len()));
    for (omega, actual) in grid.into_iter().zip(solutions) {
        let mut cold = MNAMatrixComplex::stamp_ac_operating_point(&circuit, omega, &state);
        assert_eq!(actual.map(bits), cold.solve_ac().unwrap().map(bits));
    }
}

#[test]
fn missing_bias_and_malformed_series_resistance_keep_ordinary_stamping() {
    let mut circuit = bank(100);
    let input = circuit.get_node_index("in").unwrap();
    assert!(AcPlan::compile_with_bias(&circuit, Some(&ElementState::new())).is_none());
    let id = circuit.add_element(Box::new(Diode::new("Dvalid", input, 0)));
    let state = bias(&circuit);
    for rs in [-1., f64::NAN, f64::INFINITY] {
        let mut invalid = Diode::new("Dinvalid", input, 0);
        invalid.cjo = 1e-9;
        invalid.rs = rs;
        circuit.elements_mut()[id] = Box::new(invalid);
        assert!(AcPlan::compile_with_bias(&circuit, Some(&state)).is_none());
    }
}

#[test]
fn singular_private_junction_and_nonfinite_storage_keep_first_cold_error() {
    let sweep = ACAnalysis::new(0., 200., 3).with_sweep_mode(ACSweepMode::Linear);
    for (rs, cjo, failed) in [(1e-20, 1e-10, 0.), (0., f64::NAN, 0.), (0., 1e306, 100.)] {
        let mut circuit = bank(100);
        // A 1e20 S series conductance absorbs both tiny diagonal shunts
        // when rounded, leaving an exactly dependent two-row block at DC.
        let p = circuit.get_or_create_node("p");
        let mut diode = Diode::with_params("Dextra", p, 0, 1e-14, 0.025, 1., rs);
        diode.cjo = cjo;
        diode.m = 0.;
        circuit.add_element(Box::new(diode));
        let state = bias(&circuit);
        assert_eq!(
            AcPlan::compile_with_bias(&circuit, Some(&state)).is_some(),
            cjo.is_finite()
        );
        let cold = MNAMatrixComplex::stamp_ac_operating_point(&circuit, TAU * failed, &state)
            .solve_ac()
            .unwrap_err();
        for workers in [1, 3] {
            let executor = SweepExecutor::new(workers).unwrap();
            let err = sweep
                .run_with_executor(&circuit, &executor)
                .unwrap_err()
                .to_string();
            assert!(err.contains(&format!("at {failed} Hz: {cold}")), "{err}");
            let mut seen = vec![];
            let visited = ACAnalysis::visit_frequencies(
                &circuit,
                sweep.frequencies().unwrap(),
                &executor,
                |row| {
                    seen.push(row.frequency);
                    Ok(ControlFlow::Continue(()))
                },
            )
            .unwrap_err();
            assert_eq!(visited.to_string(), err);
            assert_eq!(seen, if failed == 0. { vec![] } else { vec![0.] });
        }
    }
}

// Both the reported kind and as_any expose a native diode, but a user
// wrapper can still require caller-local state at each actual frequency.
struct Probe {
    diode: Diode,
    stamps: Rc<RefCell<Vec<f64>>>,
    caller: std::thread::ThreadId,
}

impl Element for Probe {
    fn element_type(&self) -> ElementType {
        ElementType::Diode
    }
    fn as_any(&self) -> &dyn Any {
        &self.diode
    }
    fn get_name(&self) -> &str {
        self.diode.get_name()
    }
    fn get_nodes(&self) -> Vec<usize> {
        self.diode.get_nodes()
    }
    fn stamp_dc(&self, eq: &mut EquationSystem) {
        self.diode.stamp_dc(eq);
    }
    fn stamp_operating_point(&self, eq: &mut EquationSystem, state: &ElementState, id: usize) {
        self.diode.stamp_operating_point(eq, state, id);
    }
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {
        unreachable!()
    }
    fn stamp_ac_operating_point(
        &self,
        eq: &mut ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        id: usize,
    ) {
        assert_eq!(self.caller, std::thread::current().id());
        self.stamps.borrow_mut().push(omega);
        self.diode.stamp_ac_operating_point(eq, omega, state, id);
    }
    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {
        unreachable!()
    }
}

#[test]
fn a_custom_diode_uses_the_caller_even_when_as_any_returns_a_native_device() {
    let mut circuit = bank(100);
    let stamps = Rc::new(RefCell::new(vec![]));
    circuit.add_element(Box::new(Probe {
        diode: Diode::new("Dprobe", circuit.get_node_index("in").unwrap(), 0),
        stamps: stamps.clone(),
        caller: std::thread::current().id(),
    }));
    assert!(AcPlan::compile_with_bias(&circuit, Some(&bias(&circuit))).is_none());
    let sweep = ACAnalysis::new(10., 1e6, 7);
    let rows = sweep
        .run_with_executor(&circuit, &SweepExecutor::new(3).unwrap())
        .unwrap();
    assert_eq!(
        *stamps.borrow(),
        rows.iter().map(|point| point.omega).collect::<Vec<_>>()
    );
}
