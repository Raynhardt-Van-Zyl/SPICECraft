use spice_core::{
    analysis::{TransientAnalysis, TransientResult, TransientStartup},
    circuit::Circuit,
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];
const METHODS: [IntegrationMethod; 3] = [
    IntegrationMethod::BackwardEuler,
    IntegrationMethod::Trapezoidal,
    IntegrationMethod::Gear,
];

fn run(circuit: &Circuit, method: IntegrationMethod, startup: TransientStartup) -> TransientResult {
    // Keep a coarse grid, with shorter steps around off-grid PWL corners.
    let mut analysis = TransientAnalysis::new(1e-6, 20e-9).with_method(method);
    analysis.timestep_controller.min_timestep = 20e-9;
    let result = analysis
        .run_window_with_startup(circuit, 0., Some(20e-9), startup)
        .unwrap();
    assert_eq!(result.time_points.first(), Some(&0.));
    assert_eq!(result.time_points.last(), Some(&1e-6));
    assert!(result.time_points.windows(2).any(|t| t[1] - t[0] < 15e-9));
    result
}

// Charge divided by C(0), with forward-positive voltage u. Integrate the
// square-root or reciprocal law up to the knee and add the area of the
// trapezoid under the tangent beyond it.
fn normalized_charge(u: f64, pb: f64, mj: f64, fc: f64) -> f64 {
    let knee = fc * pb;
    let v = u.min(knee);
    let charge = match mj {
        0.5 => 2. * v / (1. + (1. - v / pb).sqrt()),
        1. => pb * (pb / (pb - v)).ln(),
        _ => unreachable!(),
    };
    let delta = u - v;
    let capacitance = (1. - fc).powf(-mj);
    let slope = mj * capacitance / (pb - knee);
    charge + delta * (capacitance + 0.5 * slope * delta)
}

#[test]
fn uic_terminal_currents_set_each_junction_charge_independently_of_moving_bulk() {
    // The gate holds the channel off. M=1.5 gives 300 pF and 750 pF,
    // so the two constant currents set d(Q/C0)/dt to +2 and -1.6 V/µs.
    // Each junction crosses its knee and the channel direction reverses.
    for (kind, sign) in POLARITIES {
        for (model, pb, mj, fc) in [
            ("", 0.8, 0.5, 0.5),
            ("PB=0.625 MJ=1 FC=0.4", 0.625, 1., 0.4),
        ] {
            let circuit = parse_netlist(&format!(
                "Vg g 0 {}\nVb b 0 PWL(0 {} 263n {} 781n {} 1u {})\n\
                 Id d 0 {}\nIs s 0 {}\nM1 d g s b ch M=1.5\n\
                 .MODEL ch {kind}(LEVEL=1 VTO={sign} CBD=200p CBS=500p {model})\n\
                 .IC V(b)={} V(d)={} V(s)={}",
                -2. * sign,
                0.2 * sign,
                0.55 * sign,
                0.07 * sign,
                0.25 * sign,
                600e-6 * sign,
                -1.2e-3 * sign,
                0.2 * sign,
                0.55 * sign,
                -0.45 * sign,
            ))
            .unwrap();
            let bulk = circuit.get_node_index("b").unwrap() - 1;
            for method in METHODS {
                let trace = run(&circuit, method, TransientStartup::UseInitialConditions);
                for (pin, initial, rate) in [("d", -0.35, 2e6), ("s", 0.65, -1.6e6)] {
                    let node = circuit.get_node_index(pin).unwrap() - 1;
                    let q0 = normalized_charge(initial, pb, mj, fc);
                    for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
                        let bias = sign * (row[bulk] - row[node]);
                        let actual = normalized_charge(bias, pb, mj, fc);
                        let expected = q0 + rate * time;
                        // Allow the charge lost through 1 pS node shunts.
                        assert!(
                            (actual - expected).abs() < 2e-8,
                            "{kind} {model} {method:?} {pin} at {time} s: Q/C0 {actual} vs {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn active_channel_reversal_conserves_the_charge_injected_into_the_bulk() {
    // With no gate overlap, the bulk current can only change the sum of
    // both junction charges. Channel conduction redistributes terminal
    // currents but never enters the bulk, even with body effect enabled.
    for (kind, sign) in POLARITIES {
        let p = if sign < 0. { "-" } else { "" };
        let circuit = parse_netlist(&format!(
            "Vg g 0 {p}2.25
             Vd d 0 PWL(0 {p}0.9 99n {p}0.9 487n {p}0.15)
             Vs s 0 PWL(0 {p}0.15 157n {p}0.15 599n {p}0.9)
             Ib 0 b {p}1.65m
             M1 d g s b ch M=1.5
             .MODEL ch {kind}(LEVEL=1 VTO={sign} GAMMA=0.15 CBD=200p CBS=500p)
             .IC V(b)={p}0.2"
        ))
        .unwrap();
        let [b, d, s] = ["b", "d", "s"].map(|name| circuit.get_node_index(name).unwrap() - 1);
        let charge = |bd, bs| {
            300e-12 * normalized_charge(bd, 0.8, 0.5, 0.5)
                + 750e-12 * normalized_charge(bs, 0.8, 0.5, 0.5)
        };
        let initial = charge(-0.7, 0.05);
        for method in METHODS {
            let trace = run(&circuit, method, TransientStartup::OperatingPoint);
            for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
                let actual = charge(sign * (row[b] - row[d]), sign * (row[b] - row[s]));
                let expected = initial + 1.65e-3 * time;
                assert!(
                    (actual - expected).abs() < 2e-17,
                    "{kind} {method:?} at {time} s: {actual} vs {expected} C"
                );
            }
        }
    }
}

#[test]
fn zero_grading_matches_discrete_caps_with_an_active_channel_and_gate_overlaps() {
    // All three gate overlaps remain present in both stages. Separate
    // resistors let each body junction move at both ends and feed current
    // back into the body while the channel changes direction.
    for (kind, sign) in POLARITIES {
        let p = if sign < 0. { "-" } else { "" };
        let channel =
            format!("LEVEL=1 VTO={p}0.7 KP=100u GAMMA=0.15 LAMBDA=0.02 CGSO=5u CGDO=7u CGBO=8u");
        let circuit = parse_netlist(&format!(
            "Vg g 0 {p}2
             Vd ud 0 PWL(0 {p}2 113n {p}2 303n 0 508n 0 803n {p}2)
             Vs us 0 PWL(0 {p}0.4 259n {p}0.8 609n {p}0.4)
             Vb ub 0 PWL(0 {p}0.2 353n {p}0.8 789n {p}0.1)
             Rd ud d 100
             Rs us s 100
             Rb ub b 100
             M1 d g s b internal W=10u L=4u M=1.5
             Rdx ud dx 100
             Rsx us sx 100
             Rbx ub bx 100
             M2 dx g sx bx reference W=10u L=4u M=1.5
             Cbd bx dx 300p
             Cbs bx sx 750p
             .MODEL internal {kind}({channel} CBD=200p CBS=500p MJ=0)
             .MODEL reference {kind}({channel})"
        ))
        .unwrap();
        let col = |name| circuit.get_node_index(name).unwrap() - 1;
        let (d, s) = (col("d"), col("s"));
        for method in METHODS {
            let trace = run(&circuit, method, TransientStartup::OperatingPoint);
            let mut vds = trace.voltages.iter().map(|row| sign * (row[d] - row[s]));
            assert!(vds.next().unwrap() > 1.);
            assert!(vds.any(|v| v < -0.2));
            for (pin, external) in [("d", "dx"), ("s", "sx"), ("b", "bx")] {
                let (a, b) = (col(pin), col(external));
                let initial = trace.voltages[0][a];
                assert!(trace
                    .voltages
                    .iter()
                    .any(|row| (row[a] - initial).abs() > 0.1));
                for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
                    assert!(
                        (row[a] - row[b]).abs() < 1e-7,
                        "{kind} {method:?} {pin} at {time} s: {} vs {} V",
                        row[a],
                        row[b]
                    );
                }
            }
        }
    }
}
