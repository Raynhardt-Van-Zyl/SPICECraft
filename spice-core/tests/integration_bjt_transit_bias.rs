//! Forward transit time that depends on the current and the collector voltage
//! through ITF, XTF and VTF. NGSPICE.md has the comparisons with ngspice.
use spice_core::{
    analysis::{
        noise::{KB, Q},
        ACAnalysis, DCAnalysis, TransientAnalysis, TransientStartup,
    },
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::write_csv,
    parser::{netlist_warnings, parse_netlist},
    solver::IntegrationMethod,
};
use std::fmt::Write;

const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];
const VT: f64 = KB * 300.15 / Q;
const MODEL: &str = "IS=3e-15 BF=200 BR=4 TF=2n";

/// Independent form of the forward charge. Voltages are forward positive and
/// an infinite value stands for a parameter that is absent.
#[derive(Clone, Copy)]
struct Law {
    is: f64,
    vt: f64,
    xtf: f64,
    vtf: f64,
    itf: f64,
    vaf: f64,
    var: f64,
    ikf: f64,
    ikr: f64,
}

const LAW: Law = Law {
    is: 3e-15,
    vt: VT,
    xtf: 0.,
    vtf: f64::INFINITY,
    itf: 0.,
    vaf: f64::INFINITY,
    var: f64::INFINITY,
    ikf: f64::INFINITY,
    ikr: f64::INFINITY,
};

impl Law {
    fn charge(self, u: f64, v: f64) -> f64 {
        let forward = self.is * ((u / self.vt).exp() - 1.);
        if u <= 0. {
            return 2e-9 * forward;
        }
        let reverse = self.is * ((v / self.vt).exp() - 1.);
        let q1 = 1. / (1. - v / self.vaf - u / self.var);
        let q2 = forward / self.ikf + reverse / self.ikr;
        let qb = q1 / 2. * (1. + (1. + 4. * q2).sqrt());
        let share = forward / (forward + self.itf);
        let growth = 1. + self.xtf * share.powi(2) * (v / (1.44 * self.vtf)).exp();
        2e-9 * growth * forward / qb
    }

    /// Slopes in u and v from differences with a fourth-order error.
    fn slopes(self, u: f64, v: f64) -> [f64; 2] {
        let h = 2e-5;
        [(1., 0.), (0., 1.)].map(|(a, b)| {
            let q = |k: f64| self.charge(u + k * a * h, v + k * b * h);
            (8. * (q(1.) - q(-1.)) - (q(2.) - q(-2.))) / (12. * h)
        })
    }
}

fn cases() -> [(&'static str, Law); 6] {
    let all = Law {
        xtf: 5.,
        vtf: 2.,
        itf: 10e-3,
        ..LAW
    };
    [
        ("XTF=5 VTF=2 ITF=10m", all),
        ("XTF=5 VTF=2 ITF=0", Law { itf: 0., ..all }),
        (
            "XTF=5 ITF=10m VTF=0",
            Law {
                vtf: f64::INFINITY,
                ..all
            },
        ),
        (
            "XTF=5",
            Law {
                vtf: f64::INFINITY,
                itf: 0.,
                ..all
            },
        ),
        (
            "XTF=5 VTF=2 ITF=10m VAF=30 VAR=12",
            Law {
                vaf: 30.,
                var: 12.,
                ..all
            },
        ),
        (
            "XTF=5 VTF=2 ITF=10m VAF=30 VAR=12 IKF=20m IKR=5m",
            Law {
                vaf: 30.,
                var: 12.,
                ikf: 20e-3,
                ikr: 5e-3,
                ..all
            },
        ),
    ]
}

#[track_caller]
fn close(label: &str, actual: f64, expected: f64, floor: f64, rel: f64) {
    assert!(
        (actual - expected).abs() <= floor + rel * expected.abs(),
        "{label}: {actual:e} vs {expected:e}"
    );
}

/// Slopes of the base-emitter charge from the imaginary terminal currents.
/// One volt of AC at the emitter lowers u, at the collector it lowers v.
fn measured_slopes(deck: impl Fn([f64; 2]) -> String, label: &str) -> [f64; 2] {
    [[1., 0.], [0., 1.]].map(|drive| {
        let circuit = parse_netlist(&deck(drive)).unwrap();
        let point = &ACAnalysis::new(1e8, 1e8, 1).run(&circuit).unwrap()[0];
        let [b, c, e] = ["vb", "vc", "ve"].map(|name| point.branch_currents[name].im / point.omega);
        // The charge moves between base and emitter only.
        close(label, c, 0., 1e-22, 0.);
        close(label, b, -e, 1e-22, 1e-12);
        -e
    })
}

fn clamped(
    (kind, sign): (&str, f64),
    params: &str,
    [u, v]: [f64; 2],
    [ac_e, ac_c]: [f64; 2],
    extra: &str,
) -> String {
    format!(
        "Vb b 0 0\nVe e 0 DC {:e} AC {ac_e}\nVc c 0 DC {:e} AC {ac_c}\nQ1 c b e QX\n\
         .MODEL QX {kind}({MODEL} {params})\n{extra}",
        -sign * u,
        -sign * v
    )
}

#[test]
fn both_charge_slopes_match_differences_of_the_charge() {
    // Enough nodes for the compiled AC plan.
    let mut padding = String::new();
    for i in 0..100 {
        writeln!(padding, "R{i} n{i} 0 1k").unwrap();
    }
    for (kind, sign) in POLARITIES {
        for (params, law) in cases() {
            for [u, v] in [
                [0.6, -3.],
                [0.75, -1.],
                [0.8, 0.],
                [0.78, 0.72],
                [-0.3, 0.7],
            ] {
                let label = format!("{kind} {params} [{u}, {v}]");
                let expected = law.slopes(u, v);
                for extra in ["", &padding] {
                    if !extra.is_empty() && ![0.75, 0.78].contains(&u) {
                        continue;
                    }
                    let deck = |ac| clamped((kind, sign), params, [u, v], ac, extra);
                    let actual = measured_slopes(deck, &label);
                    for (actual, expected) in actual.into_iter().zip(expected) {
                        close(&label, actual, expected, 1e-23, 1e-7);
                    }
                }
            }
        }
    }
}

#[test]
fn the_reverse_charge_keeps_a_constant_transit_time() {
    let (params, law) = cases()[0];
    let params = params.to_owned() + " TR=5n";
    for (kind, sign) in POLARITIES {
        for [u, v] in [[0.78, 0.72], [0.8, 0.75], [-0.3, 0.7]] {
            let deck = clamped((kind, sign), &params, [u, v], [0., 1.], "");
            let circuit = parse_netlist(&deck).unwrap();
            let point = &ACAnalysis::new(1e8, 1e8, 1).run(&circuit).unwrap()[0];
            let [c, e] = ["vc", "ve"].map(|name| -point.branch_currents[name].im / point.omega);
            let label = format!("{kind} [{u}, {v}]");
            let reverse = 5e-9 * law.is * (v / VT).exp() / VT;
            close(&label, c, reverse, 0., 1e-9);
            close(&label, e, law.slopes(u, v)[1], 1e-23, 1e-7);
        }
    }
}

#[test]
fn only_the_saturation_current_carries_the_temperature() {
    let (params, law) = cases()[0];
    for (celsius, u) in [(-40., 0.9), (125., 0.6)] {
        let kelvin: f64 = celsius + 273.15;
        let vt = KB * kelvin / Q;
        let ratio = kelvin / 300.15;
        let is = law.is * ratio.powi(3) * (1.11 / VT - 1.11 / vt).exp();
        let law = Law { is, vt, ..law };
        let extra = format!(".TEMP {celsius}\n");
        let deck = clamped(("NPN", 1.), params, [u, -1.], [1., 0.], &extra);
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let point = &ACAnalysis::new(1e8, 1e8, 1).run(session.circuit()).unwrap()[0];
        let slope = -point.branch_currents["ve"].im / point.omega;
        close(&extra, slope, law.slopes(u, -1.)[0], 0., 1e-6);
    }
}

#[test]
fn every_integration_method_conserves_the_charge_over_a_cycle() {
    let (params, law) = cases()[5];
    // With these gains only the charge takes base current.
    let params = params.to_owned() + " BF=1e12 BR=1e12";
    let points = [
        [0.6, -2.4],
        [0.78, -2.22],
        [0.78, 0.68],
        [0.7, 0.6],
        [0.6, -2.4],
    ];
    let wave = |f: fn([f64; 2]) -> f64, sign: f64| {
        let mut pwl = format!("0 {}", sign * f(points[0]));
        for (i, &point) in points.iter().enumerate() {
            write!(pwl, " {}n {}", 10 * i + 5, sign * f(point)).unwrap();
        }
        pwl
    };
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "Vb b 0 PWL({})\nVc c 0 PWL({})\nQ1 c b 0 QX\nBq 0 q I=I(Vb)\nCq q 0 1p\n\
             .MODEL QX {kind}({MODEL} {params})\n",
            wave(|[u, _]| u, sign),
            wave(|[u, v]| u - v, sign)
        ))
        .unwrap();
        let q = circuit.get_node_index("q").unwrap() - 1;
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            // The balance is exact at any step size. Do not let the error
            // estimate shorten the steps.
            let mut analysis = TransientAnalysis::new(50e-9, 0.5e-9).with_method(method);
            analysis.timestep_controller.reltol = 100.;
            let result = analysis
                .run_window_with_startup(
                    &circuit,
                    0.,
                    Some(0.5e-9),
                    TransientStartup::OperatingPoint,
                )
                .unwrap();
            let delivered = |ns: f64| {
                let times = &result.time_points;
                let i = times.iter().position(|&t| t >= ns * 1e-9 - 1e-15).unwrap();
                close("time", times[i], ns * 1e-9, 1e-15, 0.);
                -sign * 1e-12 * (result.voltages[i][q] - result.voltages[0][q])
            };
            let peak = law.charge(0.78, 0.68);
            for (i, [u, v]) in points.into_iter().enumerate() {
                let stored = law.charge(u, v) - law.charge(0.6, -2.4);
                let label = format!("{kind} {method:?} [{u}, {v}]");
                close(
                    &label,
                    delivered(10. * i as f64 + 5.),
                    stored,
                    1e-6 * peak,
                    0.,
                );
            }
            // The voltage of the collector alone moves much of the charge.
            assert!((peak / law.charge(0.78, -2.22) - 1.).abs() > 0.2);
        }
    }
}

/// Poles from the eliminated equations of a stage with 1 kΩ at the base
/// and 100 Ω at the collector. The one charge gives one pole.
#[test]
fn the_pole_contains_the_feedback_from_the_collector() {
    let (params, law) = cases()[0];
    for (kind, sign) in POLARITIES {
        let deck = format!(
            "* Pole\nV1 in 0 DC {} AC 1\nR1 in b 1k\nVcc cc 0 {}\nR2 cc c 100\nQ1 c b 0 QX\n\
             .MODEL QX {kind}({MODEL} {params})\n.PZ in 0 c 0 VOL PZ\n.END\n",
            sign * 0.95,
            sign * 5.
        );
        let mut session = SimulationSession::from_netlist_strict(&deck, "deck").unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        let at = |name| sign * voltages[session.circuit().get_node_index(name).unwrap() - 1];
        let (u, v) = (at("b"), at("b") - at("c"));
        let RunOutput::PoleZero { result } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected poles");
        };
        let gm = law.is * (u / VT).exp() / VT;
        let [cu, cv] = law.slopes(u, v);
        // (1/R1 + gm/BF) vb + s (Cu + Cv) vb − s Cv vc = 0 with vc = −gm R2 vb.
        let pole = -(1e-3 + gm / 200.) / (cu + cv + gm * 100. * cv);
        assert!(gm * 100. * cv > 0.3 * cu, "{gm} {cu:e} {cv:e}");
        assert_eq!(result.pole_real.len(), 1);
        close(kind, result.pole_real[0], pole, 0., 1e-6);
        assert_eq!(result.pole_imag[0], 0.);
    }
}

fn csv(deck: &str) -> String {
    let session = SimulationSession::from_netlist_strict(deck, "deck");
    let mut session = session.unwrap_or_else(|error| panic!("{error} in {deck}"));
    let result = session.run(AnalysisRequest::Infer).unwrap();
    let mut bytes = Vec::new();
    write_csv(&mut bytes, &result).unwrap();
    String::from_utf8(bytes).unwrap()
}

const STAGE: &str = "* Stage\nVin in 0 DC .8 AC 1 PULSE(.2 2 1n 1n 1n 20n)\nRs in b 1k\n\
    Vcc rail 0 5\nRl rail c 100\n";
const ANALYSES: [&str; 5] = [
    ".AC DEC 2 1meg 1g",
    ".TRAN .2n 60n",
    ".NOISE V(c) Vin DEC 1 1meg 1g",
    ".PZ in 0 c 0 VOL PZ",
    ".OP",
];

#[test]
fn a_parameter_without_a_partner_leaves_every_result_bit_identical() {
    for analysis in ANALYSES {
        let run = |params: &str| {
            csv(&format!(
                "{STAGE}Q1 c b 0 QX\n.MODEL QX NPN(IS=3e-15 BF=200 {params})\n{analysis}\n.END\n"
            ))
        };
        let plain = run("TF=2n CJC=1p");
        for unused in ["XTF=0 ITF=1m VTF=1", "ITF=1m VTF=1", "PTF=0 NF=1 XTF=0"] {
            assert_eq!(run(&format!("TF=2n CJC=1p {unused}")), plain, "{analysis}");
        }
        assert_eq!(run("CJC=1p XTF=5 ITF=1m VTF=1"), run("CJC=1p"));
        let changed = run("TF=2n CJC=1p XTF=5 ITF=1m VTF=1") != plain;
        assert_eq!(changed, analysis != ".OP", "{analysis}");
    }
}

#[test]
fn flat_and_nested_circuits_agree_in_every_analysis() {
    let card = "IS=3e-15 BF=200 TF=2n RB=10 IKF=50m";
    for analysis in ANALYSES {
        let flat = csv(&format!(
            "{STAGE}Q1 c b 0 QX\n.MODEL QX NPN({card} XTF=5 ITF=10m VTF=2)\n{analysis}\n.END\n"
        ));
        let nested = csv(&format!(
            "{STAGE}X1 c b 0 outer i=5m\n.SUBCKT outer c b e i=1\nX2 c b e inner i={{2*i}}\n.ENDS\n\
             .SUBCKT inner c b e i=1 x=5\nQ1 c b e QX\n\
             .MODEL QX NPN({card} XTF={{x}} ITF={{i}} VTF=2)\n.ENDS\n{analysis}\n.END\n"
        ));
        assert_eq!(flat, nested, "{analysis}");
    }
}

/// Parameter steps run operating points, where the charge has no effect.
#[test]
fn parameter_steps_take_the_fields_that_reach_the_charge() {
    let run = |params: &str| {
        let deck = format!(
            "* Steps\nVb b 0 .8\nQ1 b b 0 QX\n.PARAM x=1\n.MODEL QX NPN({params})\n\
             .STEP PARAM x LIST 1 4\n.OP\n.END\n"
        );
        let mut session = SimulationSession::from_netlist_strict(&deck, "deck").unwrap();
        session.run(AnalysisRequest::Infer).err()
    };
    for used in [
        "TF=2n XTF={x}",
        "TF=2n XTF=5 ITF={x}",
        "TF=2n XTF=5 VTF={x}",
    ] {
        assert!(run(used).is_none(), "{used}: {:?}", run(used));
    }
    for unused in ["XTF={x}", "TF=2n ITF={x}", "TF=2n VTF={x}", "XTF=1 VTF={x}"] {
        let error = run(unused).unwrap().to_string();
        assert!(error.contains("not used"), "{error}");
    }
}

fn refusals(params: &str, rest: &str) -> [Option<String>; 2] {
    let deck = format!("* Refused\nV1 c 0 1\nQ1 c c 0 QX\n.MODEL QX NPN({params})\n{rest}\n.END\n");
    [
        SimulationSession::from_netlist(&deck).err(),
        SimulationSession::from_netlist_strict(&deck, "deck").err(),
    ]
    .map(|error| error.map(|error| error.to_string()))
}

#[test]
fn negative_and_unusable_values_are_refused_with_the_field_name() {
    for (params, expected) in [
        ("TF=1n XTF=-1", "BJT XTF must be finite and nonnegative"),
        ("TF=1n ITF=-1m", "BJT ITF must be finite and nonnegative"),
        ("VTF=-2", "BJT VTF must be finite and nonnegative"),
        ("XTF=1 VTF=1e-310", "BJT VTF must be zero or at least"),
        ("TF=1n XTF=1 VTF=1e-307", "BJT VTF must be zero or at least"),
    ] {
        for error in refusals(params, ".OP") {
            let error = error.unwrap_or_default();
            assert!(error.contains(expected), "{params}: {error}");
        }
    }
    assert_eq!(refusals("TF=1n XTF=1 ITF=1m VTF=0", ".OP"), [None, None]);
}

#[test]
fn a_tiny_voltage_scale_keeps_every_result_finite() {
    for vtf in ["1m", "1u", "1e-100"] {
        for analysis in [".AC DEC 1 1k 1g", ".NOISE V(c) Vin DEC 1 1k 1g"] {
            // 4 mA of base current saturates the transistor.
            let text = csv(&format!(
                "{}Q1 c b 0 QX\n.MODEL QX NPN({MODEL} XTF=5 ITF=10m VTF={vtf})\n{analysis}\n.END\n",
                STAGE.replace("DC .8", "DC 5")
            ));
            assert!(!text.contains("NaN") && !text.contains("inf"), "{text}");
        }
    }
}

#[test]
fn distortion_refuses_a_transit_time_that_depends_on_the_bias() {
    for (params, supported) in [
        ("TF=1n XTF=1 RB=10", false),
        ("TF=1n XTF=1 IKF=1", false),
        ("TF=1n XTF=0 ITF=1 VTF=1", true),
        ("TF=0 XTF=1", true),
    ] {
        let deck = format!(
            "* Distortion\nV1 b 0 DC .65 AC 1m DISTOF1 1m\nVc rail 0 5\nR1 rail c 1k\n\
             Q1 c b 0 QX\n.MODEL QX NPN({params})\n.DISTO DEC 1 1k 1k\n.END\n"
        );
        let result = SimulationSession::from_netlist_strict(&deck, "deck")
            .unwrap()
            .run(AnalysisRequest::Infer);
        assert_eq!(result.is_ok(), supported, "{params}");
        if let Err(error) = result {
            let part = if params.contains("IKF") {
                "knee"
            } else {
                "(XTF)"
            };
            let error = error.to_string();
            assert!(
                error.contains("'Q1' does not support") && error.contains(part),
                "{error}"
            );
        }
    }
}

/// Values that change with every parameter of a card.
fn fingerprint(circuit: &Circuit) -> Vec<f64> {
    let (voltages, state) = DCAnalysis::new().operating_point_state(circuit).unwrap();
    let point = &ACAnalysis::new(1e8, 1e8, 1).run(circuit).unwrap()[0];
    let mut values: Vec<_> = voltages.iter().copied().collect();
    values.extend(["vb", "vc"].map(|name| state.branch_currents[name]));
    values.extend(["vb", "vc"].map(|name| point.branch_currents[name].im));
    values
}

/// The cards as the data sheets print them, with every field.
#[test]
fn data_sheet_cards_run_unchanged_in_both_import_modes() {
    let cards = [
        ("Q2N3904", include_str!("common/2n3904.cir"), 1.),
        ("Q2N3906", include_str!("common/2n3906.cir"), -1.),
    ];
    let run = |name, card: &str, sign: f64| {
        let deck = format!(
            "* Data sheet\nVb b 0 DC {} AC 1\nVc c 0 {}\nQ1 c b 0 {name}\n{card}.OP\n.END\n",
            sign * 0.75,
            sign * 5.
        );
        let [compatible, strict] = [
            SimulationSession::from_netlist(&deck).unwrap(),
            SimulationSession::from_netlist_strict(&deck, "deck").unwrap(),
        ];
        assert!(netlist_warnings(&deck, "deck").is_empty());
        let result = fingerprint(strict.circuit());
        assert_eq!(fingerprint(compatible.circuit()), result, "{name}");
        result
    };
    for (name, card, sign) in cards {
        let printed = run(name, card, sign);
        // Each of these fields takes part.
        let fields = if sign > 0. {
            &["Ise=6.734", "Itf=.4", "Vtf=4", "Xtf=2", "Rc=1", "Rb=10"][..]
        } else {
            &["Itf=.4", "Vtf=4", "Xtf=6", "Rc=2.5", "Rb=10"][..]
        };
        for field in fields {
            assert_eq!(card.matches(field).count(), 1, "{field}");
            assert_ne!(
                run(name, &card.replace(field, ""), sign),
                printed,
                "{field}"
            );
        }
    }
    // The leakage without a unit is a factor of Is.
    let (name, card, sign) = cards[0];
    let amperes = card.replace("Ise=6.734", &format!("Ise={:e}", 6.734 * 6.734e-15));
    for (actual, expected) in run(name, card, sign)
        .into_iter()
        .zip(run(name, &amperes, sign))
    {
        close(name, actual, expected, 0., 1e-9);
    }
}

#[test]
fn the_last_of_two_names_wins_in_both_import_modes() {
    for (first, second) in [
        ("VAF=20", "VA=60"),
        ("VAR=5", "VB=20"),
        ("IKF=1m", "IK=10m"),
        ("VJE=.6", "PE=.9"),
        ("VJC=.6", "PC=.9"),
        ("MJE=.2", "ME=.5"),
        ("MJC=.2", "MC=.5"),
        ("ISE=1e-13", "C2=0"),
        ("ISE=0", "C2=500"),
        ("ISC=1e-13", "C4=0"),
        ("ISC=0", "C4=500"),
    ] {
        let run = |params: &str| {
            let deck = format!(
                "* Names\nVb b 0 DC .75 AC 1\nVc c 0 .1\nQ1 c b 0 QX\n\
                 .MODEL QX NPN({MODEL} CJE=5p CJC=5p {params})\n.OP\n.END\n"
            );
            let [compatible, strict] = [
                SimulationSession::from_netlist(&deck).unwrap(),
                SimulationSession::from_netlist_strict(&deck, "deck").unwrap(),
            ]
            .map(|session| fingerprint(session.circuit()));
            assert_eq!(compatible, strict, "{params}");
            compatible
        };
        let [only_first, only_second] = [first, second].map(run);
        assert_ne!(only_first, only_second);
        assert_eq!(run(&format!("{first} {second}")), only_second, "{first}");
        assert_eq!(run(&format!("{second} {first}")), only_first, "{first}");
        // The case of a name does not matter.
        let lower = second.to_lowercase();
        assert_eq!(run(&format!("{first} {lower}")), only_second, "{first}");
    }
}
