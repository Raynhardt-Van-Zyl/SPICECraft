//! Opt-in numerical study. Reproduction and equations in benchmarks/transient.md.
use num_complex::Complex64;
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup, TransientStepCounts},
    parser::parse_netlist,
    solver::IntegrationMethod,
};
use std::{f64::consts::TAU, ops::ControlFlow};

const STOP: f64 = 12e-6;
const INTERVALS: usize = 1200;
const RLC: &str = "R1 in mid 200\nL1 mid out 1m\nC1 out 0 1n";
const OMEGA: f64 = 1e6;
const G: f64 = 1e-12; // Solver shunt at each non-ground node, in siemens.

#[derive(Clone, Copy, Debug)]
enum Case {
    Rc,
    Rl,
    Ring,
    Resonance,
}

impl Case {
    fn deck(self) -> String {
        match self {
            Self::Rc => "Vin in 0 1\nR1 in out 1k\nC1 out 0 1n".into(),
            Self::Rl => "Vin in 0 1\nL1 in out 1m\nR1 out 0 1k".into(),
            Self::Ring => format!("Vin in 0 1\n{RLC}"),
            Self::Resonance => format!("Vin in 0 SIN(0 1 {})\n{RLC}", OMEGA / TAU),
        }
    }

    fn exact(self, t: f64) -> f64 {
        let load = 1e-3 + G;
        match self {
            Self::Rc => return -(-t * load / 1e-9).exp_m1() * 1e-3 / load,
            Self::Rl => return -(-t / (1e-3 * load)).exp_m1(),
            _ => {}
        }

        // Reduce the shunted feed to a Thévenin drive. The particular
        // solution f(t) is constant for the step and sinusoidal at resonance.
        let (l, c) = (1e-3, 1e-9);
        let gain = 1. / (1. + 200. * G);
        let r = 200. * gain;
        let a = (r / l + G / c) / 2.;
        let b = 1. + r * G;
        let wd = (b / (l * c) - a * a).sqrt();
        let (f, f0, df0) = if matches!(self, Self::Ring) {
            (gain / b, gain / b, 0.)
        } else {
            let h = gain / Complex64::new(b - l * c * OMEGA * OMEGA, (r * c + l * G) * OMEGA);
            let (sin, cos) = (OMEGA * t).sin_cos();
            (h.re * sin + h.im * cos, h.im, h.re * OMEGA)
        };
        // Cancel the initial value and slope to give zero charge and flux.
        let (sin, cos) = (wd * t).sin_cos();
        f - (-a * t).exp() * (f0 * cos + (df0 + a * f0) * sin / wd)
    }
}

fn measure(case: Case, method: IntegrationMethod, reltol: f64, initial: f64) {
    let circuit = parse_netlist(&case.deck()).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let mut run = TransientAnalysis::new(STOP, initial).with_method(method);
    // Isolate changes to the initial interval from the default bounds it sets.
    run.timestep_controller.min_timestep = 1e-9;
    run.timestep_controller.max_timestep = 100e-6;
    run.timestep_controller.reltol = reltol;

    let mut previous = None;
    let mut steps = 0;
    let mut first = (0., 0.);
    let mut tick = 1;
    let mut worst = 0_f64;
    let mut interpolation = 0_f64;
    let mut counts = TransientStepCounts::default();
    let status = run
        .visit_window_with_counts(
            &circuit,
            0.,
            None,
            TransientStartup::UseInitialConditions,
            &mut counts,
            |sample| {
                let t = sample.time;
                let v = sample.voltages[out];
                let exact = case.exact(t);
                assert!(v.is_finite() && exact.is_finite());
                let Some((t0, v0, exact0)) = previous.replace((t, v, exact)) else {
                    assert_eq!(t, 0.);
                    assert!((v - exact).abs() < 1e-14);
                    return Ok(ControlFlow::Continue(()));
                };
                assert!(t > t0);
                steps += 1;
                if steps == 1 {
                    first = (t, (v - exact).abs());
                }
                // Interpolate both the solver and analytic samples over the same
                // interval, measuring the grid error and interpolation alone.
                while tick <= INTERVALS {
                    let target = STOP * (tick as f64 / INTERVALS as f64);
                    if target > t {
                        break;
                    }
                    let w = (target - t0) / (t - t0);
                    let reference = case.exact(target);
                    assert!((0.0..=1.0).contains(&w) && reference.is_finite());
                    let error =
                        |left: f64, right: f64| ((1. - w) * left + w * right - reference).abs();
                    worst = worst.max(error(v0, v));
                    interpolation = interpolation.max(error(exact0, exact));
                    tick += 1;
                }
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();

    assert_eq!(status, ControlFlow::Continue(()));
    assert_eq!(tick, INTERVALS + 1);
    assert_eq!(counts.accepted, steps);
    assert_eq!(counts.unavailable_estimates, 0);
    let (last, value, exact) = previous.unwrap();
    assert_eq!(last, STOP);
    let end = (value - exact).abs();
    println!(
        "| {case:?} | {method:?} | {reltol:e} | {} | {steps} | {:.3} | {:.3e} | \
         {worst:.3e} | {interpolation:.3e} | {end:.3e} | {} | {} |",
        initial * 1e9,
        first.0 * 1e9,
        first.1,
        counts.rejected(),
        counts.estimate_solves,
    );
}

#[test]
#[ignore = "opt-in convergence study, see benchmarks/transient.md"]
fn transient_convergence() {
    println!(
        "\n| Circuit | Method | reltol | Request (ns) | Steps | First (ns) | \
         First error (V) | Worst error (V) | Interp (V) | Final error (V) | Rejected | Half solves |"
    );
    println!("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for case in [Case::Rc, Case::Rl, Case::Ring, Case::Resonance] {
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                measure(case, method, reltol, 1e-6);
            }
            if matches!(case, Case::Ring | Case::Resonance) {
                measure(case, method, 1e-3, 1e-9);
            }
        }
    }
}
