//! Sparse RL and RLC sweep coverage at the automatic solver threshold.
use super::*;
use crate::{
    circuit::elements::{Capacitor, Inductor, MutualInductor, Resistor, VoltageSource, VCCS},
    solver::sparse_solver::take_factorization_counts,
};
use num_complex::Complex64;

const L: f64 = 0.02;

pub(super) fn bank(n: usize, capacitance: f64) -> Circuit {
    let mut circuit = Circuit::new("Inductive filters");
    let input = circuit.get_or_create_node("in");
    // Each filter adds one voltage and one current. Alternate the reference
    // direction and place the voltage source between inductor declarations.
    for i in 0..(n - 2) / 2 {
        let output = circuit.get_or_create_node(&format!("out{i}"));
        let (p, m) = if i % 2 == 0 {
            (input, output)
        } else {
            (output, input)
        };
        circuit.add_element(Box::new(Inductor::new(format!("L{i}"), p, m, L)));
        if i == 0 {
            circuit.add_element(Box::new(VoltageSource::ac("Vin", input, 0, 1., 30.)));
        }
        circuit.add_element(Box::new(Resistor::new(format!("R{i}"), output, 0, 1e3)));
        if capacitance != 0. {
            circuit.add_element(Box::new(Capacitor::new(
                format!("C{i}"),
                output,
                0,
                capacitance,
            )));
        }
    }
    if n % 2 == 1 {
        let extra = circuit.get_or_create_node("extra");
        circuit.add_element(Box::new(Resistor::new("Rextra", extra, 0, 1e3)));
    }
    circuit
}

pub(super) fn check_cold(circuit: &Circuit, point: &ACResult, frequency: f64) {
    assert_eq!(point.frequency, frequency);
    assert_eq!(point.omega, TAU * frequency);
    let mut cold = MNAMatrixComplex::stamp_ac(circuit, point.omega);
    let solved = cold.solve_ac().unwrap();
    assert_eq!(point.voltages, cold.node_solution(&solved));
    assert_eq!(point.branch_currents, cold.branch_current_solution(&solved));
}

fn check_power_and_orientation(point: &ACResult, count: usize, capacitance: f64) {
    let drive = Complex64::from_polar(1., 30_f64.to_radians());
    let load = Complex64::new(1e-3 + 1e-12, point.omega * capacitance);
    let voltage = drive / (1. + Complex64::i() * point.omega * L * load);
    assert!((point.voltages[0] - drive).norm() < 1e-12);
    for i in 0..count {
        let direction = if i % 2 == 0 { 1. } else { -1. };
        let measured = point.branch_currents[&format!("l{i}")];
        assert!((measured - direction * load * voltage).norm() < 1e-12);
        assert!((point.voltages[i + 1] - voltage).norm() < 1e-12);
    }
    // Only the resistors and 1 pS node shunts absorb real power.
    let delivered = -(drive * point.branch_currents["vin"].conj()).re;
    let dissipated = count as f64 * load.re * voltage.norm_sqr() + 1e-12;
    assert!(delivered > 0. && (delivered - dissipated).abs() < 1e-12);
}

#[test]
fn sparse_rl_and_rlc_share_a_plan_and_match_fresh_stamps_in_both_delivery_modes() {
    let sweep = ACAnalysis::new(0., 1500., 7).with_sweep_mode(ACSweepMode::Linear);
    let grid = sweep.frequencies().unwrap();
    for n in [99, 100, 101] {
        for c in [0., 2e-7] {
            let circuit = bank(n, c);
            let plan = AcPlan::compile(&circuit);
            assert_eq!(plan.is_some(), n >= 100);
            if let Some(plan) = plan {
                assert_eq!(plan.equations.num_nodes, n);
                for (offset, name) in ["l0", "vin", "l1"].iter().enumerate() {
                    assert_eq!(
                        plan.equations.branch_current_index(name),
                        Some(plan.equations.node_unknowns + offset)
                    );
                }
            }
            for workers in [1, 3] {
                let executor = SweepExecutor::new(workers).unwrap();
                take_factorization_counts();
                let results = sweep.run_with_executor(&circuit, &executor).unwrap();
                let (mut symbolic, mut numeric) = executor.take_factorization_counts();
                if workers > 1 {
                    let (s, f) = take_factorization_counts();
                    symbolic += s;
                    numeric += f;
                }
                // The full layout is shared. Only DC needs a separate active pattern.
                assert_eq!(
                    (symbolic, numeric),
                    if n >= 100 { (2, grid.len()) } else { (0, 0) }
                );
                assert_eq!(results.len(), grid.len());
                for (point, &frequency) in results.iter().zip(&grid) {
                    check_cold(&circuit, point, frequency);
                    check_power_and_orientation(point, (n - 2) / 2, c);
                }
                let mut seen = 0;
                let flow =
                    ACAnalysis::visit_frequencies(&circuit, grid.clone(), &executor, |row| {
                        check_cold(&circuit, &row, grid[seen]);
                        seen += 1;
                        Ok(ControlFlow::Continue(()))
                    })
                    .unwrap();
                assert!(flow.is_continue());
                assert_eq!(seen, grid.len());
            }
        }
    }
}

#[test]
fn edits_rebuild_the_plan_including_permanently_and_temporarily_zero_slots() {
    let mut circuit = bank(100, 0.);
    let sweep = ACAnalysis::new(0.001, 1., 3).with_sweep_mode(ACSweepMode::Linear);
    for (value, symbolic) in [(L, 1), (0., 1), (f64::from_bits(1), 2), (2. * L, 1)] {
        circuit.elements_mut()[0].set_value(value);
        take_factorization_counts();
        let points = sweep.run(&circuit).unwrap();
        assert_eq!(take_factorization_counts(), (symbolic, 3));
        for point in &points {
            check_cold(&circuit, point, point.frequency);
        }
        if value == 0. {
            assert_eq!(points[2].voltages[0], points[2].voltages[1]);
            assert!(points[2].branch_currents["l0"].norm() > 0.);
        }
    }
}

#[test]
fn dc_short_and_overflow_preserve_the_first_cold_error_and_visitor_prefix() {
    let sweep = ACAnalysis::new(0., 200., 3).with_sweep_mode(ACSweepMode::Linear);
    for failed_hz in [0., 100.] {
        let mut circuit = bank(100, 0.);
        if failed_hz == 0. {
            // A grounded inductor across the drive is singular only at DC.
            circuit.add_element(Box::new(Inductor::new("Lshunt", 0, 1, L)));
            for point in ACAnalysis::new(100., 200., 2).run(&circuit).unwrap() {
                check_cold(&circuit, &point, point.frequency);
                let expected = -point.voltages[0] / (Complex64::i() * point.omega * L);
                assert!((point.branch_currents["lshunt"] - expected).norm() < 1e-12);
            }
        } else {
            circuit.elements_mut()[0].set_value(1e306);
        }
        assert!(AcPlan::compile(&circuit).is_some());
        let cold = MNAMatrixComplex::stamp_ac(&circuit, TAU * failed_hz)
            .solve_ac()
            .unwrap_err();
        for workers in [1, 3] {
            let executor = SweepExecutor::new(workers).unwrap();
            let error = sweep
                .run_with_executor(&circuit, &executor)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&format!("at {failed_hz} Hz: {cold}")),
                "{error}"
            );
            let mut seen = Vec::new();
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
            assert_eq!(visited.to_string(), error);
            assert_eq!(seen, if failed_hz == 0. { vec![] } else { vec![0.] });
        }
    }
}

#[test]
fn disjoint_windings_support_linear_controls_but_shared_or_invalid_coils_fall_back() {
    let mut circuit = bank(100, 2e-7);
    for value in [-L, f64::NAN, f64::INFINITY] {
        circuit.elements_mut()[0].set_value(value);
        assert!(AcPlan::compile(&circuit).is_none());
    }
    circuit.elements_mut()[0].set_value(L);
    circuit.add_element(Box::new(
        MutualInductor::new("K1", "L0", "L1", 0.5).with_mutual_inductance(0.5 * L),
    ));
    assert!(AcPlan::compile(&circuit).is_some());
    circuit.add_element(Box::new(VCCS::new("G1", 2, 0, 3, 0, 0.001)));
    assert!(AcPlan::compile(&circuit).is_some());
    for row in ACAnalysis::new(1., 1000., 3).run(&circuit).unwrap() {
        check_cold(&circuit, &row, row.frequency);
    }
    circuit.elements_mut().pop();

    circuit.add_element(Box::new(
        MutualInductor::new("K2", "L2", "l1", -0.5).with_mutual_inductance(-0.5 * L),
    ));
    assert!(AcPlan::compile(&circuit).is_none());
    for row in ACAnalysis::new(1., 1000., 3).run(&circuit).unwrap() {
        check_cold(&circuit, &row, row.frequency);
    }
    circuit.elements_mut().pop();
    circuit.add_element(Box::new(Inductor::new("l0", 1, 0, L)));
    assert!(AcPlan::compile(&circuit).is_none());
    let error = ACAnalysis::new(1., 1000., 3).run(&circuit).unwrap_err();
    assert!(error.to_string().contains("ambiguous branch current"));
}
