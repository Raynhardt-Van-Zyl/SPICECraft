//! A switch crossing a threshold inside a step must not apply its new
//! conductance over the interval that led up to the crossing.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

// Switch and solver conductances in siemens.
const ON: f64 = 1.;
const OFF: f64 = 1e-12;
const SHUNT: f64 = 1e-12;
const SUPPLY: f64 = 10.;

// The switch feeds a parallel RC load. Its voltage is continuous as
// the Thévenin voltage and the time constant change at each threshold.
fn equilibrium(switch: f64, load: f64) -> f64 {
    SUPPLY * switch / (switch + load + SHUNT)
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
            let expected = response(initial, after, load, 1e-9, (time - 105e-9).max(0.));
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
    // W senses current delivered by the zero-volt source, i.e. -I(Vsense).
    for (pins, it, falling) in [("sense 0", "525u", false), ("0 sense", "-525u", true)] {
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
                let expected = if time < fall {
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
