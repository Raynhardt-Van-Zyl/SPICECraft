//! Analytical qualification for coupled windings. See benchmarks/passive_mutual.md.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup::UseInitialConditions, TransientStepCounts},
    parser::parse_netlist,
};
use std::ops::ControlFlow::Continue;

const R: f64 = 1e3;
const Y: f64 = 1. / R + 1e-12; // Include the solver's shunt at p and s.
const TAU: f64 = 1e-3 * Y; // L = 1 mH.

#[derive(Debug, Clone, Copy)]
enum Load {
    Matched,
    Short,
}

impl Load {
    // Both currents enter the dotted terminal. With equal terminations,
    // the sum and difference see L+M and L−M. A short instead holds
    // secondary flux constant, hence i2 = −k i1 and Leq = L(1−k²).
    fn reference(self, k: f64, t: f64) -> [f64; 4] {
        let initial = 1. / (R * Y);
        let decay = |factor: f64| (-t / (TAU * factor)).exp();
        let (p, s) = match self {
            Self::Matched => {
                let sum = initial * decay(1. + k);
                let diff = initial * decay(1. - k);
                ((sum + diff) * 0.5, (sum - diff) * 0.5)
            }
            Self::Short => (initial * decay(1. - k * k), 0.),
        };
        let i1 = 1. / R - Y * p;
        let i2 = match self {
            Self::Matched => -Y * s,
            Self::Short => -k * i1,
        };
        [p, s, i1, i2]
    }
}

#[derive(Default, Debug)]
struct Trace {
    first: f64,
    peak_v: f64,
    peak_i: f64,
    last: [f64; 4],
    counts: TransientStepCounts,
}

fn run(load: Load, k: f64, drive: f64, analysis: &TransientAnalysis, max: Option<f64>) -> Trace {
    let termination = match load {
        Load::Matched => "R2 s 0 1k",
        Load::Short => "V2 s 0 0",
    };
    let circuit = parse_netlist(&format!(
        "V1 in 0 {drive}\nR1 in p 1k\nL1 p 0 1m\n{termination}\nL2 s 0 1m\nK1 L1 L2 {k}"
    ))
    .unwrap();
    let p = circuit.get_node_index("p").unwrap() - 1;
    let s = circuit.get_node_index("s").unwrap() - 1;
    let mut trace = Trace::default();
    let mut samples = 0;
    let mut previous = None;
    let status = analysis
        .visit_window_with_counts(
            &circuit,
            0.,
            max,
            UseInitialConditions,
            &mut trace.counts,
            |point| {
                let t = point.time;
                assert!(previous.is_none_or(|old| old < t));
                previous = Some(t);
                if samples == 0 {
                    assert_eq!(t, 0.);
                } else if samples == 1 {
                    trace.first = t;
                }
                samples += 1;
                trace.last = [
                    point.voltages[p],
                    point.voltages[s],
                    point.branch_currents["l1"],
                    point.branch_currents["l2"],
                ]
                .map(|v| v / drive);
                assert!(trace.last.iter().all(|v| v.is_finite()));
                let [vp, vs, i1, i2] = load.reference(k, t);
                trace.peak_v = trace
                    .peak_v
                    .max((vp - trace.last[0]).abs())
                    .max((vs - trace.last[1]).abs());
                trace.peak_i = trace
                    .peak_i
                    .max((i1 - trace.last[2]).abs())
                    .max((i2 - trace.last[3]).abs());
                Ok(Continue(()))
            },
        )
        .unwrap();
    assert_eq!(status, Continue(()));
    assert_eq!(previous, Some(analysis.stop_time));
    assert_eq!(samples, trace.counts.accepted + 1);
    assert_eq!(trace.counts.rejected(), trace.counts.startup_rejections);
    assert_eq!(trace.counts.unavailable_estimates, 0);
    println!(
        "{load:?} k={k} drive={drive:e} stop={:e} min={:e} max={max:?} {trace:?}",
        analysis.stop_time, analysis.timestep_controller.min_timestep
    );
    trace
}

#[test]
fn adaptive_startup_resolves_both_winding_currents() {
    for (load, k, drive, step) in [
        (Load::Matched, 0.99, 1., 20e-9),
        (Load::Matched, -0.99, 1., 20e-9),
        (Load::Matched, -0.99, 1e-3, 20e-9),
        (Load::Matched, 0.999, 1., 2e-9),
        (Load::Short, 0.99, 1., 40e-9),
    ] {
        let trace = run(load, k, drive, &TransientAnalysis::new(2e-6, step), None);
        // Compare both ports on a voltage scale. Allow 4 µV per volt
        // of drive, with a 10 nV (10 pA across 1 kΩ) absolute floor.
        let error = drive * trace.peak_v.max(R * trace.peak_i);
        assert!(error < (4e-6 * drive).max(10e-9), "{trace:?}");
        assert!(trace.counts.startup_rejections > 0 && trace.first < step);
        assert!(trace.counts.estimate_solves >= 2 * trace.counts.startup_rejections);
    }
}

#[test]
fn small_signal_tail_stays_within_the_absolute_tolerance() {
    let analysis = TransientAnalysis::new(20e-6, 20e-9);
    let drive = 1e-3;
    let trace = run(Load::Matched, -0.99, drive, &analysis, None);
    let error = drive * trace.peak_v.max(R * trace.peak_i);
    assert!(error < analysis.timestep_controller.abstol, "{trace:?}");
}

#[test]
fn explicit_maximum_retains_the_requested_first_euler_step() {
    let h = 20e-9;
    let k = 0.99;
    let trace = run(Load::Matched, k, 1., &TransientAnalysis::new(h, h), Some(h));
    let euler = |factor: f64| 1. / (1. + h / (TAU * factor));
    let s = (euler(1. + k) - euler(1. - k)) / (2. * R * Y);
    assert_eq!(trace.first, h);
    assert_eq!(trace.counts.accepted, 1);
    assert_eq!(trace.counts.estimate_solves, 0);
    assert!((trace.last[1] - s).abs() < 1e-12);
}

#[test]
fn fast_leakage_mode_respects_the_configured_timestep_floor() {
    let mut analysis = TransientAnalysis::new(20e-9, 20e-9);
    let default = run(Load::Matched, 0.9999, 1., &analysis, None);
    assert!(default.first >= analysis.timestep_controller.min_timestep);
    assert!(default.counts.startup_rejections > 0);
    // With a 100 ps leakage time constant the default 20 ps floor is coarse.
    analysis.timestep_controller.min_timestep = 1e-13;
    let finer = run(Load::Matched, 0.9999, 1., &analysis, None);
    assert!(finer.first < default.first);
    assert!(finer.peak_v < 4e-6 && finer.peak_i < 4e-9, "{finer:?}");
}
