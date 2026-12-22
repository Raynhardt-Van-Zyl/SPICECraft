//! Disjoint mutual inductors in compiled sparse AC sweeps.
use super::*;
use crate::{
    circuit::elements::{MutualInductor, NonlinearMagneticCore},
    engine::SimulationSession,
    parser::parse_prepared_netlist,
    solver::sparse_solver::take_factorization_counts,
};
use inductors::check_cold;
use num_complex::Complex64;
use std::fmt::Write;

pub(super) fn paired_bank(n: usize) -> Circuit {
    let mut circuit = inductors::bank(n, 2e-7);
    for i in 0..(n - 2) / 4 {
        let k = if i % 2 == 0 { 0.5 } else { -0.5 };
        let pair = MutualInductor::new(
            format!("K{i}"),
            format!("L{}", 2 * i),
            format!("L{}", 2 * i + 1),
            k,
        );
        circuit.add_element(Box::new(pair.with_mutual_inductance(k * 0.02)));
    }
    circuit
}

#[test]
fn independent_pairs_of_opposite_sign_share_one_plan() {
    let circuit = paired_bank(100);
    assert!(AcPlan::compile(&circuit).is_some());
    let rows = ACAnalysis::new(0., 1600., 9)
        .with_sweep_mode(ACSweepMode::Linear)
        .run_with_executor(&circuit, &SweepExecutor::new(3).unwrap())
        .unwrap();
    for point in rows {
        check_cold(&circuit, &point, point.frequency);
        // The two coils in each pair face opposite directions. By symmetry
        // their effective series inductances are L - M. L48 has no partner.
        for (name, effective) in [("l0", 0.010), ("l2", 0.030), ("l48", 0.020)] {
            let load = Complex64::new(1e-3 + 1e-12, point.omega * 2e-7);
            let expected =
                point.voltages[0] * load / (1. + Complex64::i() * point.omega * effective * load);
            assert!((point.branch_currents[name] - expected).norm() < 1e-12);
        }
    }
}

fn transformer(n: usize, k: f64, reverse: bool, swap_names: bool) -> SimulationSession {
    // Forward references, unlike inductances, mixed case, a source between
    // the two coil declarations and one initialized winding.
    let pair = if swap_names { "lS LP" } else { "lp LS" };
    let secondary = if reverse { "0 out" } else { "out 0" };
    let mut netlist = format!(
        "K1 {pair} {{kval}}\nLp p 0 1m IC=0\nVin in 0 AC 1\nRin in p 2\n\
         Ls {secondary} 4m\nRout out 0 5\n.param kval={k}\n"
    );
    // Three voltages and three registered branch currents.
    for i in 0..n - 6 {
        writeln!(netlist, "Rpad{i} n{i} 0 1k").unwrap();
    }
    let prepared = parse_prepared_netlist(&netlist)
        .unwrap()
        .without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

fn check_transformer(circuit: &Circuit, point: &ACResult, k: f64, reverse: bool) {
    let jw = Complex64::i() * point.omega;
    let gmin = 1e-12;
    // Thevenin impedances include node shunts. The primary and secondary
    // currents both point into the first pin of their own winding.
    let rp = 1. / (0.5 + gmin);
    let rs = 1. / (0.2 + gmin);
    let zm = jw * (k * 0.002);
    let zs = rs + jw * 0.004;
    let ip = (rp * 0.5) / (rp + jw * 0.001 - zm * zm / zs);
    let is = -zm * ip / zs;
    let vp = (0.5 - ip) * rp;
    let vs = if reverse { rs * is } else { -rs * is };
    let source = (vp - 1.) * 0.5 - gmin;
    for (name, expected) in [("lp", ip), ("ls", is), ("vin", source)] {
        assert!((point.branch_currents[name] - expected).norm() < 1e-12);
    }
    for (node, expected) in [("p", vp), ("out", vs)] {
        let index = circuit.get_node_index(node).unwrap() - 1;
        assert!((point.voltages[index] - expected).norm() < 1e-12);
    }
    let delivered = -point.branch_currents["vin"].re;
    let dissipated = (1. - vp).norm_sqr() * 0.5 + vs.norm_sqr() / rs + gmin * (1. + vp.norm_sqr());
    assert!(delivered > 0. && (delivered - dissipated).abs() < 1e-12);
}

#[test]
fn compiled_pairs_preserve_signed_coupling_and_branch_order_in_both_delivery_modes() {
    let sweep = ACAnalysis::new(0., 600., 4).with_sweep_mode(ACSweepMode::Linear);
    let grid = sweep.frequencies().unwrap();
    for (n, k, reverse, swap_names) in [
        (99, 0.8, false, false),
        (100, -1., false, true),
        (100, -0.8, false, false),
        (100, 0., true, true),
        (100, 0.8, true, false),
        (100, 1., false, false),
        (101, 0.8, false, true),
    ] {
        let session = transformer(n, k, reverse, swap_names);
        let circuit = session.circuit();
        assert_eq!(AcPlan::compile(circuit).is_some(), n >= 100);
        for workers in [1, 3] {
            let executor = SweepExecutor::new(workers).unwrap();
            take_factorization_counts();
            let rows = sweep.run_with_executor(circuit, &executor).unwrap();
            if workers == 1 {
                // DC uses a filtered layout. A zero mutual term must not
                // leave inactive slots at every positive frequency.
                assert_eq!(
                    take_factorization_counts(),
                    if n >= 100 { (2, grid.len()) } else { (0, 0) }
                );
            }
            assert_eq!(rows.len(), grid.len());
            for (point, &frequency) in rows.iter().zip(&grid) {
                check_cold(circuit, point, frequency);
                check_transformer(circuit, point, k, reverse);
            }
            let mut seen = 0;
            let flow = ACAnalysis::visit_frequencies(circuit, grid.clone(), &executor, |row| {
                check_cold(circuit, &row, grid[seen]);
                seen += 1;
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
            assert!(flow.is_continue());
            assert_eq!(seen, grid.len());
        }
    }
}

#[test]
fn winding_edits_keep_the_stored_mutual_inductance_until_reassembly() {
    let mut session = transformer(100, 0.8, false, false);
    let circuit = session.circuit_mut();
    let primary = circuit
        .elements()
        .iter()
        .position(|e| e.get_name().eq_ignore_ascii_case("lp"))
        .unwrap();
    for l in [0.002, 0., 0.001] {
        circuit.elements_mut()[primary].set_value(l);
        assert_eq!(AcPlan::compile(circuit).is_some(), l == 0.001);
        let points = ACAnalysis::new(50., 150., 3).run(circuit).unwrap();
        for row in points {
            check_cold(circuit, &row, row.frequency);
            // Vout = jωM Ip + jωLs Is, with the original M = 1.6 mH.
            let induced = Complex64::i()
                * row.omega
                * (0.0016 * row.branch_currents["lp"] + 0.004 * row.branch_currents["ls"]);
            let out = circuit.get_node_index("out").unwrap() - 1;
            assert!((row.voltages[out] - induced).norm() < 1e-12);
        }
    }
}

#[test]
fn invalid_programmatic_pairs_and_magnetic_cores_do_not_compile() {
    let mut circuit = inductors::bank(100, 0.);
    for (other, stored) in [
        ("L1", None),
        ("L1", Some(f64::NAN)),
        ("L1", Some(-0.01)),
        ("L0", Some(0.01)),
        ("missing", Some(0.01)),
        ("Vin", Some(0.01)),
    ] {
        let mut pair = MutualInductor::new("K1", "L0", other, 0.5);
        pair.mutual_inductance = stored;
        circuit.add_element(Box::new(pair));
        assert!(AcPlan::compile(&circuit).is_none());
        circuit.elements_mut().pop();
    }
    // Same ElementType as K, different frequency dependence.
    circuit.add_element(Box::new(NonlinearMagneticCore::new("core", 1, 2, 0.01)));
    assert!(AcPlan::compile(&circuit).is_none());
}
