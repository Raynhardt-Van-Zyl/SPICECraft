use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    parser::parse_netlist,
    solver::IntegrationMethod,
    SpicError,
};

const POLARITIES: [(&str, f64); 2] = [("NJF", 1.), ("PJF", -1.)];
const NVT: f64 = 1.5 * 300.15 * 1.380649e-23 / 1.602176634e-19;
const IS: f64 = 1e-42;
const GMIN: f64 = 1e-12;
const STEP: f64 = 100e-9;
const STORAGE: &str = "CGS=2p CGD=4p PB=.8 FC=.4375";

fn fixed_steps(count: usize) -> TransientAnalysis {
    let mut simulation = TransientAnalysis::new(count as f64 * STEP, STEP)
        .with_method(IntegrationMethod::BackwardEuler);
    simulation.timestep_controller.min_timestep = STEP;
    simulation.timestep_controller.max_timestep = STEP;
    simulation
}

fn forward_current(voltage: f64) -> f64 {
    IS * (voltage / NVT).exp_m1()
}

// Integrated square-root capacitance for PB = 0.8, FC = 7/16. Above
// 0.35 V the capacitance follows its tangent at the join.
fn charge(voltage: f64, capacitance: f64) -> f64 {
    let normalized = if voltage <= 0.35 {
        1.6 * (1. - (1. - voltage / 0.8).sqrt())
    } else {
        let excess = voltage - 0.35;
        0.4 + 4. / 3. * excess + 20. / 27. * excess.powi(2)
    };
    capacitance * normalized
}

#[test]
fn first_current_driven_step_from_zero_uses_the_full_gate_exponential() {
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "I1 0 gate {}\nJ1 0 gate 0 JM\n.model JM {kind}(IS={IS:e} N=1.5)\n",
            sign * 1e-3
        ))
        .unwrap();
        let gate = circuit.get_node_index("gate").unwrap() - 1;
        let trace = fixed_steps(1).run(&circuit).unwrap();
        assert_eq!(trace.time_points, [0., STEP]);
        assert_eq!(trace.voltages[0][gate], 0.);
        let vg = sign * trace.voltages[1][gate];
        // Both junctions are in parallel. Remove the node shunt before
        // inverting their combined Shockley current.
        let expected = NVT * ((1e-3 - GMIN * vg) / (2. * IS)).ln_1p();
        assert!(expected > 80. * NVT);
        assert!((vg - expected).abs() < 1e-8, "{kind}: {vg} vs {expected}");
    }
}

#[test]
fn a_large_first_step_supplies_conduction_and_both_gate_charges() {
    // Choose the final voltage, then compute the current needed to reach
    // it in the first step. Every integration method starts with Euler.
    let target = 3.46;
    let injection = GMIN * target + 2. * forward_current(target) + charge(target, 6e-12) / STEP;
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "I1 0 gate {}\nJ1 0 gate 0 JM\n.model JM {kind}(IS={IS:e} N=1.5 {STORAGE})\n",
            sign * injection
        ))
        .unwrap();
        let gate = circuit.get_node_index("gate").unwrap() - 1;
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            let trace = fixed_steps(1)
                .with_method(method)
                .run_window_with_startup(&circuit, 0., None, TransientStartup::UseInitialConditions)
                .unwrap();
            assert_eq!(trace.time_points, [0., STEP]);
            assert_eq!(trace.voltages[0][gate], 0.);
            let vg = sign * trace.voltages[1][gate];
            assert!((vg - target).abs() < 1e-8, "{kind} {method:?}: {vg}");
        }
    }
}

#[test]
fn repeated_forward_excursions_measure_both_junctions_and_only_accepted_charge() {
    for (kind, sign) in POLARITIES {
        let levels = [0., 3.34, 0.2, 3.41, 3.34];
        let points = levels
            .iter()
            .enumerate()
            .map(|(step, v)| format!("{:e} {}", step as f64 * STEP, sign * v))
            .collect::<Vec<_>>()
            .join(" ");
        let circuit = parse_netlist(&format!(
            "Vg g 0 PWL({points})\nVd d 0 {}\nJ1 d g 0 JM\n\
             .model JM {kind}(IS={IS:e} N=1.5 {STORAGE})\n\
             Fsense probe 0 Vg 1\nRprobe probe 0 1k\n",
            -sign * 0.08
        ))
        .unwrap();
        let probe = circuit.get_node_index("probe").unwrap() - 1;
        let trace = fixed_steps(levels.len() - 1).run(&circuit).unwrap();
        assert_eq!(trace.voltages.len(), levels.len());
        let mut previous = 0.;
        for (row, gs) in trace.voltages.iter().zip(levels).skip(1) {
            let gd = gs + 0.08;
            let q = charge(gs, 2e-12) + charge(gd, 4e-12);
            let expected =
                forward_current(gs) + forward_current(gd) + GMIN * gs + (q - previous) / STEP;
            // Fsense copies signed I(Vg). Its load voltage gives -I(Vg).
            let measured = sign * row[probe] * (1e-3 + GMIN);
            assert!(
                (measured - expected).abs() < 1e-10,
                "{kind} Vgs={gs}: {measured} vs {expected} A"
            );
            previous = q;
        }
    }
}

#[test]
fn prebiased_gate_charge_is_stationary_past_unscaled_exponential_overflow() {
    // exp(1030 ln 2) alone would overflow, but each physical junction
    // conducts 2^-10 A (minus IS). The unconstrained operating point
    // and a matching UIC charge should both stay in equilibrium.
    let saturation = f64::MIN_POSITIVE / 262144.; // 2^-1040 A
    let target = 1030. * std::f64::consts::LN_2 * NVT;
    let drive = 2. * (1. / 1024. - saturation) + GMIN * target;
    for (kind, sign) in POLARITIES {
        let initial = format!(".ic V(gate)={}", sign * target);
        for (startup, directive) in [
            (TransientStartup::OperatingPoint, ""),
            (TransientStartup::UseInitialConditions, initial.as_str()),
        ] {
            let circuit = parse_netlist(&format!(
                "I1 0 gate {}\nJ1 0 gate 0 JM\n{directive}\n\
                 .model JM {kind}(IS={saturation:e} N=1.5 {STORAGE})\n",
                sign * drive,
            ))
            .unwrap();
            let gate = circuit.get_node_index("gate").unwrap() - 1;
            let trace = fixed_steps(3)
                .run_window_with_startup(&circuit, 0., None, startup)
                .unwrap();
            assert_eq!(trace.voltages.len(), 4);
            for row in trace.voltages {
                let vg = sign * row[gate];
                assert!((vg - target).abs() < 1e-8, "{kind} {startup:?}: {vg}");
            }
        }
    }
}

#[test]
fn an_unrepresentable_forward_current_cannot_return_a_clipped_trace() {
    for (kind, sign) in POLARITIES {
        // Even after multiplying by IS, exp(40 / NVT) exceeds binary64.
        let circuit = parse_netlist(&format!(
            "Vg g 0 PWL(0 0 100n 0 200n {})\nJ1 0 g 0 JM\n.model JM {kind}(IS={IS:e} N=1.5)\n",
            sign * 40.
        ))
        .unwrap();
        assert!(
            matches!(fixed_steps(2).run(&circuit), Err(SpicError::Solver(error))
                if error.contains("transient solve failed")),
            "{kind}"
        );
    }
}
