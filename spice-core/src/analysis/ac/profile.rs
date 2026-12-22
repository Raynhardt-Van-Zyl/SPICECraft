//! Compare caller-side batch dispatch with in-pool collection on one AC grid.
use super::*;
use crate::circuit::elements::{Capacitor, Resistor, VoltageSource};
use std::time::Instant;

fn ladder(n: usize) -> Circuit {
    let mut circuit = Circuit::new("AC batch profile");
    let mut previous = circuit.get_or_create_node("in");
    circuit.add_element(Box::new(VoltageSource::ac("V1", previous, 0, 1., 17.)));
    for i in 0..n - 2 {
        let node = circuit.get_or_create_node(&format!("n{i}"));
        circuit.add_element(Box::new(Resistor::new(
            format!("R{i}"),
            previous,
            node,
            1e3,
        )));
        circuit.add_element(Box::new(Capacitor::new(
            format!("C{i}"),
            node,
            0,
            1e-6 / (n * n) as f64,
        )));
        previous = node;
    }
    circuit
}

fn median(mut times: [f64; 8]) -> f64 {
    times.sort_by(f64::total_cmp);
    (times[3] + times[4]) / 2.
}

#[test]
#[ignore = "manual release timing, see benchmarks/ac_layout.md"]
fn profile_compiled_batches() {
    println!("n,points,workers,caller_ms,pool_ms,caller_mad,pool_mad,speedup");
    for (n, count) in [(100, 1024), (130, 1024), (512, 256), (1024, 128)] {
        let circuit = ladder(n);
        assert!(AcPlan::compile(&circuit).is_some());
        let sweep = ACAnalysis::new(1., count as f64, count).with_sweep_mode(ACSweepMode::Linear);
        let reference = sweep.run(&circuit).unwrap();
        for workers in [2, 4] {
            let executor = SweepExecutor::new(workers).unwrap();
            let mut timings = [[0.; 8]; 2];
            // One warmup pair, then alternate the order. Both paths keep
            // every row, compile one plan and use the same pool.
            for round in 0..=8 {
                for side in [round % 2, 1 - round % 2] {
                    let grid = sweep.frequencies().unwrap();
                    let start = Instant::now();
                    let rows = if side == 0 {
                        let mut rows = Vec::with_capacity(count);
                        let flow =
                            ACAnalysis::visit_frequencies(&circuit, grid, &executor, |point| {
                                rows.push(point);
                                Ok(ControlFlow::Continue(()))
                            })
                            .unwrap();
                        assert!(flow.is_continue());
                        rows
                    } else {
                        ACAnalysis::solve_frequencies(&circuit, grid, &executor).unwrap()
                    };
                    if round > 0 {
                        timings[side][round - 1] = start.elapsed().as_secs_f64() * 1e3;
                    }
                    assert_eq!(rows.len(), reference.len());
                    for (row, expected) in rows.iter().zip(&reference) {
                        assert_eq!(row.frequency, expected.frequency);
                        assert_eq!(row.voltages, expected.voltages);
                        assert_eq!(row.branch_currents, expected.branch_currents);
                    }
                }
            }
            let [caller, pool] = timings.map(median);
            let [c_mad, p_mad] = timings.map(|times| {
                let center = median(times);
                median(times.map(|time| (time - center).abs()))
            });
            println!(
                "{n},{count},{workers},{caller:.2},{pool:.2},{c_mad:.2},{p_mad:.2},{:.2}",
                caller / pool
            );
        }
    }
}

#[test]
#[ignore = "manual release timing, see benchmarks/ac_layout.md"]
fn profile_compiled_inductors() {
    let grid = ACAnalysis::new(0., 1600., 65)
        .with_sweep_mode(ACSweepMode::Linear)
        .frequencies()
        .unwrap();
    println!("n,network,stamped_ms,compiled_ms,stamped_mad,compiled_mad,speedup");
    for n in [100, 512, 1024] {
        for network in ["RL", "RLC", "coupled"] {
            let circuit = match network {
                "RL" => inductors::bank(n, 0.),
                "RLC" => inductors::bank(n, 2e-7),
                _ => couplings::paired_bank(n),
            };
            let run = |compile: bool| {
                // Both sweeps start cold and keep a solver across frequencies.
                // Include plan construction. Exclude report formatting.
                let mut workspace = SparseSolver::default();
                let plan = compile.then(|| AcPlan::compile(&circuit).unwrap());
                grid.iter()
                    .map(|&frequency| {
                        let omega = TAU * frequency;
                        if let Some(plan) = &plan {
                            plan.solve(omega, &mut workspace).unwrap()
                        } else {
                            MNAMatrixComplex::stamp_ac(&circuit, omega)
                                .solve_ac_with_workspace(&mut workspace)
                                .unwrap()
                        }
                    })
                    .collect::<Vec<_>>()
            };
            let mut timings = [[0.; 8]; 2];
            let reference = run(false);
            for round in 0..=8 {
                for side in [round % 2, 1 - round % 2] {
                    let start = Instant::now();
                    let solutions = run(side == 1);
                    if round > 0 {
                        timings[side][round - 1] = start.elapsed().as_secs_f64() * 1e3;
                    }
                    assert_eq!(solutions, reference);
                }
            }
            let [stamped, compiled] = timings.map(median);
            let [s_mad, c_mad] = timings.map(|times| {
                let center = median(times);
                median(times.map(|time| (time - center).abs()))
            });
            println!(
                "{n},{network},{stamped:.2},{compiled:.2},{s_mad:.2},{c_mad:.2},{:.2}",
                stamped / compiled
            );
        }
    }
}
