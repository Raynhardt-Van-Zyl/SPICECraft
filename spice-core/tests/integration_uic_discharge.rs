//! A capacitor voltage given with UIC can force a junction far into
//! conduction. Its excess charge then leaves within a fraction of a step.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const METHODS: [IntegrationMethod; 3] = [
    IntegrationMethod::BackwardEuler,
    IntegrationMethod::Trapezoidal,
    IntegrationMethod::Gear,
];

fn trace(deck: &str, analysis: TransientAnalysis, limit: Option<f64>, name: &str) -> Vec<f64> {
    let startup = TransientStartup::UseInitialConditions;
    trace_from(startup, deck, analysis, limit, name)
}

fn trace_from(
    startup: TransientStartup,
    deck: &str,
    analysis: TransientAnalysis,
    limit: Option<f64>,
    name: &str,
) -> Vec<f64> {
    let circuit = parse_netlist(deck).unwrap();
    let node = circuit.get_node_index(name).unwrap() - 1;
    analysis
        .run_window_with_startup(&circuit, 0., limit, startup)
        .unwrap()
        .voltages
        .iter()
        .map(|nodes| nodes[node])
        .collect()
}

#[test]
fn an_overdriven_junction_decays_without_reversing() {
    let thermal = 8.617_333_262_145e-5 * 300.15;
    // A 10 uA bias settles at IS/BF (exp(V/Vt) - 1), with BF = 1 for a diode.
    for (junction, scale) in [
        ("Q1 c b 0 Q\n.model Q NPN(IS=1f BF=100 TF=2n)", 1e-17_f64),
        (
            "Q1 c b 0 Q\n.model Q NPN(IS=1f BF=100 TF=2n CJE=20p CJC=5p)",
            1e-17,
        ),
        ("D1 b 0 D\n.model D D(IS=1f TT=200n)", 1e-15),
        ("D1 b 0 D\n.model D D(IS=1f TT=1n CJO=20p)", 1e-15),
        // The source edges clip early steps, which changes the Gear formula.
        (
            "V9 p 0 PWL(0 0 200p 1 500p 0)\nR9 p 0 1k\nD1 b 0 D\n.model D D(IS=1f TT=1p)",
            1e-15,
        ),
    ] {
        let deck =
            format!("V1 a 0 5\nVcc vcc 0 5\nC1 a b 1n\nIb 0 b 10u\nRc vcc c 1k\n{junction}\n");
        let final_bias = thermal * (1e-5 / scale).ln_1p();
        for method in METHODS {
            // Coarser steps leave more of the solver's voltage tolerance.
            let (step, tolerance) = if junction.starts_with("V9") {
                (1e-6, 2e-6)
            } else {
                (100e-9, 1e-7)
            };
            let analysis = TransientAnalysis::new(200e-6, step).with_method(method);
            let base = trace(&deck, analysis, None, "b");
            assert!((base[0] - 5.).abs() < 1e-9);
            let rise = base.windows(2).map(|v| v[1] - v[0]).fold(0., f64::max);
            assert!(rise < 1e-4, "{method:?} {junction}: {rise:e}");
            let error = base.last().unwrap() - final_bias;
            assert!(error.abs() < tolerance, "{method:?} {junction}: {error:e}");
        }
    }
}

#[test]
fn a_junction_that_depletion_takes_over_stays_forward() {
    // One step takes these junctions from diffusion to depletion charge.
    // The resistor then discharges them to zero.
    for (polarity, deck) in [
        (
            1.,
            "V1 a 0 1\nC1 a b 10p\nRb b 0 100k\nQ1 c b 0 Q\nVcc vcc 0 5\nRc vcc c 1k\n\
             .model Q NPN(IS=1f BF=100 TF=300p CJE=25p CJC=8p)\n",
        ),
        (
            -1.,
            "V1 a 0 -1\nC1 a b 10p\nRb b 0 100k\nQ1 c b 0 Q\nVcc vcc 0 -5\nRc vcc c 1k\n\
             .model Q PNP(IS=1f BF=100 TF=300p CJE=25p CJC=8p)\n",
        ),
        (
            1.,
            "V1 a 0 1.2\nC1 a b 100p\nRb b 0 175k\nQ1 c b 0 Q\nVcc vcc 0 5\nRc vcc c 1k\n\
             .model Q NPN(IS=10f BF=50 TF=87.2p TR=100n CJE=100p CJC=4p)\n",
        ),
        (
            1.,
            "V1 a 0 1\nC1 a b 10p\nRb b 0 100k\nD1 b 0 D\n.model D D(IS=1f TT=300p CJO=25p)\n",
        ),
    ] {
        for (method, step) in METHODS.into_iter().flat_map(|m| [(m, 1e-6), (m, 1e-5)]) {
            let analysis = TransientAnalysis::new(500e-6, step).with_method(method);
            let base = trace(deck, analysis, None, "b");
            let lowest = base.iter().map(|v| polarity * v).fold(1., f64::min);
            assert!(lowest > -1e-3, "{method:?} {step} {deck}: {lowest:e}");
            assert!(base.last().unwrap().abs() < 1e-3, "{method:?} {deck}");
        }
    }
}

#[test]
fn an_unrelated_oscillation_keeps_its_amplitude() {
    // Backward Euler would damp the lossless 159 kHz tank within the run.
    let tank = "L1 t 0 1m IC=0\nC1 t 0 1n IC=1\n";
    for switched in [
        // The rectifier starts in forward, then in reverse bias.
        "V1 in 0 SIN(0 5 100k 0 0 90)\nD1 in out D\nRl out 0 1k\n.ic v(out)=4.2\n\
         .model D D(IS=1f TT=50n)\n",
        "V1 in 0 SIN(0 5 100k 0 0 -90)\nD1 in out D\nRl out 0 1k\nC2 out 0 10n IC=0\n\
         .model D D(IS=1f TT=50n)\n",
        "V1 in 0 PULSE(5 0 1u 50n 50n 4u 10u)\nRb in b 10k\n.ic v(b)=0.7\nRc vcc c 1k\n\
         Vcc vcc 0 5\nQ1 c b 0 Q\n.model Q NPN(IS=1f BF=100 TF=2n)\n",
        // C2 keeps the diode in conduction for the whole run.
        "C2 e 0 1.9n IC=5\nR2 e d 2k\nD1 d 0 D\n.ic v(d)=0.74\n\
         .model D D(IS=1f TT=50n)\n",
    ] {
        let circuit = format!("{tank}{switched}");
        let analysis = TransientAnalysis::new(500e-6, 100e-6);
        let voltage = trace(&circuit, analysis, Some(100e-9), "t");
        let tail = &voltage[voltage.len() * 9 / 10..];
        let peak = tail.iter().fold(0_f64, |peak, v| peak.max(v.abs()));
        assert!((peak - 1.).abs() < 0.015, "{switched}: {peak}");
    }
}

#[test]
fn a_junction_that_starts_in_equilibrium_needs_no_euler_steps() {
    // The diode current falls by 5% per step for the first 14 us, as the
    // voltage of Ce. The step at V1 rings the lossless tank between 0 and 2 V.
    let deck = "V1 in 0 PULSE(0 1 0 1n 1n 1 2)\nL1 in t 1m\nC1 t 0 1n\n\
                V2 e 0 PULSE(1 0 0 1p 1p 1 2)\nRe e x 2k\nCe x 0 1n\nG1 0 d x 0 1m\nIb 0 d 1u\n\
                D1 d 0 D\n.model D D(IS=1f TT=50n)\n";
    let analysis = TransientAnalysis::new(100e-6, 100e-6);
    let startup = TransientStartup::OperatingPoint;
    let voltage = trace_from(startup, deck, analysis, Some(100e-9), "t");
    let peak = voltage[voltage.len() * 4 / 5..]
        .iter()
        .fold(0_f64, |peak, v| peak.max(*v));
    assert!((peak - 2.).abs() < 0.02, "{peak}");
}

#[test]
fn a_forced_junction_is_discharged_before_the_next_edge() {
    // Rc saturates the transistor from 5 V at time zero. The edge at 8 us
    // must then find only the charge of the steady base current.
    let deck = "V1 a 0 PULSE(5 0 8u 20n 20n 20u 40u)\nC1 a b 10n\nRb b 0 10k\nVcc vcc 0 5\n\
                Rc vcc c 1k\nQ1 c b 0 Q\n\
                .model Q NPN(IS=14f BF=200 TF=400p TR=50n CJE=25p CJC=8p)\n";
    for step in [100e-9, 50e-9] {
        let analysis = TransientAnalysis::new(40e-6, 100e-9);
        let base = trace(deck, analysis, Some(step), "b");
        let lowest = base.iter().fold(0., |low: f64, v| low.min(*v));
        // A maximum step of 1 ns gives -4.14 V.
        assert!((-4.3..-3.9).contains(&lowest), "{step}: {lowest}");
        let analysis = TransientAnalysis::new(40e-6, 100e-9);
        let collector = trace(deck, analysis, Some(step), "c");
        let high = collector
            .iter()
            .skip(10)
            .fold(0_f64, |high, v| high.max(*v));
        assert!(high > 4.99, "{step}: {high}");
    }
}

#[test]
fn only_a_forced_diffusion_charge_limits_the_step() {
    // The base discharges with a time constant of half a maximum step.
    let cards = |initial: &str, transit: &str| {
        format!(
            ".ic v(b)={initial}\nRb b 0 5k\nCx b 0 1p\nVc c 0 5\nQ1 c b 0 Q\n\
             .model Q NPN(IS=1f BF=100 CJE=10p{transit})\n"
        )
    };
    for (initial, transit) in [("0.6", ""), ("0.05", " TF=1p"), ("-1", " TF=1p")] {
        let deck = cards(initial, transit);
        let analysis = TransientAnalysis::new(10e-6, 100e-9);
        let samples = trace(&deck, analysis, Some(100e-9), "b").len();
        assert!(samples < 200, "{samples}\n{deck}");
    }
}

#[test]
fn a_step_that_cannot_shrink_is_retried_with_backward_euler() {
    // The trapezoidal rule finds no solution for some steps at the minimum
    // timestep. In the last three circuits rounding makes such a step a few
    // ulps longer than the minimum. The output settles at 0 V through Rl.
    for (coupling, storage, load) in [
        ("10.6p", "7.7n", "608"),
        ("13.24p", "11.56n", "433.6"),
        ("12.44p", "4.721n", "496.6"),
        ("6.964p", "12.13n", "378.7"),
    ] {
        let deck = format!(
            "V1 a 0 1.8\nC1 a b {coupling}\nD1 b p D\nD2 0 b D\nC2 p 0 {storage} IC=0\n\
             Rl p 0 {load}\n.model D D(IS=1u N=1.8 TT=14.7n CJO=2p)\n"
        );
        let analysis = TransientAnalysis::new(100e-6, 1e-6);
        let output = trace(&deck, analysis, Some(200e-9), "p");
        let peak = output.iter().fold(0_f64, |peak, v| peak.max(*v));
        // C1 brings its charge to C2, plus the charge stored in D1.
        assert!((1e-3..0.1).contains(&peak), "{peak}");
        assert!(output.last().unwrap().abs() < 1e-6);
    }
}
