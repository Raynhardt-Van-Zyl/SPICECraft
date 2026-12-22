//! Analytical fixtures and controlled measurements for the AC partition prototype.

use super::{partition::PartitionPlan, *};
use crate::{analysis::DCAnalysis, parser::parse_netlist};
use rayon::ThreadPoolBuilder;
use std::{f64::consts::TAU, hint::black_box, time::Instant};

const R: f64 = 1e3;
const C: f64 = 1e-9;
const SHUNT: f64 = 1e-12;

fn bank(count: usize, length: usize, current: bool) -> AcPlan {
    let mut circuit = Circuit::new("parallel RC ladders");
    let rail = circuit.get_or_create_node("rail");
    if current {
        let mut source = CurrentSource::new("I", 0, rail, 0.);
        source.ac_magnitude = R.recip();
        circuit.add_element(Box::new(source));
        circuit.add_element(Box::new(Resistor::new("R", rail, 0, R)));
    } else {
        circuit.add_element(Box::new(VoltageSource::ac("V", rail, 0, 1., 0.)));
    }
    for i in 0..count {
        let mut previous = rail;
        for j in 0..length {
            let node = circuit.get_or_create_node(&format!("n{i}_{j}"));
            circuit.add_element(Box::new(Resistor::new(
                format!("R{i}_{j}"),
                previous,
                node,
                R,
            )));
            circuit.add_element(Box::new(Capacitor::new(format!("C{i}_{j}"), node, 0, C)));
            previous = node;
        }
    }
    AcPlan::compile(&circuit).unwrap()
}

// Reduce the ladders from their open ends. An ideal voltage source
// separates branches. A current source leaves the rail free to move.
fn expected(count: usize, length: usize, current: bool, omega: f64) -> Vec<Complex64> {
    let mut ratios = Vec::new();
    let mut load = Complex64::ZERO;
    for _ in 0..length {
        load += Complex64::new(SHUNT, omega * C);
        let ratio = 1. / (1. + R * load);
        ratios.push(ratio);
        load *= ratio;
    }
    let total = SHUNT + count as f64 * load;
    let rail = if current {
        1. / (1. + R * total)
    } else {
        Complex64::ONE
    };
    let mut values = vec![rail];
    for _ in 0..count {
        let mut v = rail;
        for &ratio in ratios.iter().rev() {
            v *= ratio;
            values.push(v);
        }
    }
    if !current {
        values.push(-total);
    }
    values
}

fn agree(actual: &DVector<Complex64>, reference: &[Complex64]) {
    assert_eq!(actual.len(), reference.len());
    for (index, (x, y)) in actual.iter().zip(reference).enumerate() {
        assert!(
            (x - y).norm() <= 2e-12 + 1e-9 * y.norm(),
            "unknown {index} gave {x}, expected {y}"
        );
    }
}

#[test]
fn rc_blocks_recover_every_node_and_the_rail_current() {
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    for (count, length, current) in [(1024, 1, false), (16, 8, false), (8, 16, true)] {
        let plan = bank(count, length, current);
        let blocked = PartitionPlan::compile(&plan).unwrap();
        let n = plan.equations.num_nodes;
        let shape = if current {
            (1, 1, n)
        } else {
            (3, count + 2, length)
        };
        assert_eq!(blocked.block_counts(), shape);
        let mut workspace = SparseSolver::new(n);
        for hz in [0., 10., 1000., 1e6] {
            let omega = TAU * hz;
            let reference = expected(count, length, current, omega);
            let normal = plan.solve(omega, &mut workspace).unwrap();
            let serial = blocked.solve(omega, false).unwrap();
            let parallel = pool.install(|| blocked.solve(omega, true)).unwrap();
            #[cfg(feature = "experimental-ac-scalar")]
            {
                assert_eq!(plan.scalar.is_some(), shape.2 == 1);
                if shape.2 == 1 {
                    assert_eq!(normal, serial);
                }
            }
            agree(&normal, &reference);
            agree(&serial, &reference);
            assert_eq!(serial, parallel);
        }
    }
}

// Same two stage families and biases as benchmarks/fet_ac.py.
fn amplifiers(count: usize) -> AcPlan {
    use std::fmt::Write;
    let mut deck = String::from("Vdd rail 0 10\nVj gj 0 DC -.5 AC 1 30\nVm gm 0 DC 2 AC .5 -45\n");
    for i in 0..count {
        writeln!(deck, "R{i} rail d{i} {}k", 1 + i % 2).unwrap();
        if i % 2 == 0 {
            writeln!(deck, "J{i} d{i} gj 0 JN").unwrap();
        } else {
            writeln!(deck, "M{i} d{i} gm 0 0 MN W=12u L=3u").unwrap();
        }
    }
    deck.push_str(".model JN NJF(VTO=-2 BETA=200u LAMBDA=.02 IS=0 CGS=12p CGD=5p PB=1)\n\
                   .model MN NMOS(LEVEL=1 VTO=1 KP=200u LAMBDA=.02 CGSO=2n CGDO=5n CGBO=7n CBD=17p PB=1 MJ=.5)\n.end\n");
    let circuit = parse_netlist(&deck).unwrap();
    let (_, bias) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    AcPlan::compile_with_bias(&circuit, Some(&bias)).unwrap()
}

#[test]
#[ignore = "manual release measurements, see benchmarks/ac_partitions.md"]
fn profile_ac_partitions() {
    let one = ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let four = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    println!("case,n,levels,blocks,largest,setup_us,whole_1_us,whole_4_us,split_1_us,split_4_us");
    for (label, plan, hz) in [
        ("fet128", amplifiers(128), 100e6),
        ("fet256", amplifiers(256), 100e6),
        ("rc1024", bank(1024, 1, false), 1e3),
        ("rc128x8", bank(128, 8, false), 1e3),
        ("rc32x128", bank(32, 128, false), 1e3),
        ("rc8x512", bank(8, 512, false), 1e3),
        ("tied", bank(16, 64, true), 1e3),
    ] {
        let n = plan.equations.num_nodes;
        let omega = TAU * hz;
        let blocks = one.install(|| PartitionPlan::compile(&plan).unwrap());
        let (levels, count, largest) = blocks.block_counts();
        let reference = one
            .install(|| plan.solve(omega, &mut SparseSolver::new(n)))
            .unwrap();
        let partitioned = one.install(|| blocks.solve(omega, false)).unwrap();
        agree(&partitioned, reference.as_slice());
        // A complete trial includes scheduling into the requested pool.
        // Rotate order to distribute drift. Check results outside the clock.
        let mut times = [[0.; 21]; 5];
        let mut workspace = SparseSolver::new(n);
        for round in 0..=21 {
            for offset in 0..5 {
                let index = (round + offset) % 5;
                let pool = if index == 2 || index == 4 {
                    &four
                } else {
                    &one
                };
                let start = Instant::now();
                let elapsed = if index == 0 {
                    let built = pool.install(|| PartitionPlan::compile(&plan).unwrap());
                    let elapsed = start.elapsed();
                    assert_eq!(black_box(built).block_counts(), (levels, count, largest));
                    elapsed
                } else {
                    let actual = pool
                        .install(|| {
                            if index <= 2 {
                                plan.solve(omega, &mut workspace)
                            } else {
                                blocks.solve(omega, index == 4)
                            }
                        })
                        .unwrap();
                    let elapsed = start.elapsed();
                    agree(&actual, reference.as_slice());
                    if index >= 3 {
                        assert_eq!(actual, partitioned);
                    }
                    elapsed
                };
                if round != 0 {
                    times[index][round - 1] = elapsed.as_secs_f64() * 1e6;
                }
            }
        }
        let [setup, one_whole, four_whole, serial, parallel] = times.map(|mut samples| {
            samples.sort_unstable_by(f64::total_cmp);
            samples[10]
        });
        println!("{label},{n},{levels},{count},{largest},{setup:.2},{one_whole:.2},{four_whole:.2},{serial:.2},{parallel:.2}");
    }
}
