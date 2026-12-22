//! A switch crossing a threshold inside a step must not apply its new
//! conductance over the interval that led up to the crossing.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup, TransientStepCounts},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
};
use std::ops::ControlFlow::Continue;

// Switch and solver conductances in siemens.
const ON: f64 = 1.;
const OFF: f64 = 1e-12;
const SHUNT: f64 = 1e-12;

// Voltage across a parallel RC load per volt of supply. It is continuous
// as the Thévenin voltage and time constant change at each threshold.
fn equilibrium(switch: f64, load: f64) -> f64 {
    switch / (switch + load + SHUNT)
}

fn response(start: f64, switch: f64, load: f64, cap: f64, elapsed: f64) -> f64 {
    let rate = (switch + load + SHUNT) / cap;
    start + (start - equilibrium(switch, load)) * (-elapsed * rate).exp_m1()
}

fn check_ramp(drive: &str, falling: bool) {
    // Both ramps reach 52.5% at 105 ns, only 10 ps before the stop.
    // Use a 1 Ω load on turn-off so both tests have a 1 ns time constant.
    let (before, after, resistance) = if falling {
        (ON, OFF, 1.)
    } else {
        (OFF, ON, 100e3)
    };
    let load = 1. / resistance;
    let initial = equilibrium(before, load);
    for step in ["2n", "1.7n", "1n", "0.73n"] {
        let deck = format!(
            "Vs vdd 0 10\n{drive}\nR1 out 0 {resistance}\nC1 out 0 1n\n.tran {step} 105.01n\n.end\n",
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient {
            result,
            nodes,
            stop_time,
            ..
        } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a transient trace")
        };
        let out = nodes.iter().position(|name| name == "out").unwrap();
        assert_eq!(result.time_points.last(), Some(&stop_time));
        assert!(result.time_points.windows(2).all(|w| w[0] < w[1]));
        for (&time, row) in result.time_points.iter().zip(&result.voltages) {
            let expected = 10. * response(initial, after, load, 1e-9, (time - 105e-9).max(0.));
            // Even a single Euler restart over the last 10 ps has < 0.5 mV
            // truncation error. There is no charging before the threshold.
            let tolerance = if time < 105e-9 { 1e-8 } else { 6e-4 };
            assert!(
                (row[out] - expected).abs() < tolerance,
                "{drive}, step {step}, t={time:e}: {} V vs {expected} V",
                row[out]
            );
        }
    }
}

#[test]
fn a_voltage_controlled_switch_preserves_charge_on_both_sides_of_the_threshold() {
    for (pins, vt, falling) in [("g 0", 0.525, false), ("0 g", -0.525, true)] {
        check_ramp(
            &format!(
                "Vg g 0 PWL(0 0 200n 1)\nS1 vdd out {pins} SW1\n\
             .model SW1 SW(RON=1 ROFF=1e12 VT={vt})"
            ),
            falling,
        );
    }
}

#[test]
fn a_current_controlled_switch_uses_the_signed_sense_current() {
    // Igate draws its current out of the sense node, so I(Vsense) is
    // positive when the source's positive terminal is at ground.
    for (pins, it, falling) in [("0 sense", "525u", false), ("sense 0", "-525u", true)] {
        check_ramp(
            &format!(
                "Igate sense 0 PWL(0 0 200n 1m)\nVsense {pins} 0\nW1 vdd out Vsense M\n\
             .model M CSW(RON=1 ROFF=1e12 IT={it})"
            ),
            falling,
        );
    }
}

#[test]
fn a_triangular_gate_pulse_preserves_both_rc_segments_on_refined_grids() {
    let circuit = parse_netlist(
        "Vs vdd 0 10\nVg g 0 PWL(0 0 200p 1 400p 0)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=0.526)\nR1 out 0 1\nC1 out 0 100p\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let (rise, fall, stop) = (105.2e-12, 294.8e-12, 500e-12);
    let initial = equilibrium(OFF, 1.);
    let charged = response(initial, ON, 1., 100e-12, fall - rise);
    for method in [
        IntegrationMethod::Trapezoidal,
        IntegrationMethod::Gear,
        IntegrationMethod::BackwardEuler,
    ] {
        for limit in [1e-12, 0.5e-12, 0.25e-12] {
            let trace = TransientAnalysis::new(stop, 4e-12)
                .with_method(method)
                .run_window_with_startup(
                    &circuit,
                    0.,
                    Some(limit),
                    TransientStartup::OperatingPoint,
                )
                .unwrap();
            assert_eq!(trace.time_points.last(), Some(&stop));
            assert!(trace
                .time_points
                .windows(2)
                .all(|w| w[0] < w[1] && w[1] - w[0] <= limit + stop * 2. * f64::EPSILON));
            // The shorter RC time constant is 50 ps. Bound the error at
            // every accepted point, allowing a first-order restart at each edge.
            let ratio = limit / 50e-12;
            let tolerance = if method == IntegrationMethod::BackwardEuler {
                1.5 * ratio
            } else {
                8. * ratio * ratio
            };
            for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
                let expected = 10.
                    * if time < fall {
                        response(initial, ON, 1., 100e-12, (time - rise).max(0.))
                    } else {
                        response(charged, OFF, 1., 100e-12, time - fall)
                    };
                assert!(
                    (row[out] - expected).abs() < tolerance,
                    "{method:?}, limit={limit:e}, t={time:e}: {} V vs {expected} V",
                    row[out]
                );
            }
        }
    }
}

#[test]
fn rejected_crossing_trials_do_not_advance_the_gate_or_output_capacitor() {
    let session = SimulationSession::from_netlist(
        "Vs vdd 0 1\nIg 0 g 1m\nCg g 0 1n\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.5253)\nR1 out 0 100k\nC1 out 0 1n\n\
         .tran 2n 525.31n UIC\n.end\n",
    )
    .unwrap();
    let gate = session.circuit().get_node_index("g").unwrap() - 1;
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    // Cg dV/dt = Ig - Gmin V, starting at zero. Solve for Vg = 0.5253 V.
    let tau = 1e-9 / SHUNT;
    let asymptote = 1e-3 / SHUNT;
    let crossing = -tau * (-0.5253 / asymptote).ln_1p();
    let mut counts = TransientStepCounts::default();
    let mut previous = None;
    let mut visited = 0;
    let flow = session
        .visit_transient_with_counts(request, &mut counts, |sample| {
            let t = sample.time;
            if let Some(last) = previous {
                assert!(t > last);
            } else {
                assert_eq!(t, 0.);
            }
            previous = Some(t);
            visited += 1;
            let ramp = -asymptote * (-t / tau).exp_m1();
            assert!(
                (sample.voltages[gate] - ramp).abs() < 1e-10,
                "gate at {t:e}"
            );
            // UIC starts C1 uncharged. Include the pre-crossing leakage via ROFF.
            let leakage = response(0., OFF, 1e-5, 1e-9, t.min(crossing));
            let expected = response(leakage, ON, 1e-5, 1e-9, (t - crossing).max(0.));
            let voltage = sample.voltages[out];
            assert!(
                (voltage - expected).abs() < 6e-5,
                "at {t:e}: {voltage} V vs {expected} V"
            );
            Ok(Continue(()))
        })
        .unwrap();
    assert_eq!(flow, Continue(()));
    assert!((previous.unwrap() - 525.31e-9).abs() < 1e-21);
    assert_eq!(visited, counts.accepted + 1);
    assert!(counts.rejected() > 0);
}
