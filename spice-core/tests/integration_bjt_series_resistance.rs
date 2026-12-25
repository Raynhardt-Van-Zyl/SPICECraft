use num_complex::Complex64 as C;
use spice_core::{
    analysis::{
        noise::{KB, Q},
        ACAnalysis, DCAnalysis, DistoResult, NoiseAnalysis, NoiseType, TransientAnalysis,
        TransientStartup,
    },
    circuit::{elements::ElementState, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::write_csv,
    netlist::assemble_document,
    parser::{parse_netlist, parse_netlist_document},
    solver::{MNAMatrix, MNAMatrixComplex},
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{collections::HashMap, ops::ControlFlow::Continue};

const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];
const VT: f64 = KB * 300.15 / Q;
const GMIN: f64 = 1e-12;

/// The static equations of a card with base charge and leakage. Voltages
/// and currents are forward positive, at the junctions.
#[derive(Clone, Copy)]
struct Law {
    params: &'static str,
    inv_vaf: f64,
    inv_ikf: f64,
    ise: f64,
}

const PLAIN: Law = Law {
    params: "IS=3e-15 BF=200 BR=4",
    inv_vaf: 0.,
    inv_ikf: 0.,
    ise: 0.,
};
const FULL: Law = Law {
    params: "IS=3e-15 BF=200 BR=4 VAF=30 IKF=20m ISE=2e-14 NE=1.6",
    inv_vaf: 1. / 30.,
    inv_ikf: 1. / 20e-3,
    ise: 2e-14,
};

impl Law {
    /// Transport current without the base charge, qb, Ic and Ib.
    fn solve(self, u: f64, v: f64) -> [f64; 4] {
        let current = |is: f64, n: f64, v: f64| is * (v / (n * VT)).exp_m1();
        let [forward, reverse] = [u, v].map(|v| current(3e-15, 1., v));
        let injection = (1. + 4. * forward * self.inv_ikf).sqrt();
        let qb = (1. + injection) / 2. / (1. - v * self.inv_vaf);
        let ic = (forward - reverse) / qb - reverse / 4.;
        let ib = forward / 200. + current(self.ise, 1.6, u) + reverse / 4.;
        [forward, qb, ic, ib]
    }

    fn currents(self, u: f64, v: f64) -> [f64; 2] {
        let [_, _, ic, ib] = self.solve(u, v);
        [ic, ib]
    }
}

#[track_caller]
fn close(label: &str, actual: f64, expected: f64, floor: f64, rel: f64) {
    assert!(
        (actual - expected).abs() <= floor + rel * expected.abs(),
        "{label}: {actual:e} vs {expected:e}"
    );
}

/// Collector and base currents, forward positive, with ideal sources at the
/// three terminals and the solver's 1 pS shunts removed.
fn clamped(kind: &str, sign: f64, model: &str, [u, v]: [f64; 2]) -> [f64; 2] {
    let circuit = parse_netlist(&format!(
        "Vb b 0 0\nVe e 0 {:e}\nVc c 0 {:e}\nQ1 c b e QX\n.MODEL QX {kind}({model})\n",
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

#[test]
fn terminal_currents_satisfy_the_junction_equations_behind_the_resistances() {
    for (kind, sign) in POLARITIES {
        for law in [PLAIN, FULL] {
            for [rb, rc, re] in [
                [1000., 0., 0.],
                [0., 20., 0.],
                [0., 0., 5.],
                [1000., 20., 5.],
                [1e-3, 1e-4, 1e-5],
            ] {
                let model = format!("{} RB={rb:e} RC={rc:e} RE={re:e}", law.params);
                for [u, v] in [[0.5, -2.], [0.9, -2.], [0.9, 0.85], [-2., 0.9], [-1., -1.]] {
                    let [ic, ib] = clamped(kind, sign, &model, [u, v]);
                    // The three drops give the only pair of junction
                    // voltages that is consistent with these currents.
                    let inside = [u - rb * ib - re * (ic + ib), v - rb * ib + rc * ic];
                    let expected = law.currents(inside[0], inside[1]);
                    let label = format!("{kind} {model} [{u}, {v}]");
                    // A double resolves 2 V times 1e5 S to a few 10 pA.
                    let floor = if re == 1e-5 { 1e-10 } else { 1e-14 };
                    close(&label, ic, expected[0], floor, 1e-6);
                    close(&label, ib, expected[1], 1e-14, 1e-6);
                }
            }
        }
    }
}

#[test]
fn resistances_too_small_to_resolve_count_as_zero() {
    let bias = |r: &str| {
        let model = format!("{} RB={r} RC={r} RE={r}", FULL.params);
        clamped("NPN", 1., &model, [0.8, -2.])
    };
    for r in ["9e-7", "1e-12", "1e-300"] {
        assert_eq!(bias(r), bias("0"), "{r}");
    }
    // The first value that counts moves 24 mA by 1 ppm at most.
    for (small, zero) in bias("1e-6").into_iter().zip(bias("0")) {
        assert_ne!(small, zero);
        close("1 µΩ", small, zero, 5e-9, 1e-6);
    }
}

#[test]
fn very_large_resistances_leave_a_defined_bias() {
    // Almost the whole drive is across RB. The transistor still multiplies.
    for rb in [1e9, 1e12, 1e15, 1e300] {
        let [ic, ib] = clamped("NPN", 1., &format!("{} RB={rb:e}", PLAIN.params), [5., -5.]);
        // The reverse junction saturates and takes IS/BR out of the base.
        let forward = 200. * (ib + 3e-15 / 4.);
        let junction = VT * (forward / 3e-15).ln_1p();
        close("base", ib, (5. - junction) / rb, 1e-20, 1e-6);
        close("collector", ic, forward + 1.25 * 3e-15, 1e-14, 1e-6);
    }
    // An open collector lets the reverse junction carry the base current.
    let model = format!("{} RC=1e12", PLAIN.params);
    let [ic, ib] = clamped("NPN", 1., &model, [0.7, -4.3]);
    assert!((0. ..=5.1e-12).contains(&ic), "{ic:e}");
    assert!(ib > 0. && ib.is_finite());
    let model = format!("{} RE=1e12", PLAIN.params);
    let [ic, ib] = clamped("NPN", 1., &model, [5., -5.]);
    close("emitter", ic + ib, 4.8e-12, 0., 0.05);
}

/// The transistor with its own resistances, and the same circuit with the
/// resistors outside. The terminals may be tied to each other.
fn pair(kind: &str, card: &str, [c, b, e]: [&str; 3], rest: &str) -> [String; 2] {
    [
        format!(
            "* Inside\nQ1 {c} {b} {e} QX\n.MODEL QX {kind}({card} RB=200 RC=20 RE=5)\n{rest}\n.END\n"
        ),
        format!(
            "* Outside\nQ1 ci bi ei QX\nRBX {b} bi 200\nRCX {c} ci 20\nREX {e} ei 5\n\
             .MODEL QX {kind}({card})\n{rest}\n.END\n"
        ),
    ]
}

fn csv(deck: &str) -> Result<Vec<Vec<String>>, String> {
    let mut session = SimulationSession::from_netlist_strict(deck, "deck")
        .map_err(|error| format!("{error} in {deck}"))?;
    let result = session
        .run(AnalysisRequest::Infer)
        .map_err(|error| format!("{error} in {deck}"))?;
    let mut bytes = Vec::new();
    write_csv(&mut bytes, &result).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    // A comma inside a quoted header has a space behind it.
    let split = |line: &str| line.split(',').map(str::to_owned).collect();
    Ok(text.replace(", ", " ").lines().map(split).collect())
}

/// Every value of the first deck must be in the second one. The three extra
/// public nodes add a 1 pS shunt each, which moves a bias by a few tens of
/// nanovolts and the small-signal results by less than 1 ppm.
fn compare(decks: &[String; 2]) {
    let [inside, outside] = [&decks[0], &decks[1]].map(|deck| csv(deck).unwrap());
    let columns: Vec<_> = inside[0]
        .iter()
        .map(|name| {
            let column = outside[0].iter().position(|other| other == name);
            column.unwrap_or_else(|| panic!("no {name} for {}", decks[0]))
        })
        .collect();
    // The outside form lists the sensitivity to its own resistors as well.
    let sensitivity = inside[0][0] == "Element";
    let mut rows = outside[1..]
        .iter()
        .filter(|row| !sensitivity || !["RBX", "RCX", "REX"].contains(&row[0].as_str()));
    assert!(inside.len() > 1);
    for row in &inside[1..] {
        let other = rows.next().unwrap();
        for ((name, value), &column) in inside[0].iter().zip(row).zip(&columns) {
            let expected = &other[column];
            let (Ok(value), Ok(expected)) = (value.parse::<f64>(), expected.parse::<f64>()) else {
                assert_eq!(value, expected);
                continue;
            };
            if value == expected {
                continue;
            }
            if name.contains("_phase") {
                let turn = (value - expected).rem_euclid(360.);
                assert!(turn.min(360. - turn) < 1e-4, "{name} in {}", decks[0]);
            } else {
                // Rounding of the bias in its last digit moves these zeros by up to
                // 13 ppm, with either form. It differs between platforms.
                let relative = if row[0] == "zero" { 5e-5 } else { 1e-6 };
                close(
                    &format!("{name} in {}", decks[0]),
                    value,
                    expected,
                    2e-7,
                    relative,
                );
            }
        }
    }
    assert!(rows.next().is_none());
}

const CHARGE: &str = "IS=5f BF=150 BR=20 VAF=40 VAR=15 CJE=4p CJC=3p TF=1n TR=5n";
const KNEE: &str = "IS=5f BF=150 BR=20 VAF=40 IKF=3m ISE=30f NE=1.7 CJE=4p CJC=3p TF=1n TR=5n";

#[test]
fn every_analysis_agrees_with_resistors_outside_the_transistor() {
    for (kind, s) in [("NPN", ""), ("PNP", "-")] {
        for card in [CHARGE, KNEE] {
            for analysis in [
                ".OP".to_owned(),
                ".TEMP 85\n.OP".to_owned(),
                ".TF V(c) Vin".to_owned(),
                ".TF I(Vcc) Vin".to_owned(),
                ".SENS V(c)".to_owned(),
                ".SENS I(Vcc)".to_owned(),
                ".PZ in 0 c 0 VOL PZ".to_owned(),
                ".AC DEC 2 1 10G".to_owned(),
                ".NOISE V(c) Vin DEC 2 1 10G".to_owned(),
                format!(".DC Vin {s}0.5 {s}1 {s}0.05"),
                format!(".DC Vin {s}0.6 {s}0.9 {s}0.1 Vcc {s}1 {s}5 {s}2"),
                ".STEP TEMP LIST -40 27 125\n.OP".to_owned(),
            ] {
                let rest = format!(
                    "Vin in 0 {s}0.75 AC 1\nRS in b 1k\nVcc cc 0 {s}5\nRL cc c 1k\n{analysis}"
                );
                compare(&pair(kind, card, ["c", "b", "0"], &rest));
            }
        }
    }
}

fn distortion(deck: &str, reference: &str) -> Result<Vec<DistoResult>, String> {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let mut request = AnalysisRequest::infer_from_specs(session.analyses());
    let AnalysisRequest::DistortionSweep(sweep) = &mut request else {
        panic!("expected distortion sweep")
    };
    sweep.reference_signal = Some(reference.into());
    match session.run(request) {
        Ok(RunOutput::Distortion { results, .. }) => Ok(results),
        Ok(_) => panic!("expected distortion"),
        Err(error) => Err(error.to_string()),
    }
}

#[test]
fn distortion_agrees_with_resistors_outside_the_transistor() {
    for (kind, s) in [("NPN", ""), ("PNP", "-")] {
        for (pins, load) in [
            (["c", "b", "0"], format!("RL c cc 1k\nVcc cc 0 {s}5\n")),
            // A diode connection joins two pins, but no private nodes.
            (["b", "b", "0"], String::new()),
        ] {
            let rest =
                format!("{load}RS b in 1k\nVin in 0 {s}0.75 DISTOF1 1m\n.DISTO DEC 1 1k 100MEG");
            let [inside, outside] =
                pair(kind, CHARGE, pins, &rest).map(|deck| distortion(&deck, pins[0]).unwrap());
            assert_eq!(inside.len(), 6);
            for (inside, outside) in inside.iter().zip(&outside) {
                for (a, b) in [
                    (
                        inside.second_harmonic_amplitude,
                        outside.second_harmonic_amplitude,
                    ),
                    (
                        inside.third_harmonic_amplitude,
                        outside.third_harmonic_amplitude,
                    ),
                ] {
                    assert!(b > 0.);
                    close(&format!("{kind} {pins:?}"), a, b, 0., 1e-5);
                }
            }
        }
    }
    let rest = "RL c 0 1k\nVin b 0 0.75 DISTOF1 1m\n.DISTO DEC 1 1k 1k";
    let error = csv(&pair("NPN", KNEE, ["c", "b", "0"], rest)[0]).unwrap_err();
    assert!(error.contains("knee currents or leakage"), "{error}");
}

#[test]
fn a_resistance_separates_the_junctions_of_a_diode_connected_transistor() {
    // At zero bias the transit charge law changes its form. VAF makes the
    // charge depend on Vbc, except where a wire keeps Vbc at zero. Any
    // resistance at the joined pins lets Vbc follow the signal.
    let run = |q: &str| {
        let deck = format!("Vin a 0 0 DISTOF1 1m\n{q}\n.DISTO DEC 1 1k 1k\n");
        distortion(&deck, "a")
    };
    let card = "IS=1e-15 BF=100 VAF=20 TF=1n";
    run(&format!("Q1 a a 0 Q\n.MODEL Q NPN({card})")).unwrap();
    for deck in [
        format!("Q1 a a 0 Q\n.MODEL Q NPN({card} RC=10)"),
        format!("Q1 a a 0 Q\n.MODEL Q NPN({card} RB=10)"),
        format!("Q1 c a 0 Q\nR1 a c 10\n.MODEL Q NPN({card})"),
    ] {
        let error = run(&deck).unwrap_err();
        assert!(error.contains("VBE = 0"), "{error} in {deck}");
    }
}

#[test]
fn damped_newton_trials_move_the_private_nodes_with_the_public_ones() {
    // The switch loads the collector when the input crosses -1 V. The next
    // steps converge only if the average of two trials is the same mixture
    // of public and private voltages.
    let card = "IS=83.79f BF=185.4 BR=9.317 CJE=1.159p CJC=4.656p TF=113.2p TR=5.432n \
        IKF=76.37m ISE=9.832f NE=1.768 XTB=1.5";
    let rest = "Vcc cc 0 -6.49\nVin in 0 PULSE(0 -2 5n 1n 1n 40n 100n)\nRS in b 2k\n\
        RL cc c 1k\nS1 c z in 0 SM\nRZ z 0 1k\n.MODEL SM SW(VT=-1 RON=1 ROFF=1MEG)\n\
        .TRAN 0.1n 200n";
    compare(&[
        format!("* Inside\nQ1 c b 0 QA\n.MODEL QA PNP({card} RB=2349 RC=51.63 RE=4.432)\n{rest}\n.END\n"),
        format!(
            "* Outside\nQ1 ci bi ei QA\nRBX b bi 2349\nRCX c ci 51.63\nREX 0 ei 4.432\n\
             .MODEL QA PNP({card})\n{rest}\n.END\n"
        ),
    ]);
}

#[test]
fn a_bias_with_a_mosfet_at_its_threshold_is_right_or_refused() {
    // M4 ends at its threshold, so the solver follows more Newton steps. Only
    // leakage holds x2 and y2, and they keep moving. While the transistors stood
    // still in those steps, a trial with 0.2384 V counted as the bias. The exact
    // value comes from a solution of the same equations with 50 digits.
    let deck = "* t\nVcc cc 0 5\nVb b 0 4.59\nQ1 x1 cc x0 QN\nR1 x1 y1 1m\nQ2 x2 b y1 QP\n\
                R2 x2 y2 1m\nM4 cc b y3 y3 MN\n.model MN NMOS(VTO=2 KP=100)\n\
                .model QN NPN(IS=1f BF=100 RB=1 RE=.1)\n.model QP PNP(IS=1f BF=80 RB=1 RE=.1)\n";
    let circuit = parse_netlist(deck).unwrap();
    match DCAnalysis::new().run(&circuit) {
        Ok(nodes) => {
            let x2 = nodes[circuit.get_node_index("x2").unwrap() - 1];
            assert!((x2 - 0.263021).abs() < 3e-3, "{x2}");
        }
        Err(error) => assert!(
            matches!(error, SpicError::ConvergenceFailed { .. }),
            "{error}"
        ),
    }
}

#[test]
fn stamps_without_a_saved_bias_contain_the_resistances() {
    // Both forms start every transistor at the same default junction bias.
    for (kind, s) in [("NPN", ""), ("PNP", "-")] {
        for card in [CHARGE, KNEE] {
            let rest = format!("Vin in 0 {s}.7 AC 1\nRS in b 1k\nVcc cc 0 {s}3\nRL cc c 1k");
            let decks = pair(kind, card, ["c", "b", "0"], &rest);
            let [inside, outside] = decks.map(|deck| parse_netlist(&deck).unwrap());
            let nodes = ["b", "c"];
            let static_voltages = |circuit: &Circuit| {
                let x = MNAMatrix::stamp_dc(circuit).solve_dc().unwrap();
                nodes.map(|name| x[circuit.get_node_index(name).unwrap() - 1])
            };
            for (a, b) in static_voltages(&inside)
                .into_iter()
                .zip(static_voltages(&outside))
            {
                close(kind, a, b, 0., 1e-6);
            }
            for omega in [0., 1e6, 1e9, 1e11] {
                let response = |circuit: &Circuit| {
                    let x = MNAMatrixComplex::stamp_ac(circuit, omega).solve_ac();
                    let x = x.unwrap();
                    nodes.map(|name| x[circuit.get_node_index(name).unwrap() - 1])
                };
                for (a, b) in response(&inside).into_iter().zip(response(&outside)) {
                    assert!(
                        (a - b).norm() < 1e-6 * b.norm(),
                        "{kind} {omega}: {a} vs {b}"
                    );
                }
            }
        }
    }
}

/// The transistor in one deck and the transistor with resistors in another,
/// with the unknown of the first deck for each unknown of the second one.
fn standalone(kind: &str, card: &str, resistances: [f64; 3]) -> ([Circuit; 2], Vec<usize>) {
    let mut fields = String::new();
    let mut resistors = String::new();
    let mut pins = String::new();
    let mut unknown = HashMap::from([("c".to_owned(), 0), ("b".into(), 1), ("e".into(), 2)]);
    // Private unknowns follow in the order collector, base and emitter.
    for (pin, ohms) in ["c", "b", "e"].into_iter().zip(resistances) {
        if ohms == 0. {
            pins += &format!(" {pin}");
            continue;
        }
        fields += &format!(" R{pin}={ohms}");
        resistors += &format!("R{pin} {pin} {pin}i {ohms}\n");
        pins += &format!(" {pin}i");
        unknown.insert(format!("{pin}i"), unknown.len());
    }
    let inside = format!("Q1 c b e Q\n.MODEL Q {kind}({card}{fields})\n");
    let outside = format!("{resistors}Q1{pins} Q\n.MODEL Q {kind}({card})\n");
    let circuits = [inside, outside].map(|deck| parse_netlist(&deck).unwrap());
    let mut order = vec![usize::MAX; unknown.len()];
    for (name, index) in unknown {
        order[circuits[1].get_node_index(&name).unwrap() - 1] = index;
    }
    (circuits, order)
}

#[test]
fn an_element_stamped_on_its_own_adds_the_unknowns_behind_its_resistances() {
    for (kind, sign) in POLARITIES {
        for card in [CHARGE, KNEE] {
            for resistances in [[20., 200., 5.], [0., 200., 0.], [20., 0., 5.]] {
                let ([inside, outside], order) = standalone(kind, card, resistances);
                let bias = |circuit: &Circuit| {
                    let mut state = ElementState::new();
                    // The resistors carry no current at the last voltages.
                    for (name, volts) in [("c", 0.3), ("b", 0.8), ("e", 0.1)] {
                        for name in [name.to_owned(), format!("{name}i")] {
                            if let Some(node) = circuit.get_node_index(&name) {
                                state.node_voltages.insert(node, sign * volts);
                            }
                        }
                    }
                    state
                };
                let states = [bias(&inside), bias(&outside)];
                for transient in [false, true] {
                    let stamp = |circuit: &Circuit, state: &ElementState| {
                        let mut eq = EquationSystem::new(circuit.node_count() - 1);
                        for element in circuit.elements() {
                            if transient {
                                element.stamp_transient(&mut eq, 1e-10, state);
                            } else {
                                element.stamp_dc(&mut eq);
                            }
                        }
                        eq
                    };
                    let own = stamp(&inside, &states[0]);
                    let other = stamp(&outside, &states[1]);
                    assert_eq!(own.num_nodes, order.len());
                    for (row, &own_row) in order.iter().enumerate() {
                        assert_eq!(own.rhs[own_row], other.rhs[row]);
                        for (column, &own_column) in order.iter().enumerate() {
                            let entry = |eq: &EquationSystem, at| {
                                eq.matrix_entries.get(&at).copied().unwrap_or(0.)
                            };
                            assert_eq!(
                                entry(&own, (own_row, own_column)),
                                entry(&other, (row, column)),
                                "{kind} {resistances:?} {transient} ({row}, {column})"
                            );
                        }
                    }
                }
                let stamp = |circuit: &Circuit| {
                    let mut eq = ComplexEquationSystem::new(circuit.node_count() - 1);
                    for element in circuit.elements() {
                        element.stamp_ac(&mut eq, 1e10);
                    }
                    eq
                };
                let (own, other) = (stamp(&inside), stamp(&outside));
                assert_eq!(own.num_nodes, order.len());
                for (row, &own_row) in order.iter().enumerate() {
                    for (column, &own_column) in order.iter().enumerate() {
                        let entry = |eq: &ComplexEquationSystem, at| {
                            eq.matrix_entries.get(&at).copied().unwrap_or_default()
                        };
                        assert_eq!(
                            entry(&own, (own_row, own_column)),
                            entry(&other, (row, column)),
                            "{kind} {resistances:?} AC ({row}, {column})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn tied_terminals_keep_their_own_resistances() {
    for (kind, s, card) in [("NPN", "", CHARGE), ("PNP", "-", KNEE)] {
        for pins in [
            ["a", "a", "0"],
            ["0", "a", "0"],
            ["a", "0", "0"],
            ["a", "a", "a"],
            ["0", "0", "a"],
        ] {
            for analysis in [
                ".OP",
                ".TF V(a) Vin",
                ".AC DEC 1 1 10G",
                ".NOISE V(a) Vin DEC 1 1 10G",
                ".TRAN 1n 20n UIC",
            ] {
                let rest = format!(
                    "Vin in 0 PULSE({s}1.5 {s}0.2 5n 1n 1n 20n 50n) AC 1\n\
                         RS in a 100\nRP a 0 1k\n{analysis}"
                );
                compare(&pair(kind, card, pins, &rest));
            }
        }
    }
}

#[test]
fn switching_waveforms_agree_with_resistors_outside_the_transistor() {
    for (kind, s) in [("NPN", ""), ("PNP", "-")] {
        for card in [CHARGE, KNEE] {
            for uic in ["", " UIC"] {
                let rest = format!(
                    "Vin in 0 PULSE({s}0.2 {s}1.5 5n 1n 1n 40n 100n)\nRS in b 1k\n\
                     Vcc cc 0 {s}5\nRL cc c 1k\nCL c 0 1p\n.TRAN 1n 100n{uic}"
                );
                compare(&pair(kind, card, ["c", "b", "0"], &rest));
            }
        }
    }
}

#[test]
fn zero_resistances_leave_every_result_bit_identical() {
    for card in [CHARGE, KNEE] {
        for analysis in [
            ".OP",
            ".AC DEC 1 1 1G",
            ".NOISE V(c) Vin DEC 1 1 1G",
            ".PZ in 0 c 0 VOL PZ",
            ".TRAN 1n 50n",
            ".TRAN 1n 50n UIC",
        ] {
            let [plain, zero] = ["", " RB=0 RC=0 RE=0"].map(|resistances| {
                csv(&format!(
                    "* Zero\nVin in 0 PULSE(0.2 1.5 5n 1n 1n 20n 50n) AC 1\nRS in b 1k\n\
                     Vcc cc 0 5\nRL cc c 1k\nQ1 c b 0 QX\n\
                     .MODEL QX NPN({card}{resistances})\n{analysis}\n.END\n"
                ))
                .unwrap()
            });
            assert_eq!(plain, zero, "{card} {analysis}");
        }
    }
}

/// `[Yce rows]` of the network with the junctions behind the resistances:
/// the inverse of the junction impedances plus the series resistances.
fn behind(y: [[C; 2]; 2], [rb, rc, re]: [f64; 3]) -> [[C; 2]; 2] {
    let invert = |[[a, b], [c, d]]: [[C; 2]; 2]| {
        let det = a * d - b * c;
        [[d / det, -b / det], [-c / det, a / det]]
    };
    let mut z = invert(y);
    z[0][0] += rb + re;
    z[0][1] += re;
    z[1][0] += re;
    z[1][1] += rc + re;
    invert(z)
}

#[test]
fn terminal_admittances_match_differences_of_the_junction_laws() {
    let (tf, cje, cjc) = (2e-9, 4e-12, 3e-12);
    let resistances = [200., 20., 5.];
    let [rb, rc, re] = resistances;
    for (kind, sign) in POLARITIES {
        for law in [PLAIN, FULL] {
            for [vb, vc] in [[0.75, 3.], [0.9, 0.1], [0.7, 0.02]] {
                let drive = |b: f64, c: f64| {
                    let circuit = parse_netlist(&format!(
                        "Vb b 0 DC {:e} AC {b}\nVc c 0 DC {:e} AC {c}\nQ1 c b 0 QX\n\
                         .MODEL QX {kind}({} TF=2n CJE=4p MJE=0 CJC=3p MJC=0 RB={rb} RC={rc} RE={re})\n",
                        sign * vb,
                        sign * vc,
                        law.params
                    ))
                    .unwrap();
                    ACAnalysis::new(1e4, 1e10, 7).run(&circuit).unwrap()
                };
                let [ic, ib] = clamped(
                    kind,
                    sign,
                    &format!("{} RB={rb} RC={rc} RE={re}", law.params),
                    [vb, vb - vc],
                );
                let u = vb - rb * ib - re * (ic + ib);
                let v = vb - vc - rb * ib + rc * ic;
                // Differences of the currents and of the forward charge at
                // the junctions. A collector voltage lowers only v.
                let h = 2e-6;
                let slope = |f: &dyn Fn(f64, f64) -> f64| {
                    let base = (f(u + h, v + h) - f(u - h, v - h)) / (2. * h);
                    let collector = (f(u, v - h) - f(u, v + h)) / (2. * h);
                    [base, collector]
                };
                let ic = slope(&|u, v| law.currents(u, v)[0]);
                let ib = slope(&|u, v| law.currents(u, v)[1]);
                let charge = slope(&|u, v| {
                    let [forward, qb, ..] = law.solve(u, v);
                    tf * forward / qb
                });
                let columns = [drive(1., 0.), drive(0., 1.)];
                for (points, column) in columns.iter().zip(0..) {
                    for point in points {
                        let jw = C::i() * point.omega;
                        let feedback = jw * cjc;
                        let y = [
                            [
                                ib[0] + jw * (charge[0] + cje) + feedback,
                                ib[1] + jw * charge[1] - feedback,
                            ],
                            [ic[0] - feedback, ic[1] + feedback],
                        ];
                        let expected = behind(y, resistances);
                        for (row, source) in ["vb", "vc"].into_iter().enumerate() {
                            let shunt = if row == column { GMIN } else { 0. };
                            let actual = -point.branch_currents[source] - shunt;
                            let expected = expected[row][column];
                            assert!(
                                (actual - expected).norm() < 1e-6 * expected.norm() + 1e-12,
                                "{kind} {vb} {vc} {} Hz [{row}][{column}]: {actual} vs {expected}",
                                point.frequency
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn each_resistance_adds_its_own_thermal_noise() {
    let [rb, rc, re] = [200., 20., 5.];
    for (kind, sign) in POLARITIES {
        for celsius in [27., 125.] {
            let mut circuit = parse_netlist(&format!(
                "Vb b 0 {} AC 1\nVcc cc 0 {}\nRL cc c 1k\nQ1 c b 0 QX\n\
                 .MODEL QX {kind}(IS=3e-15 BF=200 BR=4 RB={rb} RC={rc} RE={re} XTI=0 EG=0)\n",
                sign * 0.7,
                sign * 5.
            ))
            .unwrap();
            circuit.set_temperature(celsius).unwrap();
            let kelvin = celsius + 273.15;
            let vt = VT * kelvin / 300.15;
            let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
            let ib = sign * -state.branch_currents["vb"] - GMIN * 0.7;
            // Both the rail and the collector have a shunt, near 5 V.
            let ic = sign * -state.branch_currents["vcc"] - GMIN * 10.;
            let (gm, gpi) = ((ic + 3e-15) / vt, (ib + 1.5e-17) / vt);
            // The input loop sees RB and RE. The collector current is a
            // current source, so RC drops out except across the node shunt.
            let gain = 1000. * gm / (1. + gpi * rb + (gm + gpi) * re);
            let result = NoiseAnalysis::new(1e3, 1e3, 1)
                .output_node("c")
                .run(&circuit)
                .unwrap()
                .remove(0);
            let values = |kind: NoiseType, name: &str| -> Vec<f64> {
                let own = result.contributions.iter();
                own.filter(|s| s.noise_type == kind && s.source_name == name)
                    .map(|s| s.value)
                    .collect()
            };
            let thermal = values(NoiseType::Thermal, "Q1");
            assert_eq!(thermal.len(), 3, "collector, base and emitter");
            let voltage = |r: f64| (4. * KB * kelvin * r).sqrt();
            assert!(thermal[0] < 1e-6 * thermal[1]);
            close("RB", thermal[1], gain * voltage(rb), 0., 1e-6);
            close("RE", thermal[2], gain * voltage(re), 0., 1e-6);

            // The base shot current flows through RB, and through RE
            // together with the current that it takes from the collector.
            let shot = values(NoiseType::Shot, "Q1");
            let loop_gain = 1. + gpi * rb + (gm + gpi) * re;
            let from_collector = 1000. * (1. + gpi * (rb + re)) / loop_gain;
            let from_base = 1000. * gm * (rb + re) / loop_gain;
            close(
                "Ic",
                shot[0],
                from_collector * (2. * Q * ic).sqrt(),
                0.,
                1e-6,
            );
            close("Ib", shot[1], from_base * (2. * Q * ib).sqrt(), 0., 1e-6);
        }
    }
}

#[test]
fn the_step_size_follows_a_charge_that_no_public_node_shows() {
    // Two ideal sources hold every public node. The base step then charges
    // the fixed 10 pF behind 1 kΩ, with a time constant of 10 ns. Steps
    // that ignore the private base would be wrong by about 1 µA.
    for (kind, s, sign) in [("NPN", "", 1.), ("PNP", "-", -1.)] {
        // Nothing refines the first step of UIC, so give it a small one.
        for (startup, start, step, limit) in [
            (TransientStartup::OperatingPoint, 0.1, 5e-9, 1e-8),
            (TransientStartup::UseInitialConditions, 0., 0.5e-9, 5e-7),
        ] {
            let circuit = parse_netlist(&format!(
                "Vb b 0 PULSE({s}0.1 {s}0.3 20n 1p 1p 1 2)\nVc c 0 {s}0.1\nQ1 c b 0 QX\n\
                 .MODEL QX {kind}(IS=1e-20 CJE=10p MJE=0 RB=1k)\n"
            ))
            .unwrap();
            let mut after = 0;
            let _ = TransientAnalysis::new(80e-9, step)
                .visit_window(&circuit, 0., None, startup, |sample| {
                    let t = sample.time;
                    let current = -sign * sample.branch_currents["vb"];
                    let decay = |since: f64| (-(t - since) / 10e-9).exp();
                    let expected = if t <= 20e-9 {
                        (0.1 - start) / 1000. * decay(0.)
                    } else if t < 20.001e-9 {
                        return Ok(Continue(()));
                    } else {
                        after += 1;
                        let left = 0.1 - (0.1 - start) * (-2f64).exp();
                        (0.3 - left) / 1000. * decay(20.0005e-9)
                    };
                    close(
                        &format!("{kind} {startup:?} {t:e}"),
                        current,
                        expected,
                        limit,
                        0.,
                    );
                    Ok(Continue(()))
                })
                .unwrap();
            assert!(after > 10, "{after}");
        }
    }
}

#[test]
fn a_node_between_blocked_transistors_does_not_stop_a_transient() {
    // Only leakage holds the node between the transistors. The rounding of
    // the current through a small resistance moves it in every trial.
    for resistance in ["RC=0.1", "RC=1", "RC=10", "RE=0.1", "RE=1", "RE=10"] {
        for bias in [1., 2.5, 6.] {
            let rows = csv(&format!(
                "* t\nVcc cc 0 9\nVb b 0 {bias}\nVin a 0 PULSE(0 0.7 10n 2n 2n 20n 1)\nRb a i 1k\n\
                 Q1 x i 0 QA\nQ2 o b x QA\nRL cc o 1k\n\
                 .MODEL QA NPN(IS=1f BF=100 CJE=1p CJC=1p {resistance})\n.TRAN 1n 60n\n"
            ))
            .unwrap();
            let output = rows[0].iter().position(|name| name == "o").unwrap();
            let trace = rows[1..].iter().map(|row| row[output].parse().unwrap());
            let trace: Vec<f64> = trace.collect();
            let label = format!("{resistance} {bias}");
            close(&label, trace[0], 9., 1e-6, 0.);
            close(&label, *trace.last().unwrap(), 9., 0.05, 0.);
            let lowest = trace.into_iter().fold(9., f64::min);
            assert!(lowest < 8.95, "{label}: {lowest}");
        }
    }
}

#[test]
fn private_nodes_never_appear_in_names_counts_or_states() {
    let circuit = parse_netlist(
        "Vb b 0 .8\nVc c 0 3\nQ1 c b 0 QX\n.MODEL QX NPN(RB=100 RC=10 RE=1 CJE=1p TF=1n)\n",
    )
    .unwrap();
    assert_eq!(circuit.node_count(), 3);
    let (voltages, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    assert_eq!(voltages.len(), 2);
    assert!(state.node_voltages.keys().all(|&node| node < 3));
    let mut currents: Vec<_> = state.branch_currents.keys().cloned().collect();
    currents.sort();
    assert_eq!(currents, ["vb", "vc"]);
    for point in ACAnalysis::new(1e3, 1e6, 3).run(&circuit).unwrap() {
        assert_eq!((point.voltages.len(), point.branch_currents.len()), (2, 2));
    }
    for startup in [
        TransientStartup::Zero,
        TransientStartup::OperatingPoint,
        TransientStartup::UseInitialConditions,
    ] {
        let _ = TransientAnalysis::new(1e-8, 1e-9)
            .visit_window(&circuit, 0., None, startup, |sample| {
                assert_eq!(sample.voltages.len(), 2);
                let mut names = sample.branch_currents.keys();
                assert!(names.all(|name| ["vb", "vc"].contains(&name.as_str())));
                Ok(Continue(()))
            })
            .unwrap();
    }
}

#[test]
fn subcircuits_and_parameter_steps_use_the_same_resistances() {
    let values = |params: &str, analysis: &str| {
        let rows = csv(&format!(
            "* Calls\nVb b 0 .8\nVcc rail 0 5\nRL rail c 1k\n{params}\n{analysis}\n.OP\n.END\n"
        ))
        .unwrap();
        let column = rows[0].iter().position(|name| name == "c").unwrap();
        rows[1..]
            .iter()
            .map(|row| row[column].parse::<f64>().unwrap())
            .collect::<Vec<_>>()
    };
    let card = "IS=1e-15 BF=100 RC=10 RE=10";
    let flat = |rb: f64| values(&format!("Q1 c b 0 Q\n.MODEL Q NPN({card} RB={rb})"), "")[0];
    let nested = values(
        &format!(
            "X1 c b 0 outer r=500\n.SUBCKT outer c b e r=1\nX2 c b e inner r={{2*r}}\n.ENDS\n\
             .SUBCKT inner c b e r=1\nQ1 c b e Q\n.MODEL Q NPN({card} RB={{r}})\n.ENDS"
        ),
        "",
    );
    close("nested", nested[0], flat(1000.), 1e-9, 0.);
    let swept = values(
        &format!(".PARAM x=1\nQ1 c b 0 Q\n.MODEL Q NPN({card} RB={{x}})"),
        ".STEP PARAM x LIST 0 100 10k",
    );
    assert_eq!(swept.len(), 3);
    for (actual, rb) in swept.iter().zip([0., 100., 10e3]) {
        close("swept", *actual, flat(rb), 1e-9, 0.);
    }
    // 100 Ω and 10 kΩ must give visibly different collector voltages.
    assert!(swept[2] - swept[1] > 1., "{swept:?}");
}

#[test]
fn parallel_sweeps_return_the_serial_values() {
    let deck = pair(
        "NPN",
        KNEE,
        ["c", "b", "0"],
        "Vin in 0 0.75\nRS in b 1k\nVcc cc 0 5\nRL cc c 1k\n.DC Vin 0.5 1 0.01 Vcc 1 5 1",
    );
    let run = |workers| {
        let mut session = SimulationSession::from_netlist_strict(&deck[0], "deck").unwrap();
        session.set_sweep_workers(workers).unwrap();
        let mut bytes = Vec::new();
        write_csv(&mut bytes, &session.run(AnalysisRequest::Infer).unwrap()).unwrap();
        bytes
    };
    assert_eq!(run(1), run(3));
}

#[test]
fn negative_resistances_are_refused_with_the_field_name() {
    for field in ["RB", "RC", "RE"] {
        let deck =
            format!("* Refused\nV1 c 0 1\nQ1 c c 0 Q\n.MODEL Q NPN({field}=-1)\n.OP\n.END\n");
        for error in [
            SimulationSession::from_netlist(&deck).err(),
            SimulationSession::from_netlist_strict(&deck, "deck").err(),
        ] {
            let error = error.unwrap().to_string();
            let expected = format!("BJT {field} must be finite and nonnegative");
            assert!(error.contains(&expected), "{error}");
        }
        // The parser reads no infinity, but a program can set one.
        let mut document = parse_netlist_document(&deck.replace("=-1", "=1")).unwrap();
        for value in document.models[0].parameters.values_mut() {
            *value = f64::INFINITY;
        }
        let error = assemble_document(&document).err().unwrap().to_string();
        let expected = format!("BJT {field} must be finite and nonnegative");
        assert!(error.contains(&expected), "{error}");
    }
}

#[test]
fn bias_dependent_base_resistance_stays_refused_in_strict_input() {
    for field in ["RBM", "IRB", "ITF", "XTF", "VTF"] {
        let deck =
            format!("* Refused\nV1 c 0 1\nQ1 c c 0 Q\n.MODEL Q NPN(RB=10 {field}=1)\n.OP\n.END\n");
        let error = SimulationSession::from_netlist_strict(&deck, "deck").err();
        let error = error.unwrap().to_string();
        assert!(error.contains(field), "{error}");
    }
}

#[test]
fn a_private_base_shares_the_startup_charge_of_both_junctions() {
    // Junctions of 30 pF and 10 pF divide the step of the collector to 1 V.
    // The private base settles at 0.3 V over RB. An .IC voltage between the
    // terminals gives the charge that each junction has before the step.
    for (initial, base) in [("", 0.25), (".IC V(b)=.1 V(c)=.6\n", 0.2)] {
        let circuit = parse_netlist(&format!(
            "Vb b 0 .3\nVc c 0 1\nQ1 c b 0 QX\n{initial}\
             .MODEL QX NPN(IS=1e-30 RB=1k CJE=30p MJE=0 CJC=10p MJC=0)\n"
        ))
        .unwrap();
        let startup = TransientStartup::UseInitialConditions;
        let _ = TransientAnalysis::new(100e-9, 0.5e-9)
            .visit_window(&circuit, 0., Some(0.5e-9), startup, |sample| {
                let expected = (0.3 - base) / 1000. * (-sample.time / 40e-9).exp();
                let actual = -sample.branch_currents["vb"];
                close(
                    &format!("{base} {:e}", sample.time),
                    actual,
                    expected,
                    1e-8,
                    0.,
                );
                Ok(Continue(()))
            })
            .unwrap();
    }
}
