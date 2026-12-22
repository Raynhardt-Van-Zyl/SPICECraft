//! Loaded common-source stages at the sparse AC threshold. The only
//! frequency-dependent stamps come from the transistors themselves.
use num_complex::Complex64 as C;
use spice_core::{
    analysis::{ACResult, DCAnalysis},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    solver::MNAMatrixComplex,
};
use std::{f64::consts::TAU, fmt::Write, ops::ControlFlow::Continue};

const STAGES: usize = 94;
const GMIN: f64 = 1e-12;
const LOAD: f64 = 1e-3;

#[derive(Clone, Copy)]
enum Device {
    Mos,
    Jfet,
}

fn bank(device: Device) -> SimulationSession {
    // Three shared voltages and their named currents, plus one drain per stage.
    // Reverse the supply branch so its positive terminal is at ground.
    let mut deck = String::from("Vrail 0 rail -4\nVs s 0 DC 0 AC 0.25 -45\n");
    deck.push_str(match device {
        Device::Mos => {
            "Vg g 0 DC 2 AC 1 30\n\
            .model NM NMOS(LEVEL=1 VTO=1 KP=100u GAMMA=0 LAMBDA=0 CGSO=1u CGDO=0.5u CGBO=3u \
                           CBD=4p CBS=7p PB=1 MJ=0.5 CJSW=50n MJSW=0.25)\n"
        }
        Device::Jfet => {
            "Vg g 0 DC -0.5 AC 1 30\n\
            .model NJ NJF(VTO=-2 BETA=200u LAMBDA=0 IS=0 PB=1 CGS=12p CGD=5p)\n"
        }
    });
    for i in 0..STAGES {
        writeln!(deck, "R{i} rail out{i} 1k").unwrap();
        let output = format!("out{i}");
        let (d, s) = if i % 2 == 0 {
            (output.as_str(), "s")
        } else {
            ("s", output.as_str())
        };
        match device {
            Device::Mos => writeln!(deck, "M{i} {d} g {s} s NM W=4u L=2u M=2 PD=10u PS=20u"),
            Device::Jfet => writeln!(deck, "J{i} {d} g {s} NJ"),
        }
        .unwrap();
    }
    deck.push_str(".ac lin 5 0 4meg\n.end");
    SimulationSession::from_netlist(&deck).unwrap()
}

fn close(actual: C, expected: C) {
    assert!(
        (actual - expected).norm() <= 1e-14 + 1e-9 * expected.norm(),
        "{actual} vs {expected}"
    );
}

fn check_response(session: &SimulationSession, point: &ACResult, device: Device) {
    let vg = C::from_polar(1., 30_f64.to_radians());
    let vs = C::from_polar(0.25, -45_f64.to_radians());
    let jw = C::i() * point.omega;
    // All channels are saturated. The MOS1 small-signal channel has a
    // 1 pS output conductance floor in addition to the node shunt.
    let (id, gm, gds) = match device {
        Device::Mos => (200e-6, 400e-6, 1e-12),
        Device::Jfet => (450e-6, 600e-6, 0.),
    };
    let dc_out = (4. * LOAD - id) / (LOAD + GMIN);
    let channel = gm * (vg - vs);
    let mut gate = -GMIN * vg;
    let mut source = -GMIN * vs;
    let mut rail = C::ZERO;
    for i in 0..STAGES {
        // The DC gain is unchanged when the channel reverses, but the
        // physical overlap and depletion capacitances follow their pins.
        let forward = i % 2 == 0;
        let (input, feedback, body) = match device {
            Device::Mos => {
                // CGBO adds 12 pF to the gate-to-source path. The body
                // junction tied to s has zero voltage at every frequency.
                let (overlap, feedback, bottom, wall) = if forward {
                    (8e-12, 4e-12, 8e-12, 1e-12)
                } else {
                    (4e-12, 8e-12, 14e-12, 2e-12)
                };
                let root = (1. + dc_out).sqrt();
                (
                    overlap + 12e-12,
                    feedback,
                    bottom / root + wall / root.sqrt(),
                )
            }
            Device::Jfet => {
                // The reverse gate biases have magnitudes 0.5 and 0.5 + Vout.
                let (cs, cd) = if forward {
                    (12e-12, 5e-12)
                } else {
                    (5e-12, 12e-12)
                };
                (cs / 1.5_f64.sqrt(), cd / (1.5 + dc_out).sqrt(), 0.)
            }
        };
        let ygd = jw * feedback;
        let yds = gds + jw * body;
        let out = (ygd * vg + yds * vs - channel) / (LOAD + GMIN + ygd + yds);
        let node = session
            .circuit()
            .get_node_index(&format!("out{i}"))
            .unwrap();
        close(point.voltages[node - 1], out);
        gate -= jw * input * (vg - vs) + ygd * (vg - out);
        source += jw * input * (vg - vs) + yds * (out - vs) + channel;
        rail -= LOAD * out;
    }
    close(point.branch_currents["vg"], gate);
    close(point.branch_currents["vs"], source);
    close(point.branch_currents["vrail"], rail);
}

fn check(device: Device) {
    let mut session = bank(device);
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let circuit = session.circuit();
    let (_, bias) = DCAnalysis::new().operating_point_state(circuit).unwrap();
    let reference = [0., 1e6, 2e6, 3e6, 4e6].map(|frequency| {
        let omega = TAU * frequency;
        let mut matrix = MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, &bias);
        assert_eq!(matrix.eq.num_nodes, 100);
        let solution = matrix.solve_ac().unwrap();
        ACResult {
            frequency,
            omega,
            voltages: matrix.node_solution(&solution),
            branch_currents: matrix.branch_current_solution(&solution),
        }
    });
    let same = |i: usize, point: &ACResult| {
        let cold = &reference[i];
        assert_eq!(point.frequency, cold.frequency);
        assert_eq!(point.omega, cold.omega);
        assert_eq!(point.voltages, cold.voltages);
        assert_eq!(point.branch_currents, cold.branch_currents);
    };
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::Ac { results, .. } = session.run(request.clone()).unwrap() else {
            panic!("expected AC sweep");
        };
        assert_eq!(results.len(), reference.len());
        for (i, point) in results.iter().enumerate() {
            same(i, point);
            check_response(&session, point, device);
        }
        let mut seen = 0;
        let flow = session
            .visit_ac(request.clone(), |point| {
                same(seen, &point);
                seen += 1;
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(flow, Continue(()));
        assert_eq!(seen, reference.len());
    }
}

#[test]
fn mos1_overlaps_and_body_junctions_share_the_source_terminal() {
    check(Device::Mos);
}

#[test]
fn jfet_gate_junctions_follow_the_physical_leads() {
    check(Device::Jfet);
}
