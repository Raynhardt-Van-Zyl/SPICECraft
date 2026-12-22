//! AC sweeps of forward-referenced controlled sources driving reactive loads.
use num_complex::Complex64 as C;
use spice_core::{
    analysis::ACResult,
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    solver::MNAMatrixComplex,
    SpicError,
};
use std::{f64::consts::TAU, fmt::Write, ops::ControlFlow::Continue};

const STAGES: usize = 11;
const GMIN: f64 = 1e-12;

fn bank() -> String {
    // Two shared drives and their currents, plus five nodes and four
    // branch currents per stage. E and H take the system from 81 to 103.
    let mut deck = String::from("Vin in 0 AC 1 30\nVref ref 0 AC .2 -60\n");
    for i in 0..STAGES {
        let k = if i % 2 == 0 { ".6" } else { "-.6" };
        writeln!(
            deck,
            "Fh{i} out{i} ref h{i} -1.5
Fe{i} out{i} ref e{i} .5
Fs{i} out{i} ref lS{i} 2
G{i} out{i} ref e{i} ref 250u
Ro{i} out{i} ref 500
Co{i} out{i} ref 1n
H{i} h{i} ref lp{i} 500
Rh{i} h{i} ref 1k
Ch{i} h{i} ref 2n
E{i} e{i} ref in ref -{}
R{i} e{i} p{i} 1k
K{i} Lp{i} Ls{i} {k}
Lp{i} p{i} 0 1m
Ls{i} s{i} 0 1m
Rs{i} s{i} 0 1k",
            i + 1
        )
        .unwrap();
    }
    deck.push_str(".ac lin 5 0 1meg\n.end");
    deck
}

fn close(actual: C, expected: C) {
    assert!(
        (actual - expected).norm() <= 1e-14 + 1e-9 * expected.norm(),
        "{actual} vs {expected}"
    );
}

fn check_ports(circuit: &Circuit, point: &ACResult) {
    let vin = C::from_polar(1., 30_f64.to_radians());
    let vr = C::from_polar(0.2, -60_f64.to_radians());
    let voltage = |node: &str| point.voltages[circuit.get_node_index(node).unwrap() - 1];
    close(voltage("in"), vin);
    close(voltage("ref"), vr);
    assert_eq!(point.branch_currents.len(), 2 + 4 * STAGES);
    let jw = C::i() * point.omega;
    let mut iref = -GMIN * vr;
    for i in 0..STAGES {
        let e = vr - (i + 1) as f64 * (vin - vr);
        // Identical winding terminations give two uncoupled modes with
        // inductances L ± M. At DC the primary still carries e / 1k.
        let k = if i % 2 == 0 { 0.6 } else { -0.6 };
        let mode = |sign: f64| (e / 1000.) / (1. + jw * 1e-3 * (1. + sign * k) * (1e-3 + GMIN));
        let (sum, diff) = (mode(1.), mode(-1.));
        let (ip, is) = ((sum + diff) / 2., (sum - diff) / 2.);
        let p = jw * 1e-3 * (ip + k * is);
        let s = jw * 1e-3 * (is + k * ip);

        // E and H deliver current into their loads. Positive F and G
        // currents flow from out to ref, including the signed I(Ls) term.
        let ie = -(e - p) / 1000. - GMIN * e;
        let h = vr + 500. * ip;
        let ih = -(h - vr) * (1e-3 + jw * 2e-9) - GMIN * h;
        let sink = -1.5 * ih + 0.5 * ie + 2. * is + 250e-6 * (e - vr);
        let y = 2e-3 + jw * 1e-9;
        let out = (y * vr - sink) / (y + GMIN);
        // The h and out loads return to ref except for their node shunts.
        iref += ie - GMIN * (h + out);
        for (node, v) in [("e", e), ("p", p), ("s", s), ("h", h), ("out", out)] {
            close(voltage(&format!("{node}{i}")), v);
        }
        for (branch, current) in [("e", ie), ("lp", ip), ("ls", is), ("h", ih)] {
            close(point.branch_currents[&format!("{branch}{i}")], current);
        }
    }
    close(point.branch_currents["vref"], iref);
    close(point.branch_currents["vin"], -GMIN * vin);
}

#[test]
fn forward_control_chains_match_winding_modes_and_fresh_ac_stamps() {
    let mut session = SimulationSession::from_netlist(&bank()).unwrap();
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected AC sweep");
        };
        assert_eq!(results.len(), 5);
        for (i, point) in results.iter().enumerate() {
            let frequency = i as f64 * 250e3;
            assert_eq!(point.frequency, frequency);
            assert_eq!(point.omega, TAU * frequency);
            let mut cold = MNAMatrixComplex::stamp_ac(session.circuit(), point.omega);
            assert_eq!(cold.eq.num_nodes, 103);
            let solution = cold.solve_ac().unwrap();
            assert_eq!(point.voltages, cold.node_solution(&solution));
            assert_eq!(
                point.branch_currents,
                cold.branch_current_solution(&solution)
            );
            check_ports(session.circuit(), point);
        }
    }
}

#[test]
fn invalid_controls_and_later_load_failures_keep_the_first_error() {
    for (before, after, expected_prefix) in [
        ("ref lp0 500", "ref R0 500", vec![]),
        ("ref h0 -1.5", "ref G0 -1.5", vec![]),
        // C is open at zero Hz. Its admittance overflows at 250 kHz.
        ("Co0 out0 ref 1n", "Co0 out0 0 1e305", vec![0.]),
    ] {
        let mut session = SimulationSession::from_netlist(&bank().replace(before, after)).unwrap();
        for workers in [1, 4] {
            session.set_sweep_workers(workers).unwrap();
            let request = AnalysisRequest::infer_from_specs(session.analyses());
            let mut seen = Vec::new();
            let error = session
                .visit_ac(request.clone(), |point| {
                    seen.push(point.frequency);
                    Ok(Continue(()))
                })
                .unwrap_err();
            assert_eq!(seen, expected_prefix);
            if expected_prefix.is_empty() {
                assert!(
                    matches!(&error, SpicError::Analysis(s) if s.contains("unknown branch") && s.contains("0 Hz")),
                    "{error}"
                );
            } else {
                assert!(
                    matches!(&error, SpicError::Solver(s) if s.contains("non-finite") && s.contains("250000 Hz")),
                    "{error}"
                );
            }
            assert_eq!(
                session.run(request).unwrap_err().to_string(),
                error.to_string()
            );
        }
    }
}
