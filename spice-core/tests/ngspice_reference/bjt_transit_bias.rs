use super::{
    compare, compare_poles, ngspice, transient_voltage, voltage_roots, ACAnalysis, AnalysisRequest,
    DCAnalysis, NoiseAnalysis, RunOutput, SimulationSession, PZ,
};

// Every charge and base charge parameter, with a transit time that grows a lot.
const STRONG: &str = "IS=5f BF=150 BR=5 VAF=40 VAR=15 IKF=30m IKR=5m CJE=4p CJC=3p RB=20 RC=2 \
    RE=1 TR=5n TF=1n";
// ngspice adds GMIN inside each junction, SPICECraft from node to ground.
const GMIN: &str = ".options gmin=1e-18\n";
// The library card of the 2N3904 with the note "Fairchild pid=23 case=TO92". Only
// Ise=6.734f differs from the data sheet. ATTRIBUTION.md has the sources.
const Q2N3904: &str = ".model Q2N3904 NPN(Is=6.734f Xti=3 Eg=1.11 Vaf=74.03 Bf=416.4 Ne=1.259
+ Ise=6.734f Ikf=66.78m Xtb=1.5 Br=.7371 Nc=2 Isc=0 Ikr=0 Rc=1
+ Cjc=3.638p Mjc=.3085 Vjc=.75 Fc=.5 Cje=4.493p Mje=.2593 Vje=.75
+ Tr=239.5n Tf=301.2p Itf=.4 Vtf=4 Xtf=2 Rb=10)
";
// Both cards as the data sheets print them. The one of the 2N3904 has Ise=6.734,
// which is a factor of Is.
const PRINTED_2N3904: &str = include_str!("../common/2n3904.cir");
const PRINTED_2N3906: &str = include_str!("../common/2n3906.cir");

fn polarities() -> [(&'static str, f64); 2] {
    [("NPN", 1.), ("PNP", -1.)]
}

fn vendors() -> [(&'static str, &'static str, f64); 3] {
    [
        ("Q2N3904", Q2N3904, 1.),
        ("Q2N3904", PRINTED_2N3904, 1.),
        ("Q2N3906", PRINTED_2N3906, -1.),
    ]
}

fn strict(deck: &str) -> SimulationSession {
    SimulationSession::from_netlist_strict(deck, "deck").unwrap()
}

fn admittances(label: &str, model: &str, kind: &str, sign: f64, extra: &str, [u, v]: [f64; 2]) {
    for driven in ["Vb", "Vc"] {
        let ac = |name| if name == driven { " AC 1" } else { "" };
        let deck = format!(
            "* Admittance\nVb b 0 {:e}{}\nVc c 0 {:e}{}\nVe e 0 0\nQ1 c b e QX\n{extra}\n\
             .MODEL QX {kind}({model})\n",
            sign * u,
            ac("Vb"),
            sign * (u - v),
            ac("Vc")
        );
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let point = &ACAnalysis::new(1e8, 1e8, 1).run(session.circuit()).unwrap()[0];
        let reference = ngspice(
            &format!("{deck}{GMIN}"),
            "ac lin 1 100meg 100meg",
            ["real(i(Vb))", "imag(i(Vb))", "real(i(Vc))", "imag(i(Vc))"],
        );
        let [b, c] = ["vb", "vc"].map(|s| point.branch_currents[s]);
        // A component far below the magnitude has fewer digits.
        let magnitudes = [b.norm(), b.norm(), c.norm(), c.norm()];
        let parts = [b.re, b.im, c.re, c.im].into_iter().zip(reference);
        for (part, (actual, reference)) in parts.enumerate() {
            compare(
                &format!("{kind} {label} [{u}, {v}] {driven} component {part}"),
                actual,
                reference,
                3e-5 * magnitudes[part],
                0.,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn terminal_admittances_with_a_bias_dependent_transit_time() {
    for (kind, sign) in polarities() {
        for bias in ["XTF=8 ITF=20m VTF=2", "XTF=8 ITF=20m", "XTF=8 VTF=2"] {
            for point in [[0.75, -2.], [0.8, -0.5], [0.82, 0.78]] {
                admittances(bias, &format!("{STRONG} {bias}"), kind, sign, "", point);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn transit_time_parameters_do_not_follow_the_temperature() {
    for (kind, sign) in polarities() {
        for (celsius, u) in [(-40, 0.9), (125, 0.62)] {
            admittances(
                &format!("{celsius} °C"),
                &format!("{STRONG} XTF=8 ITF=20m VTF=2"),
                kind,
                sign,
                &format!(".TEMP {celsius}"),
                [u, -1.],
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn amplifier_noise_and_pole_with_a_bias_dependent_transit_time() {
    for (kind, sign) in polarities() {
        let deck = format!(
            "* Amplifier\nV1 in 0 DC {} AC 1\nVcc rail 0 {}\nRs in b 50\nRl rail out 50\n\
             Q1 out b 0 QX\n.MODEL QX {kind}(IS=5f BF=150 VAF=40 TF=1n XTF=8 ITF=20m VTF=2)\n",
            sign * 0.77,
            sign * 5.
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        session.circuit_mut().set_temperature(27.).unwrap();
        let noise = NoiseAnalysis::new(1e8, 1e8, 1)
            .output_node("out")
            .run_with_input(session.circuit(), "V1")
            .unwrap();
        let reference = ngspice(
            &format!("{deck}{GMIN}"),
            "noise v(out) V1 lin 1 100meg 100meg\nsetplot noise1",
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
                3e-5,
            );
        }
        let [re, im] = ngspice(
            &format!("{deck}{GMIN}"),
            PZ,
            ["real(pole(1))", "imag(pole(1))"],
        );
        compare_poles(&voltage_roots(&deck), &[[re, im]], 3e-5);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn vendor_card_bias_across_temperature() {
    for (name, card, sign) in vendors() {
        for celsius in [-40, 27, 125] {
            // From 0.2 mA to 70 mA of collector current, and saturation.
            for (base, load) in [("1u", "2k"), ("100u", "220"), ("1m", "47"), ("1m", "1k")] {
                let negative = if sign > 0. { "" } else { "-" };
                let deck = format!(
                    "* Vendor bias\n.TEMP {celsius}\nIb 0 b {negative}{base}\nVcc rail 0 {}\n\
                     Rl rail c {load}\nQ1 c b 0 {name}\n{card}",
                    sign * 10.
                );
                let session = strict(&format!("{deck}.OP\n.END\n"));
                let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
                let reference = ngspice(&format!("{deck}{GMIN}"), "op", ["v(b)", "v(c)"]);
                for (node, reference) in ["b", "c"].into_iter().zip(reference) {
                    let index = session.circuit().get_node_index(node).unwrap() - 1;
                    compare(
                        &format!("{name} {celsius} °C Ib={base} Rl={load} V({node})"),
                        voltages[index],
                        reference,
                        2e-5,
                        0.,
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn vendor_card_gain_over_frequency() {
    for (name, card, sign) in vendors() {
        for (base, load) in [(100e-6, 220.), (1e-3, 47.)] {
            let deck = format!(
                "* Vendor amplifier\nIb 0 b {:e}\nVin in 0 DC 0 AC 1\nRin in x 50\nCin x b 1u\n\
                 Vcc rail 0 {}\nRl rail c {load}\nQ1 c b 0 {name}\n{card}",
                sign * base,
                sign * 10.
            );
            let mut session = strict(&format!("{deck}.AC DEC 1 1k 1g\n.END\n"));
            let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
                panic!("expected AC output");
            };
            assert_eq!(results.len(), 7);
            let node = session.circuit().get_node_index("c").unwrap() - 1;
            for part in ["real", "imag"] {
                let probes: [_; 7] = std::array::from_fn(|i| format!("{part}(v(c))[{i}]"));
                let reference = ngspice(&format!("{deck}{GMIN}"), "ac dec 1 1k 1g", probes);
                for (point, reference) in results.iter().zip(reference) {
                    let gain = point.voltages[node];
                    compare(
                        &format!("{name} Ib={base} {part} gain at {:e} Hz", point.frequency),
                        if part == "real" { gain.re } else { gain.im },
                        reference,
                        2e-5 * gain.norm(),
                        0.,
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn vendor_card_switching_with_storage_time() {
    for (name, card, sign) in vendors() {
        // 10 mA of collector current and 1 mA into and out of the base.
        let deck = format!(
            "* Vendor switch\nVin in 0 PWL(0 {off} 20n {off} 21n {on} 300n {on} 301n {off})\n\
             Rb in b 10k\nVcc rail 0 {}\nRl rail c 275\nQ1 c b 0 {name}\n{card}\
             .TRAN 0.05n 700n 0 0.05n\n",
            sign * 3.,
            off = sign * -9.1,
            on = sign * 10.9,
        );
        let mut session = strict(&format!("{deck}.END\n"));
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output");
        };
        let ticks = [
            10, 30, 40, 50, 60, 100, 300, 350, 400, 450, 500, 550, 600, 700,
        ];
        let index = |node| session.circuit().get_node_index(node).unwrap() - 1;
        for node in ["b", "c"] {
            let reference = ngspice(
                &format!("{deck}{GMIN}"),
                &format!("run\nlinearize v({node})"),
                ticks.map(|i| format!("v({node})[{}]", i * 20)),
            );
            for (ns, reference) in ticks.into_iter().zip(reference) {
                compare(
                    &format!("{name} V({node}) at {ns} ns"),
                    transient_voltage(&result, index(node), f64::from(ns) / 1e9),
                    reference,
                    1e-4,
                    0.,
                );
            }
        }
        // The collector leaves saturation long after the input edge.
        let level = 0.3;
        let collector = |i: usize| sign * result.voltages[i][index("c")];
        let after = (1..result.time_points.len())
            .find(|&i| result.time_points[i] > 301e-9 && collector(i) >= level)
            .unwrap();
        let [t0, t1] = [after - 1, after].map(|i| result.time_points[i]);
        let [v0, v1] = [after - 1, after].map(collector);
        let storage = t0 + (level - v0) / (v1 - v0) * (t1 - t0) - 300e-9;
        let edge = if sign > 0. { "rise" } else { "fall" };
        let [crossing] = ngspice(
            &format!("{deck}{GMIN}"),
            &format!(
                "run\nmeas tran leaves when v(c)={} {edge}=last",
                sign * level
            ),
            ["leaves"],
        );
        compare(
            &format!("{name} storage time"),
            storage,
            crossing - 300e-9,
            0.,
            1e-3,
        );
    }
}
