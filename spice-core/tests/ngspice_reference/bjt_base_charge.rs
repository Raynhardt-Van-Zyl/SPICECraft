use super::{
    compare, ngspice, transient_voltage, ACAnalysis, AnalysisRequest, DCAnalysis, NoiseAnalysis,
    RunOutput, SimulationSession,
};

// A widely published 2N3904 card. The series resistance tests add terminal
// resistances. The kernel does not model its bias-dependent transit time.
const Q2N3904: &str = "IS=6.734f XTI=3 EG=1.11 VAF=74.03 BF=416.4 NE=1.259 ISE=6.734f \
    IKF=66.78m XTB=1.5 BR=.7371 NC=2 ISC=0 IKR=0 CJC=3.638p MJC=.3085 VJC=.75 FC=.5 \
    CJE=4.493p MJE=.2593 VJE=.75 TR=239.5n TF=301.2p";
// Both directions with knees low enough to dominate.
const SYMMETRIC: &str =
    "IS=5f BF=150 BR=20 VAF=40 VAR=15 IKF=3m IKR=1m ISE=30f NE=1.7 ISC=200f NC=1.8 XTB=1.2 EG=1.16 XTI=3.5";
// ngspice adds GMIN inside each junction, SPICECraft from node to ground.
const GMIN: &str = ".options gmin=1e-18\n";

fn polarities() -> [(&'static str, f64); 2] {
    [("NPN", 1.), ("PNP", -1.)]
}

#[test]
#[ignore = "requires ngspice"]
fn gummel_curves_from_leakage_to_high_injection() {
    for (kind, sign) in polarities() {
        for (name, params) in [("2N3904", Q2N3904), ("symmetric", SYMMETRIC)] {
            for reverse in [false, true] {
                for u in [0.3, 0.5, 0.65, 0.8, 0.9] {
                    // Swap collector and emitter for the reverse curve.
                    let pins = if reverse { "e b c" } else { "c b e" };
                    let deck = format!(
                        "* Gummel point\nVb b 0 {:e}\nVc c 0 {:e}\nVe e 0 0\nQ1 {pins} QX\n\
                         .MODEL QX {kind}({params})\n",
                        sign * u,
                        sign * (u + 1.)
                    );
                    let session = SimulationSession::from_netlist(&deck).unwrap();
                    let (_, state) = DCAnalysis::new()
                        .operating_point_state(session.circuit())
                        .unwrap();
                    let reference = ngspice(&format!("{deck}{GMIN}"), "op", ["i(Vb)", "i(Ve)"]);
                    for (source, reference) in ["vb", "ve"].into_iter().zip(reference) {
                        compare(
                            &format!("{kind} {name} reverse={reverse} Vbe={u} I({source})"),
                            state.branch_currents[source],
                            reference,
                            5e-12,
                            2e-5,
                        );
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn leakage_in_amperes_or_as_a_factor_of_is() {
    let values = ["1p", "1e-4", "1.0001e-4", "500"];
    for (kind, sign) in polarities() {
        for celsius in [-40, 27, 125] {
            let mut deck = format!("* Leakage\n.TEMP {celsius}\nVp p 0 {:e}\n", sign * 2.4);
            let mut names = Vec::new();
            for (field, pins) in [
                ("ISE", ["p", "0"]),
                ("C2", ["p", "0"]),
                ("ISC", ["0", "p"]),
                ("C4", ["0", "p"]),
            ] {
                for value in values {
                    let i = names.len();
                    let [c, e] = pins;
                    deck += &format!(
                        "Vb{i} b{i} 0 {:e}\nQ{i} {c} b{i} {e} Q{i}\n\
                         .MODEL Q{i} {kind}(IS=5f BF=150 BR=20 NE=1.7 NC=1.8 XTB=1.5 {field}={value})\n",
                        sign * 0.4
                    );
                    names.push(format!("{field}={value}"));
                }
            }
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let (_, state) = DCAnalysis::new()
                .operating_point_state(session.circuit())
                .unwrap();
            let probes: [String; 16] = std::array::from_fn(|i| format!("i(Vb{i})"));
            let reference = ngspice(&format!("{deck}{GMIN}"), "op", probes);
            for (i, (name, reference)) in names.iter().zip(reference).enumerate() {
                compare(
                    &format!("{kind} {celsius} °C {name}"),
                    state.branch_currents[&format!("vb{i}")],
                    reference,
                    5e-12,
                    2e-5,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn data_sheet_card_with_a_leakage_factor() {
    // The data sheet prints ISE without the f of the library card.
    let card = Q2N3904.replace("ISE=6.734f", "ISE=6.734");
    let deck = format!(
        "* Data sheet\nIb 0 b 100u\nVcc rail 0 10\nRl rail c 220\nQ1 c b 0 QX\n\
         .MODEL QX NPN({card} RB=10 RC=1)\n.OP\n.END\n"
    );
    let session = SimulationSession::from_netlist_strict(&deck, "deck").unwrap();
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    let reference = ngspice(
        &deck.replace(".OP\n.END", GMIN.trim_end()),
        "op",
        ["v(b)", "v(c)"],
    );
    for (name, reference) in ["b", "c"].into_iter().zip(reference) {
        let node = session.circuit().get_node_index(name).unwrap() - 1;
        compare(&format!("V({name})"), voltages[node], reference, 1e-5, 0.);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn output_curves_across_temperature() {
    for (kind, sign) in polarities() {
        for celsius in [-40, 27, 125] {
            for drive in ["1u", "30u", "300u"] {
                let deck = format!(
                    "* Output curve\n.TEMP {celsius}\nIb 0 b {}{drive}\nVcc rail 0 0\n\
                     Rl rail c 10\nQ1 c b 0 QX\n.MODEL QX {kind}({Q2N3904})\n.DC Vcc {} {} {}\n",
                    if sign > 0. { "" } else { "-" },
                    sign * 0.2,
                    sign * 5.,
                    sign * 1.6
                );
                let mut session = SimulationSession::from_netlist(&deck).unwrap();
                let RunOutput::DcSweep { result, .. } =
                    session.run(AnalysisRequest::Infer).unwrap()
                else {
                    panic!("expected DC sweep for {deck}");
                };
                assert_eq!(result.node_voltages.len(), 4);
                for name in ["b", "c"] {
                    let node = session.circuit().get_node_index(name).unwrap() - 1;
                    let probes: [String; 4] = std::array::from_fn(|i| format!("v({name})[{i}]"));
                    let reference = ngspice(&format!("{deck}{GMIN}"), "run", probes);
                    for (i, reference) in reference.into_iter().enumerate() {
                        compare(
                            &format!("{kind} {celsius} °C Ib={drive} V({name}) sample {i}"),
                            result.node_voltages[i][node],
                            reference,
                            2e-6,
                            0.,
                        );
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn terminal_admittances_include_the_modulated_charge() {
    for (kind, sign) in polarities() {
        for (u, v) in [(0.72, -2.), (0.8, 0.5), (0.7, 0.74)] {
            for driven in ["Vb", "Vc"] {
                let ac = |name| if name == driven { " AC 1" } else { "" };
                let deck = format!(
                    "* Admittance\nVb b 0 {:e}{}\nVc c 0 {:e}{}\nVe e 0 0\nQ1 c b e QX\n\
                     .MODEL QX {kind}({SYMMETRIC} TF=2n TR=5n CJE=4p CJC=3p)\n",
                    sign * u,
                    ac("Vb"),
                    sign * (u - v),
                    ac("Vc")
                );
                let session = SimulationSession::from_netlist(&deck).unwrap();
                let point = &ACAnalysis::new(1e7, 1e7, 1).run(session.circuit()).unwrap()[0];
                let reference = ngspice(
                    &format!("{deck}{GMIN}"),
                    "ac lin 1 10meg 10meg",
                    ["real(i(Vb))", "imag(i(Vb))", "real(i(Vc))", "imag(i(Vc))"],
                );
                let [b, c] = ["vb", "vc"].map(|s| point.branch_currents[s]);
                for (part, (actual, reference)) in [b.re, b.im, c.re, c.im]
                    .into_iter()
                    .zip(reference)
                    .enumerate()
                {
                    compare(
                        &format!("{kind} u={u} v={v} {driven} component {part}"),
                        actual,
                        reference,
                        5e-12,
                        2e-5,
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn amplifier_noise_with_base_leakage() {
    for (kind, sign) in polarities() {
        let deck = format!(
            "* Amplifier noise\nV1 in 0 DC {} AC 1\nVcc rail 0 {}\nRs in b 10k\nRl rail out 1k\n\
             Q1 out b 0 QX\n.MODEL QX {kind}({SYMMETRIC})\n",
            sign * 0.9,
            sign * 10.
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        session.circuit_mut().set_temperature(27.).unwrap();
        let noise = NoiseAnalysis::new(1e3, 1e3, 1)
            .run_with_input(session.circuit(), "V1")
            .unwrap();
        let reference = ngspice(
            &format!("{deck}{GMIN}"),
            "noise v(out) V1 lin 1 1k 1k\nsetplot noise1",
            ["onoise_spectrum", "inoise_spectrum"],
        );
        let actual = [noise[0].output.total_noise, noise[0].input_noise.unwrap()];
        for (label, (actual, reference)) in ["output", "input"]
            .into_iter()
            .zip(actual.into_iter().zip(reference))
        {
            compare(
                &format!("{kind} {label} noise"),
                actual,
                reference,
                0.,
                2e-6,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn base_current_pulse_beyond_the_knee() {
    for (kind, sign) in polarities() {
        let deck = format!(
            "* Knee storage\nIb 0 b PWL(0 {}u 10n {}u 60n {}u 160n {}u 210n {}u 300n {}u)\n\
             Vcc rail 0 {}\nRl rail c 100\nQ1 c b 0 QX\n\
             .MODEL QX {kind}({SYMMETRIC} TF=2n)\n.TRAN 0.1n 300n 0 0.1n\n",
            sign * 10.,
            sign * 10.,
            sign * 400.,
            sign * 400.,
            sign * 10.,
            sign * 10.,
            sign * 5.
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient for {deck}");
        };
        let ticks = [5, 20, 40, 60, 100, 160, 180, 210, 250, 300];
        for name in ["b", "c"] {
            let node = session.circuit().get_node_index(name).unwrap() - 1;
            let reference = ngspice(
                &format!("{deck}{GMIN}"),
                &format!("run\nlinearize v({name})"),
                ticks.map(|i| format!("v({name})[{}]", i * 10)),
            );
            for (ns, reference) in ticks.into_iter().zip(reference) {
                compare(
                    &format!("{kind} V({name}) at {ns} ns"),
                    transient_voltage(&result, node, f64::from(ns) / 1e9),
                    reference,
                    2e-6,
                    0.,
                );
            }
        }
    }
}
