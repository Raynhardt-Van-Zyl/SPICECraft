use spice_core::{
    analysis::{
        noise::{KB, Q},
        ACAnalysis, DCAnalysis, NoiseAnalysis, TransferFunctionAnalysis,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
};

const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];
const VT: f64 = KB * 300.15 / Q;
const GMIN: f64 = 1e-12;

/// Independent form of the static equations. Voltages and currents are
/// forward positive.
#[derive(Clone, Copy)]
struct Law {
    is: f64,
    bf: f64,
    br: f64,
    inv_vaf: f64,
    inv_var: f64,
    inv_ikf: f64,
    inv_ikr: f64,
    ise: f64,
    ne: f64,
    isc: f64,
    nc: f64,
    vt: f64,
}

const LAW: Law = Law {
    is: 3e-15,
    bf: 200.,
    br: 4.,
    inv_vaf: 0.,
    inv_var: 0.,
    inv_ikf: 0.,
    inv_ikr: 0.,
    ise: 0.,
    ne: 1.5,
    isc: 0.,
    nc: 2.,
    vt: VT,
};
const MODEL: &str = "IS=3e-15 BF=200 BR=4";

impl Law {
    fn junction(self, is: f64, n: f64, v: f64) -> f64 {
        is * (v / (n * self.vt)).exp_m1()
    }

    fn base_charge(self, u: f64, v: f64) -> f64 {
        let q1 = 1. / (1. - v * self.inv_vaf - u * self.inv_var);
        let q2 = self.junction(self.is, 1., u) * self.inv_ikf
            + self.junction(self.is, 1., v) * self.inv_ikr;
        q1 / 2. * (1. + (1. + 4. * q2).sqrt())
    }

    fn currents(self, u: f64, v: f64) -> [f64; 2] {
        let forward = self.junction(self.is, 1., u);
        let reverse = self.junction(self.is, 1., v);
        let be = forward / self.bf + self.junction(self.ise, self.ne, u);
        let bc = reverse / self.br + self.junction(self.isc, self.nc, v);
        [(forward - reverse) / self.base_charge(u, v) - bc, be + bc]
    }

    /// Forward diffusion charge for one second of transit time.
    fn charge(self, u: f64, v: f64) -> f64 {
        self.junction(self.is, 1., u) / self.base_charge(u, v)
    }
}

#[track_caller]
fn close(label: &str, actual: f64, expected: f64, floor: f64, rel: f64) {
    assert!(
        (actual - expected).abs() <= floor + rel * expected.abs(),
        "{label}: {actual:e} vs {expected:e}"
    );
}

/// Collector and base currents, forward positive, with both junction
/// voltages imposed and the solver's 1 pS shunts removed.
fn clamped(kind: &str, sign: f64, params: &str, extra: &str, [u, v]: [f64; 2]) -> [f64; 2] {
    let circuit = parse_netlist(&format!(
        "Vb b 0 0\nVe e 0 {:e}\nVc c 0 {:e}\nQ1 c b e QX\n.MODEL QX {kind}({MODEL} {params})\n{extra}",
        -sign * u,
        -sign * v
    ))
    .unwrap();
    let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    [
        sign * (-state.branch_currents["vc"] + GMIN * sign * v),
        sign * -state.branch_currents["vb"],
    ]
}

fn cases() -> [(&'static str, Law); 7] {
    let all = Law {
        inv_vaf: 1. / 30.,
        inv_var: 1. / 12.,
        inv_ikf: 1. / 20e-3,
        inv_ikr: 1. / 5e-3,
        ise: 2e-14,
        ne: 1.6,
        isc: 4e-13,
        nc: 1.9,
        ..LAW
    };
    [
        ("NE=3 NC=3", LAW),
        (
            "IKF=20m",
            Law {
                inv_ikf: 1. / 20e-3,
                ..LAW
            },
        ),
        (
            "IK=20m",
            Law {
                inv_ikf: 1. / 20e-3,
                ..LAW
            },
        ),
        (
            "IKR=5m",
            Law {
                inv_ikr: 1. / 5e-3,
                ..LAW
            },
        ),
        ("ISE=2e-14", Law { ise: 2e-14, ..LAW }),
        ("ISC=4e-13", Law { isc: 4e-13, ..LAW }),
        (
            "VAF=30 VAR=12 IKF=20m IKR=5m ISE=2e-14 NE=1.6 ISC=4e-13 NC=1.9",
            all,
        ),
    ]
}

const BIASES: [[f64; 2]; 6] = [
    [0.4, -2.],
    [0.8, -2.],
    [0.95, 0.],
    [0.8, 0.75],
    [-2., 0.8],
    [-1., -1.],
];

#[test]
fn clamped_currents_follow_the_base_charge_equations() {
    for (kind, sign) in POLARITIES {
        for (params, law) in cases() {
            for bias in BIASES {
                let expected = law.currents(bias[0], bias[1]);
                let actual = clamped(kind, sign, params, "", bias);
                for i in 0..2 {
                    let label = format!("{kind} {params} {bias:?} [{i}]");
                    close(&label, actual[i], expected[i], 1e-17, 1e-9);
                }
            }
        }
    }
}

#[test]
fn injection_limits_set_the_slope_of_each_current() {
    // Ic follows IS·exp(V/VT) far below the knee and √(IS·IKF)·exp(V/2VT)
    // far above. Leakage alone gives Ib a slope of 1/(NE·VT).
    let params = "IKF=1u ISE=1e-13 NE=2";
    let at = |u| clamped("NPN", 1., params, "", [u, 0.]);
    let [low, _] = at(0.3);
    close("low", low, 3e-15 * (0.3 / VT).exp(), 0., 2e-3);
    let [high, _] = at(0.9);
    let limit = (3e-15f64 * 1e-6).sqrt() * (0.45 / VT).exp();
    close("high", high, limit, 0., 1e-3);
    let slope = (at(0.21)[1] / at(0.2)[1]).ln() / 0.01;
    close("leakage slope", slope * 2. * VT, 1., 0., 0.03);
}

#[test]
fn zero_currents_leave_the_transport_model_bit_identical() {
    for (kind, sign) in POLARITIES {
        for bias in BIASES {
            let plain = clamped(kind, sign, "VAF=30 VAR=12", "", bias);
            let zero = "VAF=30 VAR=12 IKF=0 IKR=0 ISE=0 NE=1.1 ISC=0 NC=1.2";
            let actual = clamped(kind, sign, zero, "", bias);
            assert_eq!(plain.map(f64::to_bits), actual.map(f64::to_bits));
        }
    }
}

#[test]
fn a_leakage_above_a_tenth_of_a_milliampere_is_a_factor_of_is() {
    let base_current =
        |kind, sign, params: &str, extra: &str, bias| clamped(kind, sign, params, extra, bias)[1];
    for (kind, sign) in POLARITIES {
        for (value, amperes) in [
            ("1p", 1e-12),
            ("1e-6", 1e-6),
            ("1e-4", 1e-4),
            ("1.0000001e-4", 1.0000001e-4 * 3e-15),
            ("0.5", 1.5e-15),
            ("6.734", 6.734 * 3e-15),
            ("500", 1.5e-12),
        ] {
            let emitter = Law {
                ise: amperes,
                ..LAW
            };
            let collector = Law {
                isc: amperes,
                ..LAW
            };
            for (names, law, bias) in [
                (["ISE", "C2"], emitter, [0.4, -2.]),
                (["ISC", "C4"], collector, [-2., 0.4]),
            ] {
                let [first, second] = names
                    .map(|name| base_current(kind, sign, &format!("{name}={value}"), "", bias));
                let label = format!("{kind} {names:?} {value}");
                close(
                    &label,
                    first,
                    law.currents(bias[0], bias[1])[1],
                    1e-17,
                    1e-9,
                );
                assert_eq!(first.to_bits(), second.to_bits(), "{label}");
                // The factor belongs to IS at the nominal temperature.
                for extra in [".TEMP -40\n", ".TEMP 125\n"] {
                    let [factor, current] = [value.to_owned(), format!("{amperes:e}")]
                        .map(|value| format!("{}={value} XTB=1.5", names[0]))
                        .map(|params| base_current(kind, sign, &params, extra, bias));
                    close(&label, factor, current, 0., 1e-12);
                }
            }
        }
    }
}

#[test]
fn parameter_steps_take_the_second_names_of_the_leakage() {
    let run = |params: &str| {
        let deck = format!(
            "* Steps\nVb b 0 .6\nQ1 b b 0 QX\n.PARAM x=1\n.MODEL QX NPN({params})\n\
             .STEP PARAM x LIST 1 4\n.OP\n.END\n"
        );
        let mut session = SimulationSession::from_netlist_strict(&deck, "deck").unwrap();
        session.run(AnalysisRequest::Infer).err()
    };
    for used in ["C2={x}", "C4={x}", "C2=9 NE={x}", "C4=9 NC={x}"] {
        assert!(run(used).is_none(), "{used}: {:?}", run(used));
    }
    for unused in ["C4=9 NE={x}", "C2=9 NC={x}"] {
        let error = run(unused).unwrap().to_string();
        assert!(error.contains("not used"), "{error}");
    }
}

#[test]
fn leakage_follows_the_emission_scaled_temperature_law() {
    for (kind, sign) in POLARITIES {
        for celsius in [-40., 85.] {
            let ratio: f64 = (celsius + 273.15) / 300.15;
            let vt = VT * ratio;
            let exponent = 2.5 * ratio.ln() + 1.05 * (1. / VT - 1. / vt);
            let beta = ratio.powf(1.4);
            let law = Law {
                is: 3e-15 * exponent.exp(),
                bf: 200. * beta,
                br: 4. * beta,
                inv_ikf: 1. / 20e-3,
                ise: 2e-14 * (exponent / 1.6).exp() / beta,
                ne: 1.6,
                isc: 4e-13 * (exponent / 1.9).exp() / beta,
                nc: 1.9,
                vt,
                ..LAW
            };
            let params = "XTI=2.5 EG=1.05 XTB=1.4 IKF=20m ISE=2e-14 NE=1.6 ISC=4e-13 NC=1.9";
            for bias in [[0.6, -1.], [0.75, 0.5], [-1., 0.6]] {
                let actual = clamped(kind, sign, params, &format!(".TEMP {celsius}\n"), bias);
                let expected = law.currents(bias[0], bias[1]);
                for i in 0..2 {
                    let label = format!("{kind} {celsius} {bias:?} [{i}]");
                    close(&label, actual[i], expected[i], 1e-17, 1e-9);
                }
            }
        }
    }
}

#[test]
fn terminal_admittances_match_differences_of_currents_and_charge() {
    let (params, law) = cases()[6];
    let tf = 2e-9;
    for (kind, sign) in POLARITIES {
        for [u, v] in [[0.7, -2.], [0.8, 0.], [0.78, 0.72], [-0.3, 0.75]] {
            // Raise the emitter (then the collector) magnitude by one volt
            // of AC. This lowers u (then v) at a fixed base.
            for (e, c) in [(1., 0.), (0., 1.)] {
                let circuit = parse_netlist(&format!(
                    "Vb b 0 0\nVe e 0 DC {:e} AC {e}\nVc c 0 DC {:e} AC {c}\nQ1 c b e QX\n\
                     .MODEL QX {kind}({MODEL} {params} TF=2n)\n",
                    -sign * u,
                    -sign * v
                ))
                .unwrap();
                let point = &ACAnalysis::new(1e7, 1e7, 1).run(&circuit).unwrap()[0];
                let h = 1e-6;
                let [p, m] = [-h, h].map(|h| law.currents(u + e * h, v + c * h));
                let g = [0, 1].map(|i| (p[i] - m[i]) / (2. * h));
                let charge = if u > 0. {
                    let [p, m] = [-h, h].map(|h| law.charge(u + e * h, v + c * h));
                    tf * (p - m) / (2. * h)
                } else {
                    0.
                };
                // Rounding in each current divided by the 2 µV difference.
                let floor = law.currents(u, v).map(|i| 1e-15 + 1e-9 * i.abs());
                let current = |name| -point.branch_currents[name];
                let label = format!("{kind} {u} {v} {e}{c}");
                close(&label, current("vc").re, g[0] + c * GMIN, floor[0], 1e-7);
                close(&label, current("vb").re, g[1], floor[1], 1e-7);
                close(&label, current("ve").im / point.omega, -charge, 1e-24, 1e-7);
                close(&label, current("vc").im / point.omega, 0., 1e-24, 0.);
            }
        }
    }
}

#[test]
fn an_amplifier_uses_the_reduced_transconductance_and_leakage_noise() {
    let (params, law) = cases()[6];
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "V1 in 0 DC {} AC 1\nVcc rail 0 {}\nRs in b 1k\nRload rail out 100\nQ1 out b 0 QX\n\
             .MODEL QX {kind}({MODEL} {params})\n",
            sign * 0.8,
            sign * 5.
        ))
        .unwrap();
        circuit.set_temperature(27.).unwrap();
        let voltages = DCAnalysis::new().run(&circuit).unwrap();
        let [b, out] = ["b", "out"].map(|n| {
            let v = voltages[circuit.get_node_index(n).unwrap() - 1];
            sign * v
        });
        let at = |b: f64, out: f64| law.currents(b, b - out);
        let [ic, ib] = at(b, out);
        close("base", ib, (0.8 - b) / 1000., 2e-12, 1e-7);
        close("collector", ic, (5. - out) / 100., 1e-11, 1e-7);

        let h = 1e-6;
        let db = [0, 1].map(|i| (at(b + h, out)[i] - at(b - h, out)[i]) / (2. * h));
        let dc = [0, 1].map(|i| (at(b, out + h)[i] - at(b, out - h)[i]) / (2. * h));
        let (y11, y12) = (db[1] + 1e-3, dc[1]);
        let (y21, y22) = (db[0], dc[0] + 1e-2);
        let det = y11 * y22 - y12 * y21;
        let gain = -y21 * 1e-3 / det;
        let tf = TransferFunctionAnalysis::new()
            .run(&mut circuit, "V1", "out")
            .unwrap();
        close("gain", tf.gain, gain, 1e-9, 1e-6);

        // Shot noise uses the full base current with its leakage.
        let (from_base, from_collector) = (y21 / det, y11 / det);
        let kt4 = 4. * KB * 300.15;
        let density = from_base.powi(2) * (2. * Q * ib + kt4 * 1e-3)
            + from_collector.powi(2) * (2. * Q * ic + kt4 * 1e-2);
        let noise = NoiseAnalysis::new(1e3, 1e3, 1)
            .run_with_input(&circuit, "V1")
            .unwrap();
        close(
            "noise",
            noise[0].output.total_noise,
            density.sqrt(),
            0.,
            1e-6,
        );
    }
}

#[test]
fn transient_base_current_delivers_the_modulated_charge() {
    let law = Law {
        inv_ikf: 1. / 1e-3,
        inv_vaf: 1. / 30.,
        ..LAW
    };
    for (kind, sign) in POLARITIES {
        // A ramp from 0.6 to 0.8 V moves well past the 1 mA knee.
        let circuit = parse_netlist(&format!(
            "Vb b 0 PWL(0 {} 10n {} 110n {})\nVc c 0 {}\nQ1 c b 0 QX\n\
             Bq 0 q I=I(Vb)\nCq q 0 1p\n.MODEL QX {kind}({MODEL} IKF=1m VAF=30 TF=5n)\n",
            sign * 0.6,
            sign * 0.6,
            sign * 0.8,
            sign * 3.
        ));
        let circuit = circuit.unwrap();
        let q = circuit.get_node_index("q").unwrap() - 1;
        let result = spice_core::analysis::TransientAnalysis::new(120e-9, 0.1e-9)
            .run_window_with_startup(
                &circuit,
                0.,
                Some(0.1e-9),
                spice_core::analysis::TransientStartup::UseInitialConditions,
            )
            .unwrap();
        let at = |t: f64| {
            let i = result
                .time_points
                .iter()
                .position(|&x| x >= t - 1e-15)
                .unwrap();
            result.voltages[i][q]
        };
        // The capacitor integrates the supply current, minus Ib dt.
        let delivered = -sign * 1e-12 * (at(110e-9) - at(10e-9));
        let steps = 20_000;
        let conducted: f64 = (0..steps)
            .map(|i| {
                let u = 0.6 + 0.2 * (f64::from(i) + 0.5) / f64::from(steps);
                law.currents(u, u - 3.)[1] * 100e-9 / f64::from(steps)
            })
            .sum();
        let stored = 5e-9 * (law.charge(0.8, -2.2) - law.charge(0.6, -2.4));
        assert!(stored > 3. * conducted, "{stored:e} {conducted:e}");
        close(kind, delivered, stored + conducted, 0., 1e-4);
    }
}

/// Drop across a 1 ohm collector resistor at 0.8 V Vbe, from a strict import.
/// `.STEP` over x gives one value for each point.
fn collector_drops(params: &str, analysis: &str) -> spice_core::Result<Vec<f64>> {
    let deck = format!(
        "* Knee\nVb b 0 .8\nVc rail 0 2.8\nR1 rail c 1\nQ1 c b 0 QX\n.PARAM x=5m\n\
         .MODEL QX NPN({MODEL} {params})\n{analysis}\n.OP\n.END\n"
    );
    let mut session = SimulationSession::from_netlist_strict(&deck, "deck")?;
    let [rail, c] = ["rail", "c"].map(|n| session.circuit().get_node_index(n).unwrap() - 1);
    let rows = match session.run(AnalysisRequest::Infer)? {
        RunOutput::ParameterSweep { result, .. } => result.node_voltages,
        RunOutput::OperatingPoint { voltages, .. } => vec![voltages],
        _ => panic!("expected bias points"),
    };
    Ok(rows.iter().map(|row| row[rail] - row[c]).collect())
}

fn check_knee_steps(params: &str) {
    let stepped = collector_drops(params, ".STEP PARAM x LIST 1m 10m").unwrap();
    assert_eq!(stepped.len(), 2);
    for (actual, knee) in stepped.iter().zip(["1m", "10m"]) {
        let fixed = collector_drops(&format!("IKF={knee}"), "").unwrap()[0];
        close(params, *actual, fixed, 1e-11, 1e-9);
    }
    // The knee must reach the solver at each point: 8.6 mA and 24 mA.
    assert!(stepped[1] > 2. * stepped[0], "{stepped:?}");
}

#[test]
fn nested_calls_and_parameter_steps_use_the_same_model() {
    let flat = clamped("NPN", 1., "IKF=1m ISE=1e-14", "", [0.8, -2.]);
    // The knee is fixed in the model, or passed through both calls.
    for (outer, call, inner, knee) in [
        ("", "", "", "1m"),
        ("i=2m", "k={i/2}", "k=1", "{k}"),
        ("", "", "k=1m", "{k}"),
    ] {
        let deck = format!(
            "* Nested knee\nVb b 0 .8\nVc c 0 2.8\nX1 c b 0 outer\n.SUBCKT outer c b e {outer}\n\
             X2 c b e inner {call}\n.ENDS\n.SUBCKT inner c b e {inner}\nQ1 c b e QX\n\
             .MODEL QX NPN({MODEL} IKF={knee} ISE=1e-14)\n.ENDS\n.OP\n.END\n"
        );
        for session in [
            SimulationSession::from_netlist_strict(&deck, "deck"),
            SimulationSession::from_netlist(&deck),
        ] {
            let session = session.unwrap();
            let (_, state) = DCAnalysis::new()
                .operating_point_state(session.circuit())
                .unwrap();
            for (source, expected) in ["vc", "vb"].into_iter().zip(flat) {
                close(knee, -state.branch_currents[source], expected, 1e-11, 1e-9);
            }
        }
    }

    check_knee_steps("IKF={x}");
    let error = collector_drops("NE={x}", ".STEP PARAM x LIST 1m 10m").unwrap_err();
    assert!(error.to_string().contains("not used"), "{error}");
}

#[test]
fn the_last_knee_spelling_wins_and_can_be_swept() {
    let bias = |params: &str| clamped("NPN", 1., params, "", [0.8, -2.]);
    assert_eq!(bias("IKF=1m IK=100m"), bias("IKF=100m"));
    assert_eq!(bias("IK=100m IKF=1m"), bias("IKF=1m"));
    assert_eq!(bias("IKF=1m IK=0"), bias(""));

    check_knee_steps("IKF=2m IK={x}");
}

#[test]
fn a_base_forced_by_uic_settles_or_reports_an_error() {
    // C1 puts the whole source voltage on the base at the start.
    let run = |volts: f64, ikf: &str, series: &str, uic: &str| {
        let deck = format!(
            "* Forced base\nV1 a 0 {volts}\nVcc vcc 0 5\n{series}\nC1 s b 1n\nRb vcc b 47k\n\
             Rc vcc c 1k\nQ1 c b 0 QX\n.MODEL QX NPN(IS=18f BF=400 NE=1.35 ISE=50f IKF={ikf} \
             VAF=80 BR=35.5 ISC=172f NC=1.12 CJE=13p TF=640p CJC=4p TR=50.72n)\n.TRAN 10n 20u{uic}\n.END\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let bias = DCAnalysis::new().run(session.circuit()).unwrap();
        let [b, c] = ["b", "c"].map(|n| session.circuit().get_node_index(n).unwrap() - 1);
        let result = match session.run(AnalysisRequest::Infer) {
            Ok(RunOutput::Transient { result, .. }) => result,
            Ok(_) => panic!("expected a transient result"),
            Err(error) => return Err(error.to_string()),
        };
        let last = result.voltages.last().unwrap();
        for node in [b, c] {
            assert!(
                (last[node] - bias[node]).abs() < 1e-6,
                "{volts} V, {ikf}, {series}"
            );
        }
        Ok(())
    };
    for volts in [5., 12.] {
        for ikf in ["0.14", "0.01"] {
            // Rounding decides whether an ideal drive converges.
            if let Err(error) = run(volts, ikf, "Vs a s 0", " UIC") {
                assert!(error.contains("transient solve failed"), "{error}");
            }
            run(volts, ikf, "Rs a s 10", " UIC").unwrap();
            run(volts, ikf, "Vs a s 0", "").unwrap();
        }
    }
}

#[test]
fn emission_coefficients_without_leakage_have_no_effect() {
    let plain = clamped("NPN", 1., "", "", [0.8, -2.]);
    for params in ["NE=0 NC=0", "NE=-1", "ISC=0 NC=-1"] {
        assert_eq!(clamped("NPN", 1., params, "", [0.8, -2.]), plain);
    }
    let knee = |unused: &str| clamped("NPN", 1., &format!("IKF=5m {unused}"), "", [0.8, -2.]);
    assert_eq!(knee("NE=0 NC=0"), knee(""));
}

#[test]
fn unusable_values_are_refused_with_the_field_name() {
    for (params, expected) in [
        ("IKF=-1m", "BJT IKF must be finite and nonnegative"),
        ("IKR=-1m", "BJT IKR must be finite and nonnegative"),
        ("ISE=-1p", "BJT ISE or C2 must be finite and nonnegative"),
        ("C2=-5", "BJT ISE or C2 must be finite and nonnegative"),
        ("C4=-5", "BJT ISC or C4 must be finite and nonnegative"),
        ("ISC=-1p", "BJT ISC or C4 must be finite and nonnegative"),
        ("C2=5 NE=0", "BJT NE must be finite and positive"),
        ("ISE=1f NE=0", "BJT NE must be finite and positive"),
        ("ISC=1f NC=-1", "BJT NC must be finite and positive"),
        // Reverse bias would make the base charge complex.
        ("IKF=5e-15", "out of range"),
    ] {
        let deck = format!(
            "* Refused\nV1 c 0 1\nQ1 c c 0 QX\n.MODEL QX NPN({MODEL} {params})\n.OP\n.END\n"
        );
        for error in [
            parse_netlist(&deck).err().map(|e| e.to_string()),
            SimulationSession::from_netlist_strict(&deck, "deck")
                .err()
                .map(|e| e.to_string()),
        ] {
            let error = error.unwrap_or_default();
            assert!(error.contains(expected), "{params}: {error}");
        }
    }
}

#[test]
fn distortion_refuses_knee_currents_and_leakage() {
    for (params, supported) in [("", true), ("IKF=10m", false), ("ISE=1e-14", false)] {
        let deck = format!(
            "* Distortion\nV1 b 0 DC .65 AC 1m DISTOF1 1m\nVc rail 0 5\nR1 rail c 1k\n\
             Q1 c b 0 QX\n.MODEL QX NPN({MODEL} {params})\n.DISTO DEC 1 1k 1k\n.END\n"
        );
        let result = SimulationSession::from_netlist_strict(&deck, "deck")
            .unwrap()
            .run(AnalysisRequest::Infer);
        assert_eq!(result.is_ok(), supported, "{params}");
        if let Err(error) = result {
            let error = error.to_string();
            assert!(error.contains("'Q1' does not support BJT knee"), "{error}");
        }
    }
}
