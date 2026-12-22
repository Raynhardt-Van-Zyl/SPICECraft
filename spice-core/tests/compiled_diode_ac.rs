//! Compare large diode sweeps with independent scalar stamps and circuit equations.
#[path = "common/ac_comparison.rs"]
mod comparison;
use comparison::same;
use num_complex::Complex64 as C;
use spice_core::{
    analysis::{ACResult, DCAnalysis},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    solver::MNAMatrixComplex,
};
use std::{
    f64::consts::TAU,
    fmt::Write,
    ops::ControlFlow::{Break, Continue},
};

const GMIN: f64 = 1e-12;
const GRID: [f64; 5] = [0., 5e6, 10e6, 15e6, 20e6];

fn session(deck: &str) -> SimulationSession {
    let input = format!("{deck}.AC LIN 5 0 20MEG\n.end");
    let prepared = parse_prepared_netlist(&input)
        .unwrap()
        .without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

fn near(actual: C, expected: C) {
    assert!(
        (actual - expected).norm() <= 2e-14 + 2e-10 * expected.norm(),
        "expected {expected}, got {actual}"
    );
}

// One new operating point per circuit configuration. Stamp and factor each
// reference frequency independently of the sweep layout and worker caches.
fn check_sweep(session: &mut SimulationSession, private: usize) -> Vec<ACResult> {
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let circuit = session.circuit();
    let (_, bias) = DCAnalysis::new().operating_point_state(circuit).unwrap();
    let mut expected = GRID.map(|frequency| {
        let omega = TAU * frequency;
        let mut matrix = MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, &bias);
        assert_eq!(matrix.eq.num_nodes, 100 + private);
        let solution = matrix.solve_ac().unwrap();
        ACResult {
            frequency,
            omega,
            voltages: matrix.node_solution(&solution),
            branch_currents: matrix.branch_current_solution(&solution),
        }
    });

    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::Ac { nodes, results, .. } = session.run(request.clone()).unwrap() else {
            panic!("expected AC sweep");
        };
        assert_eq!(nodes, session.node_names());
        assert_eq!(results.len(), GRID.len());
        // Only the two clamped diodes form singleton stages. The coupled
        // filters still have a coupled block and must use ordinary LU.
        if workers == 1 && private == 2 && cfg!(feature = "experimental-ac-scalar") {
            comparison::check_scalar_reference(&results, &mut expected);
        }
        for (point, reference) in results.iter().zip(&expected) {
            assert_eq!(point.voltages.len(), nodes.len());
            assert_eq!(nodes.len() + point.branch_currents.len(), 100);
            same(point, reference);
        }

        let mut seen = 0;
        let flow = session
            .visit_ac(request.clone(), |point| {
                same(&point, &expected[seen]);
                seen += 1;
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(flow, Continue(()));
        assert_eq!(seen, GRID.len());
    }
    expected.into()
}

// M=EG=XTI=0 keeps CJO and IS fixed as VT tracks temperature.
// Bisect Vj + Rs * Is * (exp(Vj / VT) - 1) = Vterm, then eliminate
// the private anode analytically from the frequency-domain equations.
fn diode(vterm: f64, temp: f64, omega: f64) -> C {
    let vt = 0.025 * (temp + 273.15) / 300.15;
    let (mut lo, mut hi) = (vterm.min(0.), vterm.max(0.));
    for _ in 0..64 {
        let v = lo.midpoint(hi);
        if v + 100. * 1e-7 * (v / vt).exp_m1() > vterm {
            hi = v;
        } else {
            lo = v;
        }
    }
    let g = 1e-7 * (lo / vt).exp() / vt;
    let y = C::new(g, omega * (50e-12 + 7.5e-9 * g));
    y / (1. + 100. * y)
}

#[test]
fn clamped_junctions_recompute_bias_and_keep_both_anodes_private() {
    // The two junctions supply all frequency dependence. Their common
    // cathode has its own DC bias and phase-shifted AC drive.
    let mut deck = String::from(
        "Drev r ref DM\nVrev r 0 DC -0.1 AC 0.6 30\nVfwd f 0 DC 0.4 AC 1 -20\n\
         Dfwd f ref DM\nVref ref 0 DC 0.1 AC 0.2 70\n\
         .model DM D(IS=100n VT=25m RS=100 TT=7.5n CJO=50p M=0 EG=0 XTI=0)\n",
    );
    // 97 public nodes and three voltage-source branches.
    for i in 0..94 {
        writeln!(deck, "Ra{i} ref n{i} 1k\nRb{i} n{i} 0 1k").unwrap();
    }
    let mut session = session(&deck);
    let vr = C::from_polar(0.6, 30_f64.to_radians());
    let vf = C::from_polar(1., -20_f64.to_radians());
    let reference = C::from_polar(0.2, 70_f64.to_radians());
    let divider = reference / (2. + 1000. * GMIN);
    for (temp, bias) in [(27., 0.4), (72., 0.4), (72., 0.21)] {
        let circuit = session.circuit_mut();
        circuit.set_temperature(temp).unwrap();
        circuit
            .elements_mut()
            .iter_mut()
            .find(|e| e.get_name().eq_ignore_ascii_case("Vfwd"))
            .unwrap()
            .set_value(bias);
        for point in check_sweep(&mut session, 2) {
            for (name, voltage) in [("r", vr), ("f", vf), ("ref", reference), ("n93", divider)] {
                let node = session.circuit().get_node_index(name).unwrap();
                near(point.voltages[node - 1], voltage);
            }
            let reverse = (vr - reference) * diode(-0.2, temp, point.omega);
            let forward = (vf - reference) * diode(bias - 0.1, temp, point.omega);
            near(point.branch_currents["vrev"], -reverse - vr * GMIN);
            near(point.branch_currents["vfwd"], -forward - vf * GMIN);
            near(
                point.branch_currents["vref"],
                reverse + forward - GMIN * reference - 94. * (reference - divider) / 1000.,
            );
        }
    }
}

#[test]
fn direct_storage_and_static_series_diode_load_oppositely_wound_filters() {
    let mut deck = String::from(
        "K1 L0 L1 0.5\nVbus bus 0 DC 0 AC 1 15\n\
         .model Charged D(IS=100n VT=25m CJO=15p TT=2n)\n\
         .model Static D(IS=500n VT=25m RS=20)\n",
    );
    // 50 public voltages and 50 named currents. At zero bias the
    // anti-parallel pair on each coupled filter has a known admittance.
    for i in 0..49 {
        let pins = if i % 2 == 0 {
            format!("bus n{i}")
        } else {
            format!("n{i} bus")
        };
        writeln!(deck, "L{i} {pins} 10u\nR{i} n{i} 0 1k").unwrap();
        if i < 2 {
            writeln!(
                deck,
                "Da{i} n{i} 0 Charged\nDb{i} 0 n{i} Static\nC{i} n{i} 0 20p"
            )
            .unwrap();
        }
    }
    let mut session = session(&deck);
    let sweep = check_sweep(&mut session, 0);
    let drive = C::from_polar(1., 15_f64.to_radians());
    for point in &sweep {
        let mut drawn = drive * GMIN;
        for i in 0..49 {
            let mut y = C::new(1e-3 + GMIN, 0.);
            if i < 2 {
                let g = 1e-7 / 0.025;
                y += C::new(
                    g + 5e-7 / (0.025 + 20. * 5e-7),
                    point.omega * (35e-12 + 2e-9 * g),
                );
            }
            // Equal loads and reversed windings give each filter L - M.
            let l = if i < 2 { 5e-6 } else { 10e-6 };
            let v = drive / (1. + C::i() * point.omega * l * y);
            let current = y * v;
            let node = session.circuit().get_node_index(&format!("n{i}")).unwrap();
            near(point.voltages[node - 1], v);
            near(
                point.branch_currents[&format!("l{i}")],
                if i % 2 == 0 { current } else { -current },
            );
            drawn += current;
        }
        near(point.branch_currents["vbus"], -drawn);
    }

    let mut count = 0;
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let flow = session
        .visit_ac(request, |point| {
            same(&point, &sweep[count]);
            count += 1;
            Ok(if count == 2 { Break(()) } else { Continue(()) })
        })
        .unwrap();
    assert_eq!(flow, Break(()));
    assert_eq!(count, 2);
}
