//! Biases that ordinary Newton iteration misses from its default start.
use spice_core::{
    analysis::{
        dc::convergence_failure, DCAnalysis, DCSweepAnalysis, TransientAnalysis, TransientStartup,
    },
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    SpicError,
};

const FOLLOWER: &str = include_str!("common/cmos_follower.cir");
const TL07X: &str = include_str!("common/tl07x.cir");
const OPEN_BASE: &str = "Vdd in 0 5\nR1 in a 1T\nR2 a c 1k\nR3 c b 100k\nQ1 c b e Q\nIe e 0 1m\n\
                         .model Q NPN(IS=1e-15 BF=100)\n";

fn voltage(circuit: &Circuit, nodes: &nalgebra::DVector<f64>, name: &str) -> f64 {
    nodes[circuit.get_node_index(name).unwrap() - 1]
}

/// Check KCL and the square law of each stage from the node voltages alone.
fn check_follower(circuit: &Circuit, nodes: &nalgebra::DVector<f64>, input: f64) {
    let v = |name| voltage(circuit, nodes, name);
    let ids = |k: f64, over: f64, vds: f64| {
        let lambda = 1. + 0.02 * vds;
        if vds < over {
            k * (over - vds / 2.) * vds * lambda
        } else {
            k / 2. * over * over * lambda
        }
    };
    let p = |ratio: f64, s: f64, g: f64, d: f64| ids(40e-6 * ratio, s - g - 0.7, s - d);
    let n = |ratio: f64, g: f64, d: f64| ids(100e-6 * ratio, g - 0.7, d);
    let (b, t, x, y, o) = (v("b"), v("t"), v("x"), v("y"), v("o"));
    assert!((v("ip") - input).abs() < 1e-12);
    for (name, into, out) in [
        ("b", p(20., 5., b, b), 20e-6),
        ("t", p(20., 5., b, t), p(50., t, o, x) + p(50., t, input, y)),
        ("x", p(50., t, o, x), n(10., x, x)),
        ("y", p(50., t, input, y), n(10., x, y)),
        ("o", p(100., 5., b, o), n(100., y, o)),
    ] {
        assert!(
            (into - out).abs() < 2e-10,
            "{name}: {into:e} {out:e} at {input}"
        );
    }
}

#[test]
fn a_two_stage_amplifier_is_biased_across_its_input_range() {
    let mut circuit = parse_netlist(FOLLOWER).unwrap();
    let sweep = DCSweepAnalysis::new()
        .sweep_1d(&mut circuit, "VP", 0.5, 3.5, 13)
        .unwrap();
    assert_eq!(sweep.node_voltages.len(), 13);
    for (&input, nodes) in sweep.source_values.iter().zip(&sweep.node_voltages) {
        check_follower(&circuit, nodes, input);
        assert!((voltage(&circuit, nodes, "o") - input).abs() < 1e-5);
    }
}

#[test]
fn recovery_does_not_depend_on_neighboring_trials_or_workers() {
    let deck = FOLLOWER.replace("VP ip 0 2.5", "VP ip 0 {x}");
    let run = |range: &str, workers: usize| {
        let deck = format!("{deck}.param x=2.5\n.step PARAM x LIST {range}\n.op\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep");
        };
        result
            .node_voltages
            .iter()
            .map(|row| row.iter().map(|v| v.to_bits()).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    let forward = run("0.5 1.25 2 2.25 2.5", 1);
    assert_eq!(forward, run("0.5 1.25 2 2.25 2.5", 4));
    let mut backward = run("2.5 2.25 2 1.25 0.5", 1);
    backward.reverse();
    assert_eq!(forward, backward);
}

#[test]
fn a_clamped_macromodel_with_high_loop_gain_is_biased() {
    for (input, load) in [(1., "10k"), (-3., "10k"), (0.01, "2k")] {
        let deck = TL07X
            .replace("VI in 0 1", &format!("VI in 0 {input}"))
            .replace("RL out 0 10k", &format!("RL out 0 {load}"));
        let circuit = parse_netlist(&deck).unwrap();
        let nodes = DCAnalysis::new().run(&circuit).unwrap();
        let error = voltage(&circuit, &nodes, "out") - input;
        assert!(error.abs() < 2e-4, "{input} {load}: {error:e}");
    }
}

/// Inverters in series, each with 4.7 kOhm at its base and 1 kOhm at its collector.
/// At the usual start all transistors amplify, so the first matrix has a gain
/// that grows with every stage.
fn inverters(stages: usize) -> String {
    let mut deck = String::from("Vcc cc 0 5\nVin c0 0 0\n.model QN NPN(IS=1f BF=400)\n");
    for i in 1..=stages {
        let input = i - 1;
        deck += &format!("RB{i} c{input} b{i} 4.7k\nRL{i} cc c{i} 1k\nQ{i} c{i} b{i} 0 QN\n");
    }
    deck
}

/// Check the currents of each stage from the node voltages alone.
fn check_inverters(circuit: &Circuit, nodes: &nalgebra::DVector<f64>, stages: usize) {
    const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let v = |name: String| voltage(circuit, nodes, &name);
    let base = |i: usize| (v(format!("c{}", i - 1)) - v(format!("b{i}"))) / 4.7e3;
    for i in 1..=stages {
        let [c, b] = ["c", "b"].map(|node| v(format!("{node}{i}")));
        let [forward, reverse] = [b, b - c].map(|v| 1e-15 * (v / VT).exp_m1());
        let next = if i < stages { base(i + 1) } else { 0. };
        let (ic, ib) = (forward - 2. * reverse, forward / 400. + reverse);
        for (into, out) in [((5. - c) / 1e3, ic + next), (base(i), ib)] {
            assert!((into - out).abs() < 1e-9, "{stages} {i}: {into:e} {out:e}");
        }
    }
}

#[test]
fn a_chain_whose_first_matrix_cannot_be_solved_is_biased() {
    for stages in [15, 22, 30] {
        let circuit = parse_netlist(&inverters(stages)).unwrap();
        check_inverters(&circuit, &DCAnalysis::new().run(&circuit).unwrap(), stages);
        let mut dc = DCAnalysis::new();
        dc.newton.max_iterations -= 1;
        // Without a search the first solve still gives its own error.
        assert!(matches!(
            dc.run(&circuit),
            Err(SpicError::Solver(_) | SpicError::SingularMatrix)
        ));
        let trace = TransientAnalysis::new(2e-9, 1e-9)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
            .unwrap();
        check_inverters(&circuit, &trace.voltages[0], stages);
    }
}

#[test]
fn a_long_chain_is_biased_from_rest() {
    // Each search from the usual start fails here.
    for stages in [42, 46] {
        let circuit = parse_netlist(&inverters(stages)).unwrap();
        check_inverters(&circuit, &DCAnalysis::new().run(&circuit).unwrap(), stages);
    }
}

#[test]
fn a_switch_keeps_its_state_in_a_sweep_beside_a_long_chain() {
    // The switch closes above 3.7 V and opens below 1.3 V.
    let deck = inverters(42)
        + "RZ cc z 1k\nVs s 0 0\nS1 z 0 s 0 SM\n.model SM SW(VT=2.5 VH=1.2 RON=1 ROFF=1g)\n\
           .dc Vs 5 0 -.5\n";
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::DcSweep { nodes, result } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep")
    };
    let z = nodes.iter().position(|name| name == "z").unwrap();
    let closed: Vec<bool> = result.node_voltages.iter().map(|row| row[z] < 1.).collect();
    assert_eq!(closed, [[true; 8].as_slice(), &[false; 3]].concat());
}

#[test]
fn a_search_does_not_hide_a_loop_of_voltage_sources() {
    for source in ["V2 cc 0 5", "V2 cc 0 4", "E2 cc 0 cc 0 1"] {
        let circuit = parse_netlist(&format!("{}{source}\n", inverters(3))).unwrap();
        let result = DCAnalysis::new().run(&circuit);
        assert!(matches!(result, Err(SpicError::SingularMatrix)), "{source}");
    }
}

#[test]
fn a_transient_starts_from_the_recovered_bias() {
    let deck = FOLLOWER.replace("VP ip 0 2.5", "VP ip 0 PULSE(2 2.1 1u 10n 10n 5u 20u)");
    let circuit = parse_netlist(&deck).unwrap();
    let trace = TransientAnalysis::new(4e-6, 1e-8)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
        .unwrap();
    check_follower(&circuit, &trace.voltages[0], 2.);
    let last = trace.voltages.last().unwrap();
    assert!((voltage(&circuit, last, "o") - 2.1).abs() < 1e-3);
}

#[test]
fn a_reduced_iteration_budget_disables_recovery() {
    let circuit = parse_netlist(FOLLOWER).unwrap();
    let mut dc = DCAnalysis::new();
    dc.newton.max_iterations -= 1;
    assert!(matches!(
        dc.run(&circuit),
        Err(SpicError::ConvergenceFailed { iterations: 199 })
    ));
}

#[test]
fn a_failure_names_the_node_its_elements_and_the_reach_of_each_method() {
    let circuit = parse_netlist(OPEN_BASE).unwrap();
    assert!(matches!(
        DCAnalysis::new().run(&circuit),
        Err(SpicError::ConvergenceFailed { iterations: 200 })
    ));
    let report = convergence_failure(&circuit).unwrap();
    // Rounding decides which node of the diverging solve moved most.
    assert!(
        [
            ("a", "R1, R2"),
            ("c", "R2, R3"),
            ("b", "R3, Q1"),
            ("e", "Q1, Ie")
        ]
        .iter()
        .any(|(node, elements)| {
            report.contains(&format!("V({node}) still changed by"))
                && report.contains(&format!("Connected elements: {elements}."))
        }),
        "{report}"
    );
    for part in [
        "Shunt stepping",
        "source stepping",
        "A solution with V(e) = -2.0e8 V was refused",
    ] {
        assert!(report.contains(part), "{report}");
    }
    assert_eq!(convergence_failure(&circuit), Some(report));

    // Nothing to explain for a bias that exists or a topology error.
    for deck in [FOLLOWER, "V1 a 0 1\nV2 a 0 2\nR1 a 0 1\n"] {
        assert_eq!(convergence_failure(&parse_netlist(deck).unwrap()), None);
    }
}

#[test]
fn a_high_voltage_rail_does_not_block_recovery() {
    let follower = FOLLOWER.replace("IB b 0 20u", "RB b 0 204k");
    assert_ne!(follower, FOLLOWER);
    for (rail, volts) in [
        ("Vhv hv 0 2000\nRhv hv 0 1meg\n", 2000.),
        // A controlled source beyond all supplies does not lean on the shunts.
        ("E1 hv 0 ip 0 1000\nRhv hv 0 1meg\n", 2500.),
        // The midpoint of an unloaded divider does, but stays within its supply.
        ("Vhv hv 0 3300\nRU hv m 1T\nRM m 0 1T\n", 3300.),
    ] {
        let circuit = parse_netlist(&format!("{follower}{rail}")).unwrap();
        let nodes = DCAnalysis::new().run(&circuit).unwrap();
        assert!((voltage(&circuit, &nodes, "hv") - volts).abs() < 1e-6 * volts);
        assert!(
            (voltage(&circuit, &nodes, "o") - 2.5).abs() < 1e-5,
            "{rail}"
        );
        if volts == 3300. {
            // Two 1 pS branches and the 1 pS node shunt share the current.
            assert!((voltage(&circuit, &nodes, "m") - 1100.).abs() < 1e-3);
        }
    }
}

#[test]
fn a_bias_that_only_the_node_shunts_support_is_refused() {
    let follower = FOLLOWER.replace("IB b 0 20u", "RB b 0 204k");
    // The switch opens only after the search, when it settles.
    let opened = "Iload 0 k 1m\nSk k 0 cc 0 MS ON\nVc cc 0 0\n.model MS SW(RON=1 VT=1 VH=.5)\n";
    for (deck, node) in [
        // An unrelated load must not hide the missing path.
        (format!("{OPEN_BASE}IL 0 x 1\nRL x 0 1\n"), "V(e)"),
        (format!("{follower}{opened}"), "V(k)"),
        (format!("{follower}G1 0 k ip 0 1m\n"), "V(k)"),
    ] {
        let circuit = parse_netlist(&deck).unwrap();
        assert!(matches!(
            DCAnalysis::new().run(&circuit),
            Err(SpicError::ConvergenceFailed { .. })
        ));
        let report = convergence_failure(&circuit).unwrap();
        let refused = format!("A solution with {node} = ");
        assert!(report.contains(&refused), "{report}");
    }
}

#[test]
fn a_failure_after_a_switch_opened_describes_the_open_circuit() {
    // The closed switch grounds e. Its control then opens it.
    let tail = "S1 e 0 s 0 SS ON\nVs s 0 0\n.model SS SW(RON=1 ROFF=1T VT=1 VH=.5)\n";
    let report =
        |deck: &str| convergence_failure(&parse_netlist(deck).unwrap()).unwrap_or_default();
    let settled = report(&format!("{OPEN_BASE}{tail}"));
    for part in [
        "after switches with hysteresis changed state",
        "A solution with V(e) = -1.7e8 V was refused",
    ] {
        assert!(settled.contains(part), "{settled}");
    }
    // With the switch closed the ordinary solve converges. Its last change
    // is below the voltage tolerance.
    let (_, change) = settled.split_once("still changed by ").unwrap();
    let change: f64 = change.split_once(' ').unwrap().0.parse().unwrap();
    assert!(change > 1e-3, "{settled}");
}

#[test]
fn recovery_continues_in_the_states_that_switches_settle_in() {
    // S1 bypasses the follower's output stage until its control opens it.
    let follower = FOLLOWER.replace("IB b 0 20u", "RB b 0 204k");
    let tail = "S1 o 0 s 0 SS ON\nVs s 0 0\n.model SS SW(RON=1 ROFF=1T VT=1 VH=.5)\n";
    let circuit = parse_netlist(&format!("{follower}{tail}")).unwrap();
    let nodes = DCAnalysis::new().run(&circuit).unwrap();
    assert!((voltage(&circuit, &nodes, "o") - 2.5).abs() < 1e-5);
}

#[test]
fn a_transient_start_recovers_from_a_singular_iteration() {
    // The first matrix is solvable, a later linearization is singular.
    let deck = "VCC vcc 0 5\nVIN vin 0 1\nJ2 vcc vin n2 jp\nJ6 0 n1 n2 jp\n\
                .model jp PJF(VTO=-2 BETA=1m LAMBDA=.01 IS=1e-14)\n";
    let circuit = parse_netlist(deck).unwrap();
    let bias = DCAnalysis::new().run(&circuit).unwrap();
    let trace = TransientAnalysis::new(1e-9, 1e-9)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
        .unwrap();
    for name in ["n1", "n2"] {
        let difference =
            voltage(&circuit, &trace.voltages[0], name) - voltage(&circuit, &bias, name);
        assert!(difference.abs() < 1e-6, "{name}: {difference:e}");
    }
}

/// Two blocking transistors leave the node between them on leakage. The
/// current through a small resistance beside them has a larger rounding.
fn blocking_stack(resistance: &str, tail: &str) -> String {
    format!(
        "Vcc cc 0 9\nVb b 0 2.5\nQ1 c 0 0 QA\nR1 x c {resistance}\n\
         Q2 q b x QA\nR2 o q {resistance}\nRL cc o 1k\n\
         .model QA NPN(IS=1f BF=100)\n{tail}"
    )
}

#[test]
fn a_node_that_rounding_moves_does_not_stop_the_start() {
    let check = |label: &str, circuit: &Circuit, nodes: &nalgebra::DVector<f64>| {
        // Only picoamperes flow, so nothing drops at the load. The middle
        // stays about one junction voltage below the base of Q2.
        let [x, o] = ["x", "o"].map(|name| voltage(circuit, nodes, name));
        assert!((o - 9.).abs() < 1e-6, "{label}: {o}");
        assert!((2.1..2.5).contains(&x), "{label}: {x}");
    };
    let circuit = parse_netlist(&blocking_stack("0.01", "")).unwrap();
    check("bias", &circuit, &DCAnalysis::new().run(&circuit).unwrap());
    for resistance in ["0.01", "0.1", "1"] {
        let circuit = parse_netlist(&blocking_stack(resistance, "")).unwrap();
        let trace = TransientAnalysis::new(20e-9, 1e-9)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
            .unwrap_or_else(|error| panic!("{resistance}: {error}"));
        for nodes in &trace.voltages {
            check(resistance, &circuit, nodes);
        }
    }
    // Each search must keep the switch closed, as it starts.
    let switch = "RZ cc z 1k\nS1 z 0 cc 0 SM\n.model SM SW(VT=5 VH=1 RON=1 ROFF=1g)\n";
    let circuit = parse_netlist(&blocking_stack("0.01", switch)).unwrap();
    let trace = TransientAnalysis::new(2e-9, 1e-9)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
        .unwrap();
    for nodes in &trace.voltages {
        check("switch", &circuit, nodes);
        assert!((voltage(&circuit, nodes, "z") - 9. / 1001.).abs() < 1e-6);
    }
}

/// A transistor that only its base connects. Rounding of the voltage across
/// `resistance` gives currents that move `x` and `e`, and more so the smaller it is.
fn open_transistor(resistance: &str, tail: &str) -> String {
    format!("Vb b 0 5\nQ1 x b e QN\nR1 x y {resistance}\n.model QN NPN(IS=1f BF=100)\n{tail}")
}

/// Voltages at the base, `e` and `x`, from a solution with 50 digits.
const OPEN: [[f64; 3]; 5] = [
    [5., 4.745688, 4.752950],
    [6., 5.740768, 5.748031],
    [7., 6.736633, 6.743897],
    [8., 7.733067, 7.740332],
    [9., 8.729933, 8.737198],
];

#[test]
fn rounding_by_up_to_3_mv_does_not_stop_a_bias() {
    // The steps ahead stay within 1 mV of a trial at few of these voltages.
    let mut session =
        SimulationSession::from_netlist(&open_transistor("1m", ".dc Vb 5 9 1\n")).unwrap();
    let RunOutput::DcSweep { nodes, result } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep")
    };
    let [b, e, x] = ["b", "e", "x"].map(|name| nodes.iter().position(|n| n == name).unwrap());
    assert_eq!(result.node_voltages.len(), OPEN.len());
    for (row, exact) in result.node_voltages.iter().zip(OPEN) {
        for (node, exact) in [b, e, x].into_iter().zip(exact) {
            assert!((row[node] - exact).abs() < 3e-3, "{row:?}");
        }
    }
    let circuit = parse_netlist(&open_transistor("1m", "")).unwrap();
    let bias = DCAnalysis::new().run(&circuit).unwrap();
    let trace = TransientAnalysis::new(2e-9, 1e-9)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
        .unwrap();
    for nodes in std::iter::once(&bias).chain(&trace.voltages) {
        for (name, exact) in ["b", "e", "x"].into_iter().zip(OPEN[0]) {
            let value = voltage(&circuit, nodes, name);
            assert!((value - exact).abs() < 3e-3, "{name}: {value}");
        }
    }
}

#[test]
fn rounding_by_much_more_than_3_mv_gives_no_wrong_bias() {
    // No current flows through the resistance, so 1 ohm gives the same voltages
    // without the rounding. With a limit of 10 mV, about one result in six was
    // up to 15 mV wrong. A single one can still pass by chance.
    let bias = |base: i32, resistance: &str| {
        let deck = open_transistor(resistance, "").replace("0 5", &format!("0 {base}"));
        let circuit = parse_netlist(&deck).unwrap();
        let nodes = DCAnalysis::new().run(&circuit).ok()?;
        Some(voltage(&circuit, &nodes, "x"))
    };
    let wrong = (4..24).filter(|&base| {
        let exact = bias(base, "1").unwrap();
        bias(base, "0.1m").is_some_and(|x| (x - exact).abs() > 3e-3)
    });
    let wrong: Vec<_> = wrong.collect();
    assert!(wrong.len() < 2, "{wrong:?}");
}

/// Rounding moves the open transistor by more than 1 mV in all these circuits.
#[test]
fn switches_settle_after_a_bias_that_rounding_moves() {
    const MODEL: &str = ".model SM SW(VT=1 VH=.5 RON=1 ROFF=1T)\n";
    let values = |tail: &str, names: &[&str]| {
        let circuit = parse_netlist(&(open_transistor("1m", tail) + MODEL)).unwrap();
        let nodes = DCAnalysis::new().run(&circuit).unwrap();
        let value = |name: &&str| voltage(&circuit, &nodes, name);
        names.iter().map(value).collect::<Vec<_>>()
    };
    // The control opens the switch, whatever its first state is.
    for state in ["ON", "OFF"] {
        let z = values(
            &format!("Vs s 0 0\nR9 b z 1k\nS1 z 0 s 0 SM {state}\n"),
            &["z"],
        );
        assert!((z[0] - 5.).abs() < 1e-6, "{state}: {z:?}");
    }
    // It closes between two points of a sweep.
    let deck = open_transistor("1m", "Vs s 0 0\nR9 b z 1k\nS1 z 0 s 0 SM\n.dc Vs 0 3 1\n");
    let mut session = SimulationSession::from_netlist(&(deck + MODEL)).unwrap();
    let RunOutput::DcSweep { nodes, result } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep")
    };
    let z = nodes.iter().position(|name| name == "z").unwrap();
    let closed: Vec<bool> = result.node_voltages.iter().map(|row| row[z] < 1.).collect();
    assert_eq!(closed, [false, false, true, true]);
    // Rounding only matters after the switch across the transistor opens.
    let [_, e, x] = OPEN[0];
    let open = values("Vs s 0 0\nS1 b x s 0 SM ON\n", &["e", "x"]);
    assert!(
        (open[0] - e).abs() < 3e-3 && (open[1] - x).abs() < 3e-3,
        "{open:?}"
    );
    // S1 and S2 open first, and only then S3. So the last search must start with
    // S1 and S2 open to have a round left for S3.
    let tail = "Vs s 0 0\nS1 b x s 0 SM ON\nS2 b w s 0 SM ON\nR8 w 0 1k\n\
                R9 b z 1k\nS3 z 0 w 0 SM ON\n";
    let z = values(tail, &["z"]);
    assert!((z[0] - 5.).abs() < 1e-6, "{z:?}");
}

#[test]
fn all_searches_run_in_the_states_after_a_bias_that_rounding_moves() {
    // At first S1 bypasses the follower's output stage and only the open transistor
    // needs help. Then S1 opens, S2 shorts the transistor and the follower needs it.
    let follower = FOLLOWER.replace("IB b 0 20u", "RB b 0 204k");
    let tail = "Vt tb 0 5\nQ1 tx tb te QN\nR1 tx ty 1m\n.model QN NPN(IS=1f BF=100)\n\
                S1 o 0 s 0 SM ON\nS2 tb tx c 0 SM\nVs s 0 0\nVc c 0 3\n\
                .model SM SW(VT=1 VH=.5 RON=1 ROFF=1T)\n";
    let circuit = parse_netlist(&format!("{follower}{tail}")).unwrap();
    let nodes = DCAnalysis::new().run(&circuit).unwrap();
    assert!((voltage(&circuit, &nodes, "o") - 2.5).abs() < 1e-5);
}

/// The steps below 1 µV at a threshold once ended the ordinary solve volts away.
#[test]
fn two_equal_trials_at_a_threshold_are_no_bias() {
    const MODELS: &str = ".model MP PMOS(VTO=-1 KP=100)\n.model QN NPN(IS=1f BF=100)\n\
                          .model DX D(IS=10f)\n";
    // Most trials stopped just above the threshold, those at 3.4 V just below.
    for supply in [3.0, 3.1, 3.2, 3.3, 3.4, 3.5, 3.6] {
        let deck = format!(
            "Vcc cc 0 {supply}\nVb b 0 .953\nD0 cc x0 DX\nR0 x0 y0 .1\nQ1 x b y0 QN\n\
             R1 x y1 .01\nM2 0 b y1 y1 MP W=100u L=100u\n{MODELS}"
        );
        let circuit = parse_netlist(&deck).unwrap();
        let bias = DCAnalysis::new().run(&circuit).unwrap();
        let x = voltage(&circuit, &bias, "x");
        assert!((x - 0.780718).abs() < 1e-3, "{supply}: {x}");
    }
    // Here the drain end of M0 passes its threshold. The exact V(x) is 10 V.
    let circuit = parse_netlist(
        "Vcc cc 0 12\nM0 x y1 cc cc MP W=100u L=100u\nR0 x y0 .01\nM1 y0 x1 x1 x1 MN W=100u L=100u\n\
         R1 x1 y1 .01\nM9 cc x1 y1 y1 MP W=100u L=100u\n.model MN NMOS(VTO=2 KP=100)\n\
         .model MP PMOS(VTO=-2 KP=100)\n",
    )
    .unwrap();
    if let Ok(bias) = DCAnalysis::new().run(&circuit) {
        let x = voltage(&circuit, &bias, "x");
        assert!((x - 10.).abs() < 1e-2, "{x}");
    }
    // The clamp D0 holds the node at the supply.
    let circuit = parse_netlist(
        "Vcc cc 0 3.3\nVb b 0 3.925\nD0 x0 cc DX\nR0 x0 y0 .1\nD1 y0 x DX\nR1 x y1 1\n\
         J2 0 b y1 JP\n.model JP PJF(VTO=-.5 BETA=100k)\n.model DX D(IS=1n)\n",
    )
    .unwrap();
    let bias = DCAnalysis::new().run(&circuit).unwrap();
    let x = voltage(&circuit, &bias, "x");
    assert!((x - 3.3).abs() < 1e-3, "{x}");
}

/// Rounding moves V(y) by millivolts here, and the bias is right.
#[test]
fn rounding_at_a_threshold_does_not_refuse_a_bias() {
    let circuit = parse_netlist(
        "Vcc cc 0 12\nVb b 0 12.1\nQ0 cc b x0 QN\nR0 x0 y .1\nM1 x1 cc y y MN\nR1 x1 y1 1m\n\
         .model MN NMOS(VTO=2 KP=100)\n.model QN NPN(IS=1f BF=100)\n",
    )
    .unwrap();
    let bias = DCAnalysis::new().run(&circuit).unwrap();
    for (name, exact) in [("y", 11.82389), ("x1", 10.)] {
        let value = voltage(&circuit, &bias, name);
        assert!((value - exact).abs() < 1e-3, "{name}: {value}");
    }
}

/// The thresholds lie 0.02 mV above and below V(x), so the first trials can
/// have the switch in the wrong state.
#[test]
fn the_steps_ahead_also_move_a_switch() {
    for (resistance, threshold, exact) in
        [("0.01", "2.282386", 9.), ("0.03", "2.282266", 9. / 1001.)]
    {
        let switch =
            format!("RZ cc z 1k\nS1 z 0 x 0 SM\n.model SM SW(VT={threshold} VH=0 RON=1 ROFF=1g)\n");
        let circuit = parse_netlist(&blocking_stack(resistance, &switch)).unwrap();
        let trace = TransientAnalysis::new(1e-9, 1e-9).run_window_with_startup(
            &circuit,
            0.,
            None,
            TransientStartup::OperatingPoint,
        );
        for nodes in trace.iter().flat_map(|trace| &trace.voltages) {
            let z = voltage(&circuit, nodes, "z");
            assert!((z - exact).abs() < 1e-3, "{threshold}: {z}");
        }
    }
}

#[test]
fn a_loop_that_amplifies_rounding_has_no_wrong_bias() {
    // V(g) must supply 3.42 pA to RL through Q1. The exact value is 3.6586 V.
    // Rounding moves V(g) by up to 0.4 V in each iteration. A trial near the
    // exact value may be returned, any other must be an error.
    for resistance in ["0.001", "0.003", "0.01"] {
        let deck = format!(
            "Vcc cc 0 12\nVr r 0 3.42\nE1 g 0 r fb 100k\nQ1 cc g o QN\nQ2 0 g o QP\n\
             RE o fb {resistance}\nRL fb 0 1t\n.model QN NPN(IS=1f BF=100)\n\
             .model QP PNP(IS=1f BF=50)\n"
        );
        let circuit = parse_netlist(&deck).unwrap();
        if let Ok(nodes) = DCAnalysis::new().run(&circuit) {
            let gate = voltage(&circuit, &nodes, "g");
            assert!((gate - 3.6586).abs() < 3e-3, "{resistance}: {gate}");
        }
    }
}

#[test]
fn source_stepping_stays_within_the_full_drive() {
    // The last switch closes just below full drive and leaves no solution there.
    for threshold in [4.9, 4.999] {
        let deck = format!(
            "VCC vcc 0 5\nR1 vcc o 1k\nS1 o a o 0 S1\nS2 a b 0 vcc S2\nS3 b 0 vcc 0 S3\n\
             .model S1 SW(RON=1 ROFF=1G VT=1)\n.model S2 SW(RON=1 ROFF=1G VT=-5.1)\n\
             .model S3 SW(RON=1 ROFF=1G VT={threshold})\n"
        );
        let report = convergence_failure(&parse_netlist(&deck).unwrap()).unwrap();
        let (_, reach) = report.split_once("source stepping up to ").unwrap();
        let percent: f64 = reach.split_once('%').unwrap().0.parse().unwrap();
        let expected = 20. * threshold - 1.0..20. * threshold;
        assert!(expected.contains(&percent), "{report}");
    }
}

#[test]
fn a_failure_reports_switches_that_oscillate_at_a_solved_bias() {
    // The switch closes above 3 V and opens below 1 V, but sees 5 V when
    // open and 5 mV when closed.
    let deck = format!(
        "{FOLLOWER}\nVr r 0 5\nRr r q 1k\nS1 q 0 q 0 SS\n\
         .model SS SW(RON=1 ROFF=1T VT=2 VH=1)\n"
    );
    let report = convergence_failure(&parse_netlist(&deck).unwrap()).unwrap();
    let reason = "Switches with hysteresis do not settle at a solved bias";
    assert!(report.contains(reason), "{report}");
}

#[test]
fn a_failure_does_not_blame_switches_that_would_settle() {
    // The switch of X1 opens and releases its follower. The one of X2 then
    // opens too. Each follower needs its own search, which is one too many.
    let follower = FOLLOWER.replace("IB b 0 20u", "RB b 0 204k");
    let deck = |state: &str| {
        format!(
            "* releases\nX1 o 0 cell\nX2 o2 z cell\nVz h 0 5\nEz z 0 h o 1\n.subckt cell o c\n\
             {follower}\nS1 o 0 c 0 SS {state}\n.model SS SW(RON=1 ROFF=1T VT=3.5 VH=.5)\n.ends\n"
        )
    };
    let settled = parse_netlist(&deck("")).unwrap();
    let nodes = DCAnalysis::new().run(&settled).unwrap();
    assert!((voltage(&settled, &nodes, "o2") - 2.5).abs() < 1e-5);
    let report = convergence_failure(&parse_netlist(&deck("ON")).unwrap()).unwrap();
    let reason = "moved from a solved bias to states in which the ordinary solve failed";
    assert!(report.contains(reason), "{report}");
    assert!(!report.contains("do not settle"), "{report}");
}

/// Just above its threshold a MOSFET carries less than rounding hides, and
/// each Newton step only halves the overdrive. So one small step there does not
/// show that the bias is near.
#[test]
fn a_small_step_at_a_mosfet_threshold_is_no_bias() {
    const MODELS: &str = ".model MN NMOS(VTO=2 KP=20m)\n.model MP PMOS(VTO=-2 KP=20m)\n\
                          .model QN NPN(IS=1f BF=100)\n";
    // The exact voltages of `x`. A trial 2 V above or below them must not count.
    for (exact, cards) in [
        (0., "Vcc cc 0 5\nVb b 0 3.3\nM0 x 0 0 0 MN\nR0 x y .01\nM1 z 0 y y MN\nR1 z w .01\nQ2 w b cc QN\n"),
        (22., "Vcc cc 0 24\nVb b 0 12\nM0 x cc cc cc MN\nR0 x y .01\nM1 y b z z MP\nR1 z w 1m\nM2 v cc w w MP\nRL v 0 1k\n"),
        (23.7394, "Vcc cc 0 24\nQ0 x cc cc QN\nR0 x y 1m\nM1 y cc 0 0 MP\n"),
        (0., "Vcc cc 0 12\nM0 x cc 0 0 MP\nM1 x cc z z MP\nR1 z w .01\nQ2 w cc cc QN\n"),
    ] {
        let circuit = parse_netlist(&format!("{cards}{MODELS}")).unwrap();
        let trace = TransientAnalysis::new(1e-9, 1e-9).run_window_with_startup(
            &circuit,
            0.,
            None,
            TransientStartup::OperatingPoint,
        );
        let bias = DCAnalysis::new().run(&circuit).ok();
        for nodes in bias.iter().chain(trace.iter().flat_map(|trace| &trace.voltages)) {
            let x = voltage(&circuit, nodes, "x");
            assert!((x - exact).abs() < 1e-3, "{x}\n{cards}");
        }
    }
}

/// With a large gain the overdrive needs many more halvings to reach the leakage.
#[test]
fn a_small_step_at_the_threshold_of_a_power_mosfet_is_no_bias() {
    const QN: &str = ".model QN NPN(IS=1f BF=100)\n";
    for (exact, cards) in [
        (3.955759, "Vcc cc 0 5\nVb b 0 4.17\nD0 x0 cc DX\nR0 x0 y0 1m\nQ1 x b y0 QN\nR1 x y1 1\nM2 y1 b cc cc MP\n.model MP PMOS(VTO=-2 KP=1000)\n.model DX D(IS=1n N=1.5)\n"),
        (0.780718, "Vcc cc 0 3.3\nVb b 0 .953\nD0 cc x0 DX\nR0 x0 y0 .1\nQ1 x b y0 QN\nR1 x y1 .01\nM2 0 b y1 y1 MP W=100u L=100u\n.model MP PMOS(VTO=-1 KP=100)\n.model DX D(IS=10f)\n"),
        (1.804063, "Vcc cc 0 3.3\nVb b 0 1.998\nD0 cc x0 DX\nR0 x0 y0 .01\nQ1 x b y0 QN\nR1 x y1 .1\nM2 0 b y1 y1 MP W=100u L=100u\n.model MP PMOS(VTO=-2 KP=200)\n.model DX D(IS=1f)\n"),
    ] {
        let circuit = parse_netlist(&format!("{cards}{QN}")).unwrap();
        let trace = TransientAnalysis::new(1e-9, 1e-9)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
            .unwrap();
        for nodes in &trace.voltages {
            let x = voltage(&circuit, nodes, "x");
            assert!((x - exact).abs() < 1e-3, "{x}\n{cards}");
        }
    }
}
