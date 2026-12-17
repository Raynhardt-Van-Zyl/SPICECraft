use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

// At W=20 µm and L=5 µm, the physical gate-source, gate-drain and
// gate-bulk capacitors are respectively 500 pF, 200 pF and 300 pF.
const OVERLAP: &str = "CGSO=25u CGDO=10u CGBO=60u";

#[test]
fn tied_terminals_load_the_gate_by_width_and_length() {
    let circuit = parse_netlist(&format!(
        "Vdrive in 0 PWL(0 0 1u 1 2u 1)\n\
         R1 in a 1k\nM1 0 a 0 0 load W=20u L=5u\n\
         R2 in b 1k\nM2 0 b 0 0 load W=10u L=2u\n\
         R3 in c 1k\nM3 0 c 0 0 plain W=20u L=5u\n\
         .model load NMOS (LEVEL=1 {OVERLAP})\n.model plain NMOS (LEVEL=1)\n"
    ))
    .unwrap();
    let mut analysis = TransientAnalysis::new(2e-6, 10e-9);
    analysis.timestep_controller.min_timestep = 10e-9;
    analysis.timestep_controller.max_timestep = 10e-9;
    let trace = analysis.run(&circuit).unwrap();
    // The ramp ends at 1 µs. Superpose an equal negative ramp from that
    // instant to obtain the exponential tail of the RC response.
    let ramp = 1e-6;
    for (name, capacitance) in [("a", 1e-9), ("b", 470e-12)] {
        let tau = 1e3 * capacitance;
        let response = |time: f64| (time + tau * (-time / tau).exp_m1()) / ramp;
        for (time, actual) in trace.node_voltage(circuit.get_node_index(name).unwrap()) {
            let expected = response(time) - response((time - ramp).max(0.));
            assert!(
                (actual - expected).abs() < 2e-4,
                "{name} at {time} s: {actual} vs {expected}"
            );
        }
    }
    // With no overlap parameters the gate draws no current.
    for (time, actual) in trace.node_voltage(circuit.get_node_index("c").unwrap()) {
        assert!((actual - (time / ramp).min(1.)).abs() < 1e-8);
    }
}

#[test]
fn ordinary_and_uic_startup_establish_the_gate_to_terminal_voltage() {
    // The ordinary bias sets absolute gate voltage. UIC stores a branch
    // difference, with zero for an omitted .IC terminal. The source then
    // holds the common drain, source and bulk node at 0.25 V.
    for (card, mode, initial) in [
        ("", "", 1.5),
        (".IC V(g)=0.4", "", 0.4),
        ("", "UIC", 0.25),
        (".IC V(g)=0.4", "UIC", 0.65),
        (".IC V(g)=0.4 V(ref)=0.25", "UIC", 0.4),
    ] {
        let deck = format!(
            "Vdrive in 0 1.5\nVref ref 0 0.25\nR1 in g 1k\n\
             M1 ref g ref ref load W=20u L=5u\n.model load NMOS ({OVERLAP})\n\
             {card}\n.tran 10n 2u 0 10n {mode}\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let gate = session.circuit().get_node_index("g").unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a transient");
        };
        assert_eq!(result.time_points.first(), Some(&0.));
        assert_eq!(result.time_points.last(), Some(&2e-6));
        assert!(
            (result.voltages[0][gate - 1] - initial).abs() < 1e-8,
            "{card} {mode}"
        );
        for (time, actual) in result.node_voltage(gate) {
            let expected = 1.5 + (initial - 1.5) * (-time / 1e-6).exp();
            assert!(
                (actual - expected).abs() < 1e-4,
                "{card} {mode} at {time} s: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn moving_terminals_match_three_external_capacitors_across_channel_reversal() {
    for (kind, sign) in [("NMOS", 1.), ("PMOS", -1.)] {
        let prefix = if sign < 0. { "-" } else { "" };
        let channel = format!("LEVEL=1 VTO={prefix}0.7 KP=100u LAMBDA=0.02 GAMMA=0.15 PHI=0.8");
        // The two stages share ideal drives and integration times. Separate
        // resistors let both ends of every overlap capacitor move freely.
        let circuit = parse_netlist(&format!(
            "Vg ug 0 PWL(0 {prefix}2 53n {prefix}2 209n {prefix}2.5 443n {prefix}1.6)
             Vd ud 0 PWL(0 {prefix}3 80n {prefix}3 251n 0 382n 0 609n {prefix}3)
             Vs us 0 PWL(0 {prefix}0.6 115n {prefix}0.6 277n {prefix}1 492n {prefix}0.4)
             Vb ub 0 PWL(0 {prefix}0.15 173n {prefix}0.15 363n {prefix}0.55 585n {prefix}0.1)
             Rg ug g 300
             Rd ud d 300
             Rs us s 100
             Rb ub b 100
             M1 d g s b internal W=20u L=5u
             Rgx ug gx 300
             Rdx ud dx 300
             Rsx us sx 100
             Rbx ub bx 100
             M2 dx gx sx bx reference W=20u L=5u
             Cgs gx sx 500p
             Cgd gx dx 200p
             Cgb gx bx 300p
             .model internal {kind} ({channel} {OVERLAP})
             .model reference {kind} ({channel})"
        ))
        .unwrap();
        let col = |name| circuit.get_node_index(name).unwrap() - 1;
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            // Keep a coarse grid except where the off-grid corners shorten
            // individual steps and exercise the variable-step history.
            let mut analysis = TransientAnalysis::new(800e-9, 10e-9).with_method(method);
            analysis.timestep_controller.min_timestep = 10e-9;
            let trace = analysis
                .run_window_with_startup(
                    &circuit,
                    0.,
                    Some(10e-9),
                    TransientStartup::OperatingPoint,
                )
                .unwrap();
            let (d, s) = (col("d"), col("s"));
            assert!(sign * (trace.voltages[0][d] - trace.voltages[0][s]) > 1.);
            assert!(trace
                .voltages
                .iter()
                .any(|row| sign * (row[d] - row[s]) < -0.2));
            assert!(trace.time_points.windows(2).any(|t| t[1] - t[0] < 8e-9));
            for (name, external) in [("g", "gx"), ("s", "sx"), ("d", "dx"), ("b", "bx")] {
                let (a, b) = (col(name), col(external));
                let initial = trace.voltages[0][a];
                assert!(trace
                    .voltages
                    .iter()
                    .any(|row| (row[a] - initial).abs() > 0.1));
                for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
                    assert!(
                        (row[a] - row[b]).abs() < 1e-7,
                        "{kind} {method:?} V({name}) at {time} s: {} vs {}",
                        row[a],
                        row[b]
                    );
                }
            }
        }
    }
}
