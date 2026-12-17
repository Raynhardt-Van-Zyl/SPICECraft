use spice_core::{
    analysis::TransientResult,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
};

fn simulate(deck: &str) -> (SimulationSession, TransientResult) {
    let mut session =
        SimulationSession::from_netlist(&format!("{deck}\n.TRAN 1n 20n 0 1n UIC\n")).unwrap();
    let RunOutput::Transient { result, .. } = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{deck}\n{error}"))
    else {
        panic!("expected a transient")
    };
    assert_eq!(result.time_points.first(), Some(&0.));
    assert_eq!(result.time_points.last(), Some(&20e-9));
    (session, result)
}

#[test]
fn floating_base_retains_its_total_charge_at_startup_and_during_a_collector_ramp() {
    // CJE=20 pF and CJC=60 pF give Qbase = 80 pF * Vb - 60 pF * Vc.
    // The small IS makes conduction negligible throughout the ramp.
    for (kind, sign) in [("NPN", 1.), ("PNP", -1.)] {
        for (card, offset) in [("", 0.), (".IC V(b)=-.1 V(c)=.05", -0.1 - 0.75 * 0.05)] {
            let deck = format!(
                "Vc c 0 PWL(0 {} 4n {} 20n {})\nQ1 c b 0 QM\n\
                 .MODEL QM {kind}(IS=1e-25 CJE=20p MJE=0 CJC=60p MJC=0)\n{card}",
                0.25 * sign,
                0.25 * sign,
                0.35 * sign
            );
            let (session, result) = simulate(&deck);
            let base = session.circuit().get_node_index("b").unwrap();
            for (t, actual) in result.node_voltage(base) {
                let collector = sign * (0.25 + 0.1 * (t - 4e-9).max(0.) / 16e-9);
                let expected = offset + 0.75 * collector;
                assert!(
                    (actual - expected).abs() < 1e-8,
                    "{deck}\nVb at {t} s: {actual} vs {expected}"
                );
            }
        }
    }
}

const MODELS: &str = ".MODEL DL D(IS=1e-20 RS=0 CJO=30p M=.5 VJ=.8)\n\
                      .MODEL DH D(IS=1e-20 RS=0 CJO=70p M=.5 VJ=.8)";

// The floating node is the cathode of the lower diode and the anode of
// the upper one. Integrate C0 / sqrt(1 + Vreverse / VJ) in pC.
fn charge(low_drop: f64, high_drop: f64) -> f64 {
    let integral = |v: f64| 1.6 * ((1. + v / 0.8).sqrt() - 1.);
    30. * integral(low_drop) - 70. * integral(high_drop)
}

fn lower_voltage(available: f64, target: f64) -> f64 {
    let (mut lo, mut hi) = (0_f64, available);
    assert!(charge(0., available) < target && target < charge(available, 0.));
    for _ in 0..60 {
        let v = lo.midpoint(hi);
        if charge(v, available - v) < target {
            lo = v;
        } else {
            hi = v;
        }
    }
    lo
}

fn check_held(deck: &str, expected: &[(&str, f64)]) {
    let (session, result) = simulate(deck);
    for &(name, voltage) in expected {
        let node = session.circuit().get_node_index(name).unwrap();
        for (t, actual) in result.node_voltage(node) {
            // Over 20 ns the numerical node shunt removes less than 1 nV.
            assert!(
                (actual - voltage).abs() < 1e-8,
                "{deck}\nV({name}) at {t} s: {actual} vs {voltage}"
            );
        }
    }
}

#[test]
fn depletion_sharing_conserves_signed_precharge_in_either_device_order() {
    for devices in [
        "Dlow 0 x DL\nDhigh x rail DH",
        "Dhigh x rail DH\nDlow 0 x DL",
    ] {
        for (card, target) in [
            ("", 0.),
            (".IC V(x)=.05 V(rail)=.4", charge(0.05, 0.35)),
            (".IC V(x)=.4 V(rail)=.45", charge(0.4, 0.05)),
        ] {
            let deck = format!("V1 rail 0 1.6\n{devices}\n{MODELS}\n{card}");
            check_held(&deck, &[("x", lower_voltage(1.6, target))]);
        }
    }
}

#[test]
fn diffusion_charge_shares_with_depletion_before_forward_current_discharges_the_node() {
    // Bias Dstore at 0 or 0.5 µA before the rail step. With equal .IC
    // voltages on both terminals of Dload, its initial charge is zero.
    let is = 1e-9;
    let vt = 0.025;
    let cap = 10e-12;
    let voltage = |current: f64| vt * (current / is).ln_1p();
    for initial in [0., 0.5e-6] {
        let before = voltage(initial);
        let tt = 1e-6;
        // Choose the step for exactly 4 µA at t=0. The node must conserve
        // TT * I(Vx) + C * (Vx - Vrail) across the instantaneous change.
        let expected = voltage(4e-6);
        let rail = expected + tt * (4e-6 - initial) / cap;
        let deck = format!(
            "V1 rail 0 {rail}\nDstore x 0 DT\nDload x rail DL\n\
             .MODEL DT D(IS=1n VT=25m N=1 RS=0 TT=1u)\n\
             .MODEL DL D(IS=1e-20 RS=0 CJO=10p M=0)\n\
             .IC V(x)={before} V(rail)={before}"
        );
        let (session, result) = simulate(&deck);
        let x = session.circuit().get_node_index("x").unwrap() - 1;
        let actual = result.voltages[0][x];
        assert!(
            (actual - expected).abs() < 1e-9,
            "{deck}\nVx={actual} vs {expected}"
        );
        // After startup, integrate dt = -(C + TT*dI/dV) dV / I
        // from the expected initial voltage to each measured sample.
        for (&t, row) in result.time_points.iter().zip(&result.voltages).skip(1) {
            let v = row[x];
            let diffusion = tt * ((expected / vt).exp_m1() / (v / vt).exp_m1()).ln();
            let depletion = cap * vt / is * ((-expected / vt).exp_m1() / (-v / vt).exp_m1()).ln();
            let elapsed = diffusion + depletion;
            // Allow the 1 ns first backward Euler step and the 1 pS node shunt.
            assert!((elapsed - t).abs() < 1e-12, "{deck}\n{elapsed} vs {t} s");
        }
    }
}

#[test]
fn a_capacitor_across_a_junction_enforces_its_explicit_voltage() {
    for drop in [0., 1.] {
        let deck = format!(
            "V1 rail 0 1.6\nDlow 0 x DL\nDhigh x rail DH\n{MODELS}\n\
             Cfixed rail x 20p IC={drop}\n.IC V(x)=.05 V(rail)=.4"
        );
        check_held(&deck, &[("x", 1.6 - drop)]);
    }
}

#[test]
fn an_isolated_capacitor_fixes_the_difference_but_preserves_the_combined_charge() {
    // Cfixed has equal and opposite plate charges. Its IC supersedes the
    // requested difference of 0.2 V. Both junctions retain their combined Q.
    let deck = format!(
        "V1 rail 0 1.6\nDlow 0 lo DL\nDhigh hi rail DH\n{MODELS}\n\
         Cfixed hi lo 20p IC=.25\n.IC V(lo)=.1 V(hi)=.3 V(rail)=.5"
    );
    let lo = lower_voltage(1.6 - 0.25, charge(0.1, 0.2));
    check_held(&deck, &[("lo", lo), ("hi", lo + 0.25)]);
}
