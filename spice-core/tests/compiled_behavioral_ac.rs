//! Affine feedback at the sparse threshold, including terms that cancel only at DC.
#[path = "common/ac_comparison.rs"]
mod comparison;

use num_complex::Complex64 as C;
use spice_core::{
    analysis::ACResult,
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    solver::MNAMatrixComplex,
};
use std::{f64::consts::TAU, fmt::Write, ops::ControlFlow};

const STAGES: usize = 24;
const GMIN: f64 = 1e-12;

fn bank() -> String {
    // Two supplies and 24 stages each with two nodes, one L and one B branch.
    // Both current sources refer forward to the same voltage branch. Rnull
    // cancels the differential term of Bcopy, leaving Cmix across those pins.
    let mut deck = String::from("Vin time 0 AC 1 30\nVref ref 0 AC .2 -60\n");
    for i in 0..STAGES {
        writeln!(
            deck,
            "Rnull{i} out{i} ref 1k
Bcopy{i} out{i} ref I={{-2*I(Bdrv{i})-1m*V(out{i},ref)+7m}}
Btap{i} out{i} ref I={{I(Bdrv{i})+.5*I(L{i})-2m}}
Cmix{i} out{i} ref 2n
L{i} out{i} 0 1m
Rout{i} out{i} 0 500
Bdrv{i} drive{i} 0 V={{{}*V(time,ref)+500*I(Bdrv{i})+4}}
Rload{i} drive{i} 0 1k
Cload{i} drive{i} 0 1n",
            i + 1
        )
        .unwrap();
    }
    deck.push_str(".ac lin 5 0 400k\n.end");
    deck
}

fn close(actual: C, expected: C) {
    assert!(
        (actual - expected).norm() <= 1e-14 + 1e-9 * expected.norm(),
        "{actual} vs {expected}"
    );
}

fn check_feedback(circuit: &Circuit, point: &ACResult) {
    let vin = C::from_polar(1., 30_f64.to_radians());
    let vr = C::from_polar(0.2, -60_f64.to_radians());
    let voltage = |node: &str| point.voltages[circuit.get_node_index(node).unwrap() - 1];
    close(voltage("time"), vin);
    close(voltage("ref"), vr);
    assert_eq!(point.branch_currents.len(), 2 + 2 * STAGES);
    let jw = C::i() * point.omega;
    let load = 1e-3 + GMIN + jw * 1e-9;
    let mix = jw * 2e-9;
    let z = jw * 1e-3;
    let mut iref = -GMIN * vr;
    for i in 0..STAGES {
        // The voltage branch delivers load current. All offsets vanish in AC.
        let drive = (i + 1) as f64 * (vin - vr) / (1. + 500. * load);
        let ib = -load * drive;
        // KCL at out: 1.5 IL - IB + Ymix (Vout - Vref) + Gout Vout = 0.
        // Solve for IL first so the signed DC current remains observable.
        let il = (ib + mix * vr) / (1.5 + z * (2e-3 + GMIN + mix));
        let out = z * il;
        iref -= il + (2e-3 + GMIN) * out;
        close(voltage(&format!("drive{i}")), drive);
        close(voltage(&format!("out{i}")), out);
        close(point.branch_currents[&format!("bdrv{i}")], ib);
        close(point.branch_currents[&format!("l{i}")], il);
    }
    close(point.branch_currents["vin"], -GMIN * vin);
    close(point.branch_currents["vref"], iref);
}

#[test]
fn affine_current_sums_and_voltage_feedback_match_fresh_ac_and_kcl() {
    let mut session = SimulationSession::from_netlist(&bank()).unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut cold = [0., 100e3, 200e3, 300e3, 400e3].map(|frequency| {
        let omega = TAU * frequency;
        let mut mna = MNAMatrixComplex::stamp_ac(session.circuit(), omega);
        assert_eq!(mna.eq.num_nodes, 100);
        let solution = mna.solve_ac().unwrap();
        ACResult {
            frequency,
            omega,
            voltages: mna.node_solution(&solution),
            branch_currents: mna.branch_current_solution(&solution),
        }
    });
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::Ac { results, .. } = session.run(request.clone()).unwrap() else {
            panic!("expected AC sweep")
        };
        if workers == 1 && cfg!(feature = "experimental-ac-scalar") {
            comparison::check_scalar_reference(&results, &mut cold);
        }
        assert_eq!(results.len(), cold.len());
        for (actual, expected) in results.iter().zip(&cold) {
            comparison::same(actual, expected);
            check_feedback(session.circuit(), actual);
        }
        let mut seen = 0;
        let flow = session
            .visit_ac(request.clone(), |point| {
                comparison::same(&point, &cold[seen]);
                seen += 1;
                Ok(if seen == 3 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            })
            .unwrap();
        assert_eq!(flow, ControlFlow::Break(()));
        assert_eq!(seen, 3);
    }
}
