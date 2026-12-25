//! Steps that the solver refuses in a fixed pattern. Rounding decides that in
//! a real circuit, and differently on each system.
use super::*;
use crate::parser::parse_netlist;
use std::cell::RefCell;

/// Tells for the start and the length of a step whether to refuse it.
type Refusal = Box<dyn FnMut(f64, f64) -> bool>;

thread_local! {
    static REFUSAL: RefCell<Option<Refusal>> = const { RefCell::new(None) };
}

pub(super) fn is_refused(start: f64, step: f64) -> bool {
    REFUSAL.with_borrow_mut(|refuse| refuse.as_mut().is_some_and(|refuse| refuse(start, step)))
}

struct Run {
    counts: TransientStepCounts,
    times: Vec<f64>,
    /// The voltage of `out` at the end, or the message.
    end: std::result::Result<f64, String>,
}

/// A run to 130 ns with a normal minimum step of 5 ps and at most 20,000 steps.
fn run(deck: &str, max_step: Option<f64>, refuse: impl FnMut(f64, f64) -> bool + 'static) -> Run {
    run_to(130e-9, deck, max_step, refuse)
}

fn run_to(
    stop: f64,
    deck: &str,
    max_step: Option<f64>,
    refuse: impl FnMut(f64, f64) -> bool + 'static,
) -> Run {
    let circuit = parse_netlist(deck).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let analysis = TransientAnalysis::new(stop, 5e-9);
    let mut counts = TransientStepCounts::default();
    let mut times = Vec::new();
    let mut last = f64::NAN;
    REFUSAL.set(Some(Box::new(refuse)));
    let result = analysis.integrate(
        &circuit,
        0.0,
        max_step,
        TransientStartup::OperatingPoint,
        20_000,
        Some(&mut counts),
        |solution, state| {
            times.push(state.time);
            last = solution[out];
            Ok(ControlFlow::Continue(()))
        },
    );
    REFUSAL.set(None);
    let end = result.map(|_| last).map_err(|error| error.to_string());
    Run { counts, times, end }
}

/// An edge without duration at 100 ns, 20 ns after a ramp, and a diode.
fn deck(load: &str) -> String {
    format!(
        "Vin in 0 PULSE(0 .5 20n 10n 10n 40n 5u)\nVg g 0 PULSE(0 .5 100n 0 0 1u 5u)\n\
         R1 in out 1k\nR2 g out 10k\nD1 out 0 DX\n.model DX D(IS=1E-14)\n{load}"
    )
}

#[test]
fn a_delayed_edge_does_not_stay_ahead_of_the_run() {
    // The step to the edge has 5 fs. The next lengths are 40 fs, 320 fs and 1 ps.
    for load in ["", "C1 out 0 10p\n"] {
        for max_step in [None, Some(5e-9)] {
            let deck = deck(load);
            let free = run(&deck, max_step, |_, _| false);
            for shortest in [10e-15, 100e-15, 500e-15] {
                let near = |t: f64| (99e-9..101e-9).contains(&t);
                let held = run(&deck, max_step, move |t, h| near(t) && h < shortest);
                assert!(held.end.is_ok(), "{:?}", held.end);
                let refused = held.counts.rejected();
                assert!((1..=8).contains(&refused), "{refused} for {shortest:e} s");
                let error = held.end.unwrap() - free.end.clone().unwrap();
                assert!(error.abs() < 1e-6, "{error} V for {shortest:e} s");
                assert!(held.times.windows(2).all(|t| t[0] < t[1]));
            }
        }
    }
}

#[test]
fn an_edge_that_is_delayed_once_keeps_the_sample_before_it() {
    let deck = deck("C1 out 0 10p\n");
    let mut is_first = true;
    let held = run(&deck, None, move |t, h| {
        (99e-9..101e-9).contains(&t) && h < 10e-15 && std::mem::take(&mut is_first)
    });
    assert!(held.end.is_ok(), "{:?}", held.end);
    assert_eq!(held.counts.rejected(), 1);
    // The edge moves by 7 of the 5 fs steps, and the sample stays 5 fs before it.
    let near = |t: &&f64| (**t - 100e-9).abs() < 50e-15;
    let times: Vec<f64> = held.times.iter().filter(near).copied().collect();
    let [.., before, edge] = times[..] else {
        panic!("{times:?}")
    };
    assert!((edge - 100.000035e-9).abs() < 1e-18, "{times:?}");
    assert!((edge - before - 5e-15).abs() < 1e-18, "{times:?}");
}

#[test]
fn random_refusals_of_short_steps_stay_few() {
    let switch = "S1 out z g 0 SM\nRZ z 0 1k\nC1 z 0 1p\n.model SM SW(VT=.2 RON=1K ROFF=1MEG)\n";
    for load in ["", "C1 out 0 10p\n", switch] {
        for max_step in [None, Some(5e-9)] {
            let free = run(&deck(load), max_step, |_, _| false);
            for seed in 1..=4_u64 {
                let mut random = seed;
                // Refuse one half of the steps that are below 1 ps.
                let held = run(&deck(load), max_step, move |_, h| {
                    random = random
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    h < 0.9e-12 && random >> 63 == 1
                });
                assert!(held.end.is_ok(), "{:?} for {seed}", held.end);
                let more = held
                    .counts
                    .rejected()
                    .saturating_sub(free.counts.rejected());
                assert!(more < 20, "{more} refusals for {seed}");
            }
        }
    }
}

/// The switch changes at 52 ns.
const SWITCHED: &str = "Vin in 0 PWL(0 0 130n .5)\nS1 in out in 0 SM\nR1 out 0 1k\nC1 out 0 1p\n\
    D1 out 0 DX\n.model DX D(IS=1E-14)\n.model SM SW(VT=.2 RON=1K ROFF=1MEG)\n";

#[test]
fn the_steps_after_a_switch_do_not_get_shorter_than_one_that_worked() {
    let free = run(SWITCHED, None, |_, _| false);
    // After the change, the first step below 1 ps fails at each time.
    let mut last = f64::NAN;
    let held = run(SWITCHED, None, move |t, h| {
        let is_new = t != last;
        last = t;
        t > 52e-9 && h < 1e-12 && is_new
    });
    let more = held.counts.rejected() - free.counts.rejected();
    assert!((1..=8).contains(&more), "{more} refusals");
    assert!((held.end.unwrap() - free.end.unwrap()).abs() < 1e-6);
}

#[test]
fn a_single_refusal_after_a_switch_does_not_change_the_short_steps() {
    let mut is_first = true;
    let held = run(SWITCHED, None, move |t, h| {
        t > 52e-9 && h < 1e-12 && std::mem::take(&mut is_first)
    });
    assert!(held.end.is_ok(), "{:?}", held.end);
    let after = held.times.iter().position(|&t| t > 52e-9).unwrap();
    let steps: Vec<f64> = held.times[after..]
        .windows(2)
        .map(|t| t[1] - t[0])
        .collect();
    // The first step is eight times as long as the failed one, and the next is not.
    assert!(steps[1] < 0.5 * steps[0], "{:?}", &steps[..3]);
}

#[test]
fn each_edge_may_need_some_longer_steps() {
    // 40 edges with a distance of 0.1 ps, all within one normal minimum step.
    let mut points = String::from("0 0");
    for i in 0..40 {
        points += &format!(" {}p {}", 1000.0 + 0.1 * f64::from(i), i % 2);
    }
    let deck = format!(
        "Vin in 0 PWL({points})\nR1 in out 1k\nC1 out 0 1p\nD1 out 0 DX\n.model DX D(IS=1E-14)\n"
    );
    let mut last = f64::NAN;
    let held = run_to(20e-9, &deck, None, move |t, h| {
        let is_new = t != last;
        last = t;
        t > 999e-12 && h < 1e-12 && is_new
    });
    assert!(held.end.is_ok(), "{:?}", held.end);
    assert!(held.counts.rejected() > MAX_RETRIES);
}

#[test]
fn switches_may_need_longer_steps_in_the_whole_run() {
    let deck = "Vin in 0 SIN(0 .5 1G)\nS1 in out in 0 SM\nR1 out 0 1k\nC1 out 0 1p\n\
                D1 out 0 DX\n.model DX D(IS=1E-14)\n.model SM SW(VT=.2 RON=1K ROFF=1MEG)\n";
    let held = run_to(40e-9, deck, Some(5e-9), |_, h| h < 100e-15);
    assert!(held.end.is_ok(), "{:?}", held.end);
    assert!(held.counts.rejected() > 3 * MAX_RETRIES);
}

#[test]
fn a_run_stops_if_longer_steps_never_get_past_an_edge() {
    // The sine allows steps of 14 fs, and so the longer steps cannot reach the edge.
    let deck = "Vin in 0 PULSE(0 .5 20p 0 0 1n 5u)\nVs s 0 SIN(0 1 1000G)\nR1 in out 1k\n\
                R2 s out 1MEG\nC1 out 0 1p\nD1 out 0 DX\n.model DX D(IS=1E-14)\n";
    let mut last = f64::NAN;
    let mut start = f64::NAN;
    let held = run_to(40e-12, deck, None, move |t, _| {
        let is_new = t != last;
        last = t;
        if t > 19.9e-12 && start.is_nan() {
            start = t;
        }
        is_new && t >= start
    });
    let refused = held.counts.rejected();
    assert_eq!(refused, MAX_RETRIES + 1);
    let error = held.end.unwrap_err();
    assert!(error.contains("transient solve failed"), "{error}");
}

#[test]
fn a_saturated_transistor_passes_an_edge_with_few_refusals() {
    // The last digits of the resistors decide which short steps fail. These runs
    // needed more than 100,000 steps on Windows.
    for k in [21, 82, 107] {
        let load = 470.0 * (1.0 + f64::from(k) * 1e-15);
        let base = 1000.0 * (1.0 + f64::from(k) * 2.3e-15);
        let circuit = parse_netlist(&format!(
            "Vcc vcc 0 9\nVin in 0 PULSE(0 5 120n 10n 10n 240n 5u)\n\
             Vg g 0 PULSE(0 5 380n 0 0 1u 5u)\nCG g 0 1n\nRG g b 10k\nRB in b {base:e}\n\
             RL vcc c {load:e}\nQ1 c1 b1 e1 QX\nRB1 b b1 1\nRC1 c c1 .3\nRE1 e1 0 .5\n\
             .model QX NPN(IS=1.8E-14 BF=400 VAF=80 IKF=.1 ISE=5E-14 NE=1.46 BR=35.5 \
             CJE=1.3E-11 CJC=4E-12 TF=6.4E-10 TR=5.07E-8)"
        ))
        .unwrap();
        let mut counts = TransientStepCounts::default();
        let flow = TransientAnalysis::new(400e-9, 5e-9).integrate(
            &circuit,
            0.0,
            Some(5e-9),
            TransientStartup::OperatingPoint,
            5_000,
            Some(&mut counts),
            |_, _| Ok(ControlFlow::Continue(())),
        );
        assert!(flow.unwrap().is_continue());
        assert!(counts.rejected() <= 32, "{} for {k}", counts.rejected());
    }
}
