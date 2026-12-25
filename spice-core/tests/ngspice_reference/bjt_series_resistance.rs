use super::{
    compare, ngspice, transient_voltage, ACAnalysis, AnalysisRequest, DCAnalysis, NoiseAnalysis,
    RunOutput, SimulationSession,
};

// The 2N3904 card of the base charge tests with larger terminal resistances than
// the Rb=10 and Rc=1 of the library card.
const Q2N3904: &str = "IS=6.734f XTI=3 EG=1.11 VAF=74.03 BF=416.4 NE=1.259 ISE=6.734f \
    IKF=66.78m XTB=1.5 BR=.7371 NC=2 ISC=0 IKR=0 CJC=3.638p MJC=.3085 VJC=.75 FC=.5 \
    CJE=4.493p MJE=.2593 VJE=.75 TR=239.5n TF=301.2p RB=100 RC=10 RE=2";
// ngspice adds GMIN inside each junction, SPICECraft from node to ground.
const GMIN: &str = ".options gmin=1e-18\n";

fn polarities() -> [(&'static str, f64); 2] {
    [("NPN", 1.), ("PNP", -1.)]
}

#[test]
#[ignore = "requires ngspice"]
fn collector_voltage_with_a_base_resistance() {
    // Without its resistances the transistor is in deep saturation, at 23 mV.
    let deck = "* Series resistances\nV1 v 0 5\nR1 v c 1k\nVb b 0 .8\nQ1 c b 0 QM\n\
                .MODEL QM NPN(IS=1e-15 BF=100 RB=1k RE=10 RC=10)\n";
    let session = SimulationSession::from_netlist_strict(&format!("{deck}.OP\n.END\n"), "deck");
    let session = session.unwrap();
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    let [reference] = ngspice(&format!("{deck}{GMIN}"), "op", ["v(c)"]);
    let node = session.circuit().get_node_index("c").unwrap() - 1;
    // The simulators use slightly different thermal voltages.
    compare("saturated V(c)", voltages[node], reference, 2e-5, 0.);
}

#[test]
#[ignore = "requires ngspice"]
fn terminal_currents_with_series_resistances_across_temperature() {
    for (kind, sign) in polarities() {
        for celsius in [-40, 27, 125] {
            for (u, v) in [(0.7, -2.), (0.9, -2.), (0.9, 0.85), (-2., 0.9)] {
                let deck = format!(
                    "* Currents\n.TEMP {celsius}\nVb b 0 {:e}\nVc c 0 {:e}\nVe e 0 0\n\
                     Q1 c b e QX\n.MODEL QX {kind}({Q2N3904})\n",
                    sign * u,
                    sign * (u - v)
                );
                let session = SimulationSession::from_netlist(&deck).unwrap();
                let (_, state) = DCAnalysis::new()
                    .operating_point_state(session.circuit())
                    .unwrap();
                let reference = ngspice(&format!("{deck}{GMIN}"), "op", ["i(Vb)", "i(Ve)"]);
                for (source, reference) in ["vb", "ve"].into_iter().zip(reference) {
                    compare(
                        &format!("{kind} {celsius} °C [{u}, {v}] I({source})"),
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

#[test]
#[ignore = "requires ngspice"]
fn terminal_admittances_behind_series_resistances() {
    for (kind, sign) in polarities() {
        for (u, v) in [(0.75, -2.), (0.85, 0.8)] {
            for driven in ["Vb", "Vc"] {
                for frequency in ["1meg", "100meg", "5g"] {
                    let ac = |name| if name == driven { " AC 1" } else { "" };
                    let deck = format!(
                        "* Admittance\nVb b 0 {:e}{}\nVc c 0 {:e}{}\nVe e 0 0\nQ1 c b e QX\n\
                         .MODEL QX {kind}({Q2N3904})\n",
                        sign * u,
                        ac("Vb"),
                        sign * (u - v),
                        ac("Vc")
                    );
                    let session = SimulationSession::from_netlist(&deck).unwrap();
                    let hertz = match frequency {
                        "1meg" => 1e6,
                        "100meg" => 1e8,
                        _ => 5e9,
                    };
                    let point = &ACAnalysis::new(hertz, hertz, 1)
                        .run(session.circuit())
                        .unwrap()[0];
                    let reference = ngspice(
                        &format!("{deck}{GMIN}"),
                        &format!("ac lin 1 {frequency} {frequency}"),
                        ["real(i(Vb))", "imag(i(Vb))", "real(i(Vc))", "imag(i(Vc))"],
                    );
                    let [b, c] = ["vb", "vc"].map(|s| point.branch_currents[s]);
                    // A component far below the magnitude has fewer digits.
                    let magnitudes = [b.norm(), b.norm(), c.norm(), c.norm()];
                    for (part, (actual, reference)) in [b.re, b.im, c.re, c.im]
                        .into_iter()
                        .zip(reference)
                        .enumerate()
                    {
                        compare(
                            &format!("{kind} [{u}, {v}] {driven} {frequency} component {part}"),
                            actual,
                            reference,
                            2e-5 * magnitudes[part],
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
fn amplifier_noise_of_series_resistances() {
    for (kind, sign) in polarities() {
        let deck = format!(
            "* Amplifier noise\nV1 in 0 DC {} AC 1\nVcc rail 0 {}\nRs in b 50\nRl rail out 200\n\
             Q1 out b 0 QX\n.MODEL QX {kind}({Q2N3904})\n",
            sign * 0.78,
            sign * 10.
        );
        for (frequency, text) in [(1e3, "1k"), (1e8, "100meg")] {
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            session.circuit_mut().set_temperature(27.).unwrap();
            let noise = NoiseAnalysis::new(frequency, frequency, 1)
                .output_node("out")
                .run_with_input(session.circuit(), "V1")
                .unwrap();
            let reference = ngspice(
                &format!("{deck}{GMIN}"),
                &format!("noise v(out) V1 lin 1 {text} {text}\nsetplot noise1"),
                ["onoise_spectrum", "inoise_spectrum"],
            );
            let actual = [noise[0].output.total_noise, noise[0].input_noise.unwrap()];
            for (label, (actual, reference)) in ["output", "input"]
                .into_iter()
                .zip(actual.into_iter().zip(reference))
            {
                compare(
                    &format!("{kind} {label} noise at {text}"),
                    actual,
                    reference,
                    0.,
                    2e-5,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn switching_through_the_series_resistances() {
    for (kind, sign) in polarities() {
        // With UIC the junctions start at the terminal voltages of .IC.
        for (uic, initial) in [("", ""), (" UIC", ".IC V(b)=SIGN0.4 V(c)=SIGN3\n")] {
            let initial = initial.replace("SIGN", if sign > 0. { "" } else { "-" });
            let deck = format!(
                "* Switching\nVin in 0 PWL(0 {} 10n {} 12n {} 60n {} 62n {} 150n {})\n\
                 Rs in b 1k\nVcc rail 0 {}\nRl rail c 470\nQ1 c b 0 QX\n\
                 .MODEL QX {kind}({Q2N3904})\n{initial}.TRAN 0.05n 150n 0 0.05n{uic}\n",
                sign * 0.2,
                sign * 0.2,
                sign * 3.,
                sign * 3.,
                sign * 0.2,
                sign * 0.2,
                sign * 5.
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected transient for {deck}");
            };
            let ticks = [2, 5, 10, 15, 20, 40, 60, 80, 120, 150];
            for name in ["b", "c"] {
                let node = session.circuit().get_node_index(name).unwrap() - 1;
                let reference = ngspice(
                    &format!("{deck}{GMIN}"),
                    &format!("run\nlinearize v({name})"),
                    ticks.map(|i| format!("v({name})[{}]", i * 20)),
                );
                for (ns, reference) in ticks.into_iter().zip(reference) {
                    compare(
                        &format!("{kind}{uic} V({name}) at {ns} ns"),
                        transient_voltage(&result, node, f64::from(ns) / 1e9),
                        reference,
                        2e-5,
                        0.,
                    );
                }
            }
        }
    }
}
