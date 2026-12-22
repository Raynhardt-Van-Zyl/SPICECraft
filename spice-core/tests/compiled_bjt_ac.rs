//! The same transistor model operates in saturation and forward active mode.
//! The only reactive terms come from junction depletion and transit charge.
#[path = "common/ac_comparison.rs"]
mod comparison;

use num_complex::Complex64 as C;
use spice_core::{
    analysis::{ACResult, DCAnalysis},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    solver::MNAMatrixComplex,
};
use std::{f64::consts::TAU, fmt::Write, ops::ControlFlow::Continue};

const VT: f64 = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
const IS: f64 = 3e-12;
const GMIN: f64 = 1e-12;
const BE: f64 = 0.42;
// Normalized Vbc and collector load for each bank.
const LOADS: [(f64, f64); 2] = [(0.36, 2000.), (-1., 1000.)];
const COPIES: usize = 46;

fn current(v: f64) -> f64 {
    IS * (v / VT).exp_m1()
}

fn early(bc: f64) -> f64 {
    1. - bc / 5. - BE / 12.
}

fn bank(kind: &str, sign: f64) -> SimulationSession {
    // Four driven nodes, four branch currents and 92 collectors.
    let phase = if sign > 0. { 30 } else { -150 };
    let mut deck = format!(
        "Vb b 0 DC {} AC .1 {phase}\nVe e 0 0\n\
         .model QX {kind}(IS=3p BF=17 BR=4 VAF=5 VAR=12 TF=9n TR=37n\n\
         + CJE=2p CJC=3p VJE=1 VJC=1 MJE=.5 MJC=.5 FC=.5)\n",
        sign * BE
    );
    for (group, (bc, r)) in LOADS.into_iter().enumerate() {
        // Choose the rail by DC KCL so the target bias is known before
        // running the solver. Both transit times matter in saturation.
        let vc = BE - bc;
        let ic = (current(BE) - current(bc)) * early(bc) - current(bc) / 4.;
        let rail = sign * (vc + r * (ic + GMIN * vc));
        writeln!(deck, "V{group} rail{group} 0 {rail}").unwrap();
        for i in 0..COPIES {
            let id = group * COPIES + i;
            writeln!(deck, "R{id} rail{group} c{id} {r}\nQ{id} c{id} b e QX").unwrap();
        }
    }
    deck.push_str(".ac lin 5 0 100meg\n.end");
    SimulationSession::from_netlist(&deck).unwrap()
}

fn close(actual: C, expected: C) {
    assert!(
        (actual - expected).norm() <= 1e-13 + 1e-8 * expected.norm(),
        "{actual} vs {expected}"
    );
}

fn check_ports(circuit: &Circuit, point: &ACResult, sign: f64) {
    let vb = sign * C::from_polar(0.1, TAU / 12.);
    let jw = C::i() * point.omega;
    let gf = IS * (BE / VT).exp() / VT;
    let mut base = -GMIN * vb;
    let mut emitter = C::ZERO;
    for (group, (bc, r)) in LOADS.into_iter().enumerate() {
        // Differentiate Ic = (IF − IR) D − IR/BR in Vbe and Vbc.
        let gr = IS * (bc / VT).exp() / VT;
        let net = current(BE) - current(bc);
        let forward = early(bc) * gf - net / 12.;
        let reverse = early(bc) * gr + net / 5. + gr / 4.;
        let cbc = 3e-12 / (1. - bc).sqrt() + 37e-9 * gr;
        let feedback = reverse + jw * cbc;
        let vc = (feedback - forward) * vb / (1. / r + GMIN + feedback);
        for i in 0..COPIES {
            let name = format!("c{}", group * COPIES + i);
            close(
                point.voltages[circuit.get_node_index(&name).unwrap() - 1],
                vc,
            );
        }

        // Qbe = Qdep + TF IF D also responds to Vbc. Its cross term
        // moves current between base and emitter, bypassing the collector.
        let cbe = 2e-12 / (1. - BE).sqrt() + 9e-9 * (early(bc) * gf - current(BE) / 12.);
        let cross = -9e-9 * current(BE) / 5.;
        let ib = (gf / 17. + jw * cbe) * vb + (gr / 4. + jw * (cbc + cross)) * (vb - vc);
        let ic = -(1. / r + GMIN) * vc;
        base -= COPIES as f64 * ib;
        emitter += COPIES as f64 * (ib + ic);
        close(
            point.branch_currents[&format!("v{group}")],
            COPIES as f64 * vc / r,
        );
    }
    close(point.branch_currents["vb"], base);
    close(point.branch_currents["ve"], emitter);
}

#[test]
fn mirrored_banks_match_fresh_stamps_loaded_gains_and_signed_port_currents() {
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        let mut session = bank(kind, sign);
        let request = AnalysisRequest::infer_from_specs(session.analyses());
        let circuit = session.circuit();
        let (dc, bias) = DCAnalysis::new().operating_point_state(circuit).unwrap();
        for (group, (bc, _)) in LOADS.into_iter().enumerate() {
            let first = circuit
                .get_node_index(&format!("c{}", group * COPIES))
                .unwrap();
            let voltage = dc[first - 1];
            assert!(
                (voltage - sign * (BE - bc)).abs() < 1e-9,
                "{kind} bias {voltage}"
            );
        }
        let mut cold = [0., 25e6, 50e6, 75e6, 100e6].map(|frequency| {
            let omega = TAU * frequency;
            let mut mna = MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, &bias);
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
                check_ports(session.circuit(), actual, sign);
            }
            let mut seen = 0;
            let flow = session
                .visit_ac(request.clone(), |point| {
                    comparison::same(&point, &cold[seen]);
                    seen += 1;
                    Ok(Continue(()))
                })
                .unwrap();
            assert_eq!(flow, Continue(()));
            assert_eq!(seen, cold.len());
        }
    }
}
