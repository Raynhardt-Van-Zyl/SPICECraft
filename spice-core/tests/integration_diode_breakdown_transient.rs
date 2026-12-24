use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    solver::IntegrationMethod,
};
use std::{fmt::Write, ops::ControlFlow};

const IS: f64 = 1e-9;
const VT: f64 = 0.025;
const KNEE: f64 = 4.3;
const SCALE: f64 = 2. * VT;
const TT: f64 = 45e-9;
const GMIN: f64 = 1e-12;
const STEP: f64 = 1. / (1 << 24) as f64;

fn model(rs: f64, cjo: &str) -> String {
    // Choose IBV to put the corrected knee at exactly 4.3 V. This
    // inverts the matching relation without solving for the knee.
    let ibv = IS * (((5. - KNEE) / SCALE).exp_m1() + KNEE / VT);
    format!(
        ".model DZ D(IS=1n VT=25m N=1.2 BV=5 IBV={ibv} NBV=2 RS={rs} CJO={cjo} VJ=.8 M=.5 TT=45n)"
    )
}

fn current(v: f64) -> f64 {
    if v < -KNEE {
        -IS * ((-v - KNEE) / SCALE).exp()
    } else {
        IS * (v / (1.2 * VT)).exp_m1()
    }
}

fn charge(v: f64) -> f64 {
    // M = 1/2 and all junction voltages are nonpositive.
    2. * 150e-12 * 0.8 * (1. - (1. - v / 0.8).sqrt()) + TT * current(v)
}

/// Displacement current of one Euler step from the charge `before`.
fn euler(drive: f64, rs: f64, before: f64, step: f64) -> f64 {
    let displacement = |v: f64| (charge(v) - before) / step;
    let (mut low, mut high) = (-6., 0.);
    for _ in 0..100 {
        let v = 0.5 * (low + high);
        if v + rs * (current(v) + displacement(v)) < drive {
            low = v;
        } else {
            high = v;
        }
    }
    displacement(low)
}

#[test]
fn both_polarities_conserve_junction_charge_across_the_reverse_knee() {
    // Prescribe intrinsic voltages, then construct the external drive
    // from the discrete charge law. Both mirrored circuits traverse the
    // knee in each direction, starting in equilibrium in breakdown.
    let vj = [
        -5., -4.96, -4.9, -4.65, -4.35, -4.25, -4., -4.25, -4.35, -4.7, -4.95, -5.03,
    ];
    let q = vj.map(charge);
    let stop = (vj.len() - 1) as f64 * STEP;
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
        IntegrationMethod::Gear,
    ] {
        for rs in [0., 47.] {
            let mut expected = vj.map(current);
            for i in 1..vj.len() {
                let delta = (q[i] - q[i - 1]) / STEP;
                expected[i] += delta;
                if i == 1 || method == IntegrationMethod::BackwardEuler {
                    continue;
                }
                // Every sample is a source corner. The displacement current
                // on its right side extrapolates Euler steps over a half and
                // a whole interval. Then the trapezoidal rule applies.
                for _ in 0..100 {
                    let drive = [i - 1, i].map(|n| vj[n] + rs * expected[n]);
                    let near = euler(0.5 * (drive[0] + drive[1]), rs, q[i - 1], 0.5 * STEP);
                    let far = euler(drive[1], rs, q[i - 1], STEP);
                    expected[i] = current(vj[i]) + 2. * delta - (2. * near - far);
                }
            }
            let mut deck = String::new();
            for (name, sign) in [("a", 1.), ("b", -1.)] {
                write!(deck, "V{name} {name} 0 PWL(").unwrap();
                for (i, &v) in vj.iter().enumerate() {
                    write!(
                        deck,
                        " {} {}",
                        i as f64 * STEP,
                        sign * (v + rs * expected[i])
                    )
                    .unwrap();
                }
                deck.push_str(")\n");
            }
            writeln!(deck, "Da a 0 DZ\nDb 0 b DZ\n{}", model(rs, "150p")).unwrap();
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let circuit = session.circuit();
            let mut run = TransientAnalysis::new(stop, STEP).with_method(method);
            run.timestep_controller.min_timestep = STEP;
            let mut i = 0;
            let flow = run
                .visit_window(
                    circuit,
                    0.,
                    Some(STEP),
                    TransientStartup::OperatingPoint,
                    |row| {
                        assert_eq!(row.time, i as f64 * STEP);
                        for (node, source, sign) in [("a", "va", 1.), ("b", "vb", -1.)] {
                            let terminal = row.voltages[circuit.get_node_index(node).unwrap() - 1];
                            let source_current = row.branch_currents[source];
                            let actual = -sign * (source_current + GMIN * terminal);
                            let junction = sign * terminal - rs * actual;
                            assert!(
                                (actual - expected[i]).abs() < 1e-11,
                                "{method:?}, RS={rs}, {source} step {i}: {actual} vs {} A",
                                expected[i]
                            );
                            assert!(
                                (junction - vj[i]).abs() < 1e-9,
                                "{method:?}, RS={rs}, {node} step {i}: {junction} vs {} V",
                                vj[i]
                            );
                        }
                        i += 1;
                        Ok(ControlFlow::Continue(()))
                    },
                )
                .unwrap();
            assert!(flow.is_continue());
            assert_eq!(i, vj.len());
        }
    }
}

#[test]
fn reverse_uic_diffusion_charge_relaxes_from_the_specified_intrinsic_voltage() {
    // With CJO=0 and a constant reverse drive, Ij + TT dIj/dt = Idrive.
    // Invert the avalanche exponential only after integrating the current.
    let drive = -250e-6;
    for rs in [0., 47.] {
        let deck = format!(
            "I1 out 0 250u\nD1 out 0 DZ\n{}\n.IC V(out)=-5\n.TRAN 5n 90n 0 5n UIC\n",
            model(rs, "0")
        );
        let mut session = SimulationSession::from_netlist_strict(&deck, "charge.cir").unwrap();
        let out = session.circuit().get_node_index("out").unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient result")
        };
        let mut junction = current(-5.);
        let mut previous = 0.;
        for (i, (t, terminal)) in result.node_voltage(out).into_iter().enumerate() {
            let h = t - previous;
            // One Euler step followed by trapezoidal steps. The error
            // bound includes the approximately 5 pA simulator shunt.
            let decay = if i == 1 {
                TT / (TT + h)
            } else {
                (2. * TT - h) / (2. * TT + h)
            };
            junction = drive + decay * (junction - drive);
            let expected = -KNEE - SCALE * (-junction / IS).ln() + rs * drive;
            assert!(
                (terminal - expected).abs() < 1e-8,
                "RS={rs} t={t}: {terminal} vs {expected}"
            );
            previous = t;
        }
        assert_eq!(previous, 90e-9);
    }
}
