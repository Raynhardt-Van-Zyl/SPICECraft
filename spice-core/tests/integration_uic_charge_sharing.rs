use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};
use std::fmt::Write;

fn uic<const N: usize>(deck: &str, stop: f64, probes: [&str; N]) -> Vec<(f64, [f64; N])> {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let columns = probes.map(|name| session.circuit().get_node_index(name).unwrap() - 1);
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient response");
    };
    assert_eq!(result.time_points.first(), Some(&0.));
    assert_eq!(result.time_points.last(), Some(&stop));
    assert_eq!(result.time_points.len(), result.voltages.len());
    result
        .time_points
        .into_iter()
        .zip(result.voltages)
        .map(|(time, row)| (time, columns.map(|index| row[index])))
        .collect()
}

fn close(time: f64, actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 2e-8,
        "at {time:e} s: {actual} V vs {expected} V"
    );
}

#[test]
fn gate_drive_shares_charge_with_the_drain_junction_before_rc_relaxation() {
    // CGDO * W = CBD = 10 pF. Balancing drain charge therefore gives
    // Vd(0+) = Vd(IC) + (0.4 - Vg(IC))/2. An explicit capacitor IC
    // fixes the drain directly and adds its capacitance to the RC tail.
    for (initial, start, capacitance) in [
        ("", 0.2, 20e-12),
        (".IC V(d)=.1", 0.3, 20e-12),
        (".IC V(d)=.1 V(g)=.4", 0.1, 20e-12),
        (".IC V(d)=.1\nCfix d 0 3p IC=.05", 0.05, 23e-12),
    ] {
        let deck = format!(
            "Vg g 0 .4\nI1 0 d 1u\nR1 d 0 1meg\nM1 d g 0 0 MM W=10u L=1u\n\
             .model MM NMOS(VTO=.7 CGDO=1u CBD=10p MJ=0)\n{initial}\n.tran 2n 2u 0 2n UIC\n"
        );
        let conductance = 1e-6 + 1e-12; // 1 MΩ load and the 1 pS node shunt
        let steady = 1e-6 / conductance;
        for (time, [drain]) in uic(&deck, 2e-6, ["d"]) {
            let expected = steady + (start - steady) * (-time * conductance / capacitance).exp();
            close(time, drain, expected);
        }
    }
}

#[test]
fn moving_gate_preserves_total_charge_on_either_graded_diffusion() {
    for (kind, sign) in [("NMOS", 1.), ("PMOS", -1.)] {
        for (pins, caps) in [
            ("x g 0 0", "CGDO=1u CBD=10p"),
            ("0 g x 0", "CGSO=1u CBS=10p"),
        ] {
            let deck = format!(
                "Vg g 0 PWL(0 {} 10n {})\nM1 {pins} MM W=10u L=1u\n\
                 .model MM {kind}(VTO={} {caps} MJ=.5 PB=.8)\n\
                 .IC V(x)={} V(g)={}\n.tran 100p 10n 0 100p UIC\n",
                sign * 0.4,
                sign * 0.6,
                sign * 1.5,
                sign * 0.12,
                -sign * 0.08
            );
            // Normalize by polarity and the common 10 pF capacitance.
            // Q/C = x - g + 2 PB (sqrt(1 + x/PB) - 1). Completing the
            // square gives sqrt(1 + x/PB) directly for any gate voltage.
            let pb = 0.8_f64;
            let stored = 0.12 + 0.08 + 2. * pb * ((1. + 0.12 / pb).sqrt() - 1.);
            for (time, [x]) in uic(&deck, 10e-9, ["x"]) {
                let gate = 0.4 + 0.2 * time / 10e-9;
                let root = (4. + (gate + stored) / pb).sqrt() - 1.;
                close(time, x, sign * pb * (root * root - 1.));
            }
        }
    }
}

#[test]
fn coupled_floating_drains_are_independent_of_device_order() {
    let first = "M1 a g 0 0 MM W=10u L=1u";
    let second = "M2 b a 0 0 MM W=10u L=1u";
    for (top, bottom) in [(first, second), (second, first)] {
        let deck = format!(
            "Vg g 0 PWL(0 .5 10n .2)\n{top}\n{bottom}\n\
             .model MM NMOS(VTO=1 CGDO=1u CBD=10p MJ=0)\n\
             .IC V(a)=.05 V(b)=.03\n.tran 100p 10n 0 100p UIC\n"
        );
        // For equal capacitors the changes from .IC satisfy
        // 3 Δa - Δb = Δg and 2 Δb - Δa = 0.
        for (time, [a, b]) in uic(&deck, 10e-9, ["a", "b"]) {
            let gate = 0.5 - 0.3 * time / 10e-9;
            close(time, a, 0.05 + 0.4 * gate);
            close(time, b, 0.03 + 0.2 * gate);
        }
    }
}

#[test]
fn a_floating_voltage_constraint_preserves_the_pair_total_charge() {
    for link in ["Vab a b .1", "Cab a b 3p IC=.1"] {
        let deck = format!(
            "Vg g 0 .4\n{link}\nM1 a g 0 0 GD W=10u L=1u\nM2 b 0 0 0 BD\n\
             .model GD NMOS(VTO=1 CGDO=2u)\n.model BD NMOS(VTO=1 CBD=10p MJ=0)\n\
             .tran 100p 10n 0 100p UIC\n"
        );
        // The link transfers charge inside the pair. The external plates
        // obey 20 pF (a - 0.4) + 10 pF b = 0 while a - b = 0.1 V.
        for (time, [a, b]) in uic(&deck, 10e-9, ["a", "b"]) {
            close(time, a, 0.3);
            close(time, b, 0.2);
        }
    }
}

fn check_mixed_capacitances(reference: &str) {
    // Independent dividers with the same ratio but 12 decades between
    // their capacitances. Recovering the weaker charge by subtraction
    // from the total at the shared reference loses significant digits.
    let large = format!("M1 a g {reference} {reference} MA W=10u L=1u");
    let small = format!("M2 b g {reference} {reference} MB W=10u L=1u");
    for (first, second) in [(&large, &small), (&small, &large)] {
        for extra in [0, 100] {
            let mut deck = format!(
                "Vg g {reference} .4\n{first}\n{second}\n\
                 .model MA NMOS(CGDO=1e-7 CBD=1e-12 MJ=0)\n\
                 .model MB NMOS(CGDO=1e-19 CBD=1e-24 MJ=0)\n"
            );
            if reference != "0" {
                // Resistive loads determine common mode but cannot
                // supply any instantaneous charge.
                deck.push_str("Rref ref 0 1k\nRa a 0 100k\nRb b 0 100k\n");
            }
            // Cross the sparse threshold without changing the dividers.
            for index in 0..extra {
                writeln!(deck, "R{index} pad{index} 0 1k").unwrap();
            }
            deck.push_str(".tran 1p 1p UIC\n");
            let samples = uic(&deck, 1e-12, ["a", "b", "g"]);
            let [a, b, g] = samples[0].1;
            close(0., g - a, 0.2);
            close(0., g - b, 0.2);
            if reference == "0" {
                // The 1 pS shunt matters for the 2e-24 F load. Its first
                // backward Euler step reduces Vb by a factor 1 + h G/C.
                let (time, [a, b, _]) = samples[1];
                close(time, a, 0.2);
                close(time, b, 0.2 / (1. + time * 1e-12 / 2e-24));
            }
        }
    }
}

#[test]
fn a_small_drain_charge_is_not_lost_in_the_ground_charge_sum() {
    check_mixed_capacitances("0");
}

#[test]
fn a_small_drain_charge_is_preserved_when_the_shared_drive_floats() {
    check_mixed_capacitances("ref");
}
