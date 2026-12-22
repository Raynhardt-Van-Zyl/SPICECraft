//! Switches with VH or IH keep their state between two thresholds.
use spice_core::{
    analysis::{
        ACAnalysis, DCAnalysis, DCSweepAnalysis, MonteCarloAnalysis, TransientAnalysis,
        TransientStartup,
    },
    circuit::{Circuit, CurrentControlledSwitch, HystereticSwitch, VoltageControlledSwitch},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::write_csv,
    netlist::{assemble_document_with_source_fallback, DcSweepRange},
    parser::{parse_netlist, parse_prepared_netlist, NetlistParser},
    solver::IntegrationMethod,
    SpicError,
};

const BAND: &str = ".model M SW(RON=1k ROFF=1G VT=1 VH=.5)";
const CONTROLS: [f64; 7] = [0.2, 0.5, 0.8, 1., 1.2, 1.5, 1.8];

// A 1 V supply through 1 kΩ reads 0.5 V while the switch conducts.
fn voltage_deck(control: f64, flag: &str) -> String {
    format!("Vs in 0 1\nRs in out 1k\nVc c 0 {control}\nS1 out 0 c 0 M {flag}\n{BAND}\n")
}

// The same loop with 1 mA of sense current per volt of control.
fn current_deck(control: f64, flag: &str) -> String {
    format!(
        "Vs in 0 1\nRs in out 1k\nIc 0 c {control}m\nVm c 0 0\nW1 out 0 Vm M {flag}\n\
         .model M CSW(RON=1k ROFF=1G IT=1m IH=.5m)\n"
    )
}

fn is_on(voltage: f64) -> bool {
    let on = (voltage - 0.5).abs() < 1e-6;
    assert!(on || (voltage - 0.999999).abs() < 1e-6, "{voltage}");
    on
}

fn node(circuit: &Circuit, name: &str) -> usize {
    circuit.get_node_index(name).unwrap() - 1
}

fn operating_point(circuit: &Circuit) -> bool {
    is_on(DCAnalysis::new().run(circuit).unwrap()[node(circuit, "out")])
}

fn states(circuit: &Circuit, rows: &[nalgebra::DVector<f64>]) -> Vec<bool> {
    let out = node(circuit, "out");
    rows.iter().map(|row| is_on(row[out])).collect()
}

#[test]
fn the_instance_flag_only_selects_the_state_inside_the_closed_band() {
    for deck in [voltage_deck, current_deck] {
        for flag in ["", "OFF", "off", "ON", "on"] {
            for control in CONTROLS {
                let circuit = parse_netlist(&deck(control, flag)).unwrap();
                let expected = control > 1.5 || (flag.eq_ignore_ascii_case("on") && control >= 0.5);
                assert_eq!(operating_point(&circuit), expected, "{control} {flag}");
            }
        }
    }
}

#[test]
fn a_dc_sweep_carries_the_state_in_sweep_order() {
    for deck in [voltage_deck, current_deck] {
        let source = if deck(0., "").contains("Vc c") {
            "Vc"
        } else {
            "Ic"
        };
        let unit = if source == "Vc" { 1. } else { 1e-3 };
        let sweep = |flag: &str, start: f64, stop: f64| {
            let mut circuit = parse_netlist(&deck(0., flag)).unwrap();
            let result = DCSweepAnalysis::new()
                .sweep_step(
                    &mut circuit,
                    source,
                    start * unit,
                    stop * unit,
                    (stop - start).signum() * 0.25 * unit,
                )
                .unwrap();
            states(&circuit, &result.node_voltages)
        };
        let on = |s: &str| s.chars().map(|c| c == '1').collect::<Vec<_>>();
        assert_eq!(sweep("", 0., 2.), on("000000011"));
        assert_eq!(sweep("", 2., 0.), on("111111100"));
        assert_eq!(sweep("", 1., 0.), on("00000"));
        assert_eq!(sweep("ON", 1., 0.), on("11100"));
    }
}

#[test]
fn fixed_point_and_nested_sweeps_restart_each_inner_run_from_the_flag() {
    let mut circuit = parse_netlist(&voltage_deck(0., "")).unwrap();
    let analysis = DCSweepAnalysis::new();
    let falling = analysis.sweep_1d(&mut circuit, "Vc", 2., 0., 5).unwrap();
    assert_eq!(
        states(&circuit, &falling.node_voltages),
        [true, true, true, true, false]
    );
    let range = |target: &str, start, stop, step| DcSweepRange {
        target: target.into(),
        start,
        stop,
        step,
    };
    let result = analysis
        .sweep_2d(
            &mut circuit,
            &range("Vc", 1., 2., 0.5),
            &range("Rs", 1000., 1000.1, 0.05),
        )
        .unwrap();
    let out = node(&circuit, "out");
    let on: Vec<_> = result.node_voltages.iter().map(|v| v[out] < 0.6).collect();
    assert_eq!(on, [false, false, true].repeat(3));
    // Reusing the circuit does not carry the last state into another run.
    assert!(!parse_and_run_twice(&mut circuit));
}

fn parse_and_run_twice(circuit: &mut Circuit) -> bool {
    let rows = DCSweepAnalysis::new()
        .sweep_step(circuit, "Vc", 1., 1., 1.)
        .unwrap()
        .node_voltages;
    states(circuit, &rows)[0]
}

#[test]
fn temperature_sweeps_carry_the_state_but_temperature_steps_do_not() {
    // The divider gives 2 × R / (1k + R) with R = 1k × (1 + .02 (T − 27)).
    let deck = "Vd d 0 2\nRd d c 1k\nRt c 0 1k TC1=.02\nVs in 0 1\nRs in out 1k\n\
                S1 out 0 c 0 M\n.model M SW(RON=1k ROFF=1G VT=1.1 VH=.11)\n";
    let run = |line: &str| {
        let mut session = SimulationSession::from_netlist(&format!("{deck}{line}\n")).unwrap();
        let output = session.run(AnalysisRequest::Infer).unwrap();
        let rows = match output {
            RunOutput::DcSweep { result, .. } => result.node_voltages,
            RunOutput::ParameterSweep { result, .. } => result.node_voltages,
            _ => panic!("expected a sweep"),
        };
        states(session.circuit(), &rows)
    };
    assert_eq!(run(".dc TEMP 27 67 10"), [false, false, false, true, true]);
    assert_eq!(
        run(".dc TEMP 77 17 -10"),
        [true, true, true, true, true, true, false]
    );
    // Asking for a branch current records the bias of the same sweep.
    assert_eq!(
        run(".dc TEMP 77 17 -10\n.print dc i(Vs)"),
        run(".dc TEMP 77 17 -10")
    );
    assert_eq!(
        run(".step TEMP LIST 77 47 27 47 77"),
        [true, false, false, false, true]
    );
}

#[test]
fn parameter_trials_are_independent_of_order_and_workers() {
    let csv = |list: &str, flag: &str, workers: usize| {
        let deck = format!(
            ".param c=0\nVs in 0 1\nRs in out 1k\nVc c 0 {{c}}\nS1 out 0 c 0 M {flag}\n{BAND}\n\
             .step PARAM c LIST {list}\n"
        );
        let mut session =
            SimulationSession::from_prepared(parse_prepared_netlist(&deck).unwrap()).unwrap();
        session.set_sweep_workers(workers).unwrap();
        let output = session.run(AnalysisRequest::Infer).unwrap();
        let RunOutput::ParameterSweep { result, .. } = &output else {
            panic!("expected a parameter sweep")
        };
        let on = states(session.circuit(), &result.node_voltages);
        let mut text = Vec::new();
        write_csv(&mut text, &output).unwrap();
        (on, text)
    };
    let (on, serial) = csv("2 1 0 1", "", 1);
    assert_eq!(on, [true, false, false, false]);
    assert_eq!(csv("1 0 1 2", "", 1).0, [false, false, false, true]);
    assert_eq!(csv("2 1 0 1", "ON", 1).0, [true, true, false, true]);
    for workers in [2, 4] {
        assert_eq!(csv("2 1 0 1", "", workers).1, serial);
    }
}

#[test]
fn a_model_sweep_reports_the_first_negative_band() {
    let deck = format!(
        ".param h=.5\n{}.step PARAM h LIST .5 -.1 -.2\n",
        voltage_deck(1., "").replace("VH=.5", "VH={h}")
    );
    let mut session =
        SimulationSession::from_prepared(parse_prepared_netlist(&deck).unwrap()).unwrap();
    for workers in [1, 4] {
        session.set_sweep_workers(workers).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(
            error.contains("'VH' must be zero or positive, got -0.1 "),
            "{error}"
        );
    }
}

#[test]
fn switch_model_parameters_can_be_swept() {
    let voltage = "Vs in 0 1\nRs in out 1k\nVc c 0 1\nS1 out 0 c 0 M\n\
                   .model M SW(RON={2*p} ROFF=1G VT={p/2k} VH=0)\n";
    let current = "Vs in 0 1\nRs in out 1k\nIc 0 c 1m\nVm c 0 0\nW1 out 0 Vm M OFF\n\
                   .model M CSW(RON={2*p} ROFF=1G ITH={p/2meg})\n";
    for (deck, last) in [(voltage, 0.999999), (current, 0.999999)] {
        let text = format!(".param p=500\n{deck}.step PARAM p LIST 500 1000 3000\n");
        let mut session =
            SimulationSession::from_prepared(parse_prepared_netlist(&text).unwrap()).unwrap();
        let output = session.run(AnalysisRequest::Infer).unwrap();
        let RunOutput::ParameterSweep { result, .. } = output else {
            panic!("expected a parameter sweep")
        };
        let out = node(session.circuit(), "out");
        // The third threshold lies above the control.
        for (row, expected) in result.node_voltages.iter().zip([0.5, 2. / 3., last]) {
            assert!(
                (row[out] - expected).abs() < 1e-6,
                "{} {expected}",
                row[out]
            );
        }
    }
}

#[test]
fn an_overshooting_newton_iterate_does_not_flip_the_switch() {
    // The clamp settles at 0.69 V. Its first linear solve starts at the drive.
    let mut circuit = parse_netlist(
        "Vd d 0 0\nRd d c 1k\nDc c 0 DM\n.model DM D(IS=1e-14)\nVs in 0 1\nRs in out 1k\n\
         S1 out 0 c 0 M\n.model M SW(RON=1k ROFF=1G VT=.8 VH=.2)\n",
    )
    .unwrap();
    for step in [5., 2.5, 1., 0.5, 0.05] {
        let rows = DCSweepAnalysis::new()
            .sweep_step(&mut circuit, "Vd", 0., 5., step)
            .unwrap()
            .node_voltages;
        assert!(states(&circuit, &rows).iter().all(|on| !on), "step {step}");
    }
}

#[test]
fn a_zero_band_is_identical_to_no_band_and_ignores_the_flag() {
    for (deck, field) in [
        (voltage_deck as fn(f64, &str) -> String, " VH=.5"),
        (current_deck, " IH=.5m"),
    ] {
        for control in CONTROLS {
            let run = |hysteresis: &str, flag: &str| {
                let text = deck(control, flag).replace(field, hysteresis);
                let mut session = SimulationSession::from_netlist(&text).unwrap();
                let output = session.run(AnalysisRequest::OperatingPoint).unwrap();
                let mut csv = Vec::new();
                write_csv(&mut csv, &output).unwrap();
                csv
            };
            let plain = run("", "");
            assert_eq!(run(&format!("{}0", &field[..4]), ""), plain);
            assert_eq!(run("", "ON"), plain);
        }
    }
}

#[test]
fn small_signal_analyses_use_the_settled_state() {
    for (flag, gain) in [("ON", 0.5), ("", 0.999999)] {
        let deck = voltage_deck(1., flag).replace("Vs in 0 1", "Vs in 0 DC 1 AC 1");
        let circuit = parse_netlist(&deck).unwrap();
        let ac = ACAnalysis::new(1., 1e3, 3).run(&circuit).unwrap();
        for sample in &ac {
            let v = sample.voltages[node(&circuit, "out")];
            assert!((v.re - gain).abs() < 1e-6 && v.im == 0., "{v}");
        }
        let mut session =
            SimulationSession::from_netlist(&format!("{deck}.tf V(out) Vs\n")).unwrap();
        let RunOutput::TransferFunction { result } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a transfer function")
        };
        assert!((result.gain - gain).abs() < 1e-6);
    }
}

#[test]
fn feedback_has_two_bias_points_selected_by_the_flag_or_none() {
    // The output drives its own control. Both states agree with themselves.
    let bistable = |flag: &str| {
        let circuit = parse_netlist(&format!(
            "Vs in 0 1\nR1 in out 1k\nR2 out 0 1k\nS1 in out out 0 M {flag}\n\
             .model M SW(RON=100 ROFF=1G VT=.6 VH=.2)\n"
        ))
        .unwrap();
        DCAnalysis::new().run(&circuit).unwrap()[node(&circuit, "out")]
    };
    assert!((bistable("") - 0.5).abs() < 1e-6);
    assert!((bistable("ON") - 11. / 12.).abs() < 1e-6);

    let circuit = parse_netlist(OSCILLATOR).unwrap();
    let error = DCAnalysis::new().run(&circuit).unwrap_err();
    assert!(matches!(&error, SpicError::Solver(m) if m.contains("do not settle")));
}

const OSCILLATOR: &str = "Vs in 0 1\nR1 in out 10k\nC1 out 0 1n\nS1 out 0 out 0 M\n\
                          .model M SW(RON=100 ROFF=1e12 VT=.5 VH=.2)\n";

#[test]
fn a_relaxation_oscillator_has_its_closed_form_period() {
    let circuit = parse_netlist(OSCILLATOR).unwrap();
    let out = node(&circuit, "out");
    // Charge towards 1 V through 10 kΩ, then discharge towards the divider.
    let charge = 1e-5 * (0.7_f64 / 0.3).ln();
    let low = 100_f64 / 10_100.;
    let discharge = 1e-9 * (1e4 * low) * ((0.7 - low) / (0.3 - low)).ln();
    let first = 1e-5 * (1_f64 / 0.3).ln();
    for method in [IntegrationMethod::Trapezoidal, IntegrationMethod::Gear] {
        let trace = TransientAnalysis::new(60e-6, 50e-9)
            .with_method(method)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::UseInitialConditions)
            .unwrap();
        // Each peak is the last sample before the switch closes.
        let peaks: Vec<_> = trace
            .voltages
            .windows(3)
            .zip(trace.time_points.windows(3))
            .filter(|(v, _)| v[1][out] > v[0][out] && v[1][out] >= v[2][out] && v[1][out] > 0.6)
            .map(|(v, t)| (t[1], v[1][out]))
            .collect();
        let lows: Vec<_> = trace
            .voltages
            .windows(3)
            .filter(|v| v[1][out] < v[0][out] && v[1][out] <= v[2][out])
            .map(|v| v[1][out])
            .collect();
        assert_eq!(peaks.len(), 6, "{method:?} {peaks:?}");
        assert!((peaks[0].0 - first).abs() < 1e-9, "{:e}", peaks[0].0);
        for pair in peaks.windows(2) {
            let period = pair[1].0 - pair[0].0;
            assert!(
                (period - charge - discharge).abs() < 1e-9,
                "{method:?} {period:e}"
            );
        }
        assert!(peaks.iter().all(|p| (p.1 - 0.7).abs() < 1e-3), "{peaks:?}");
        assert!(lows.iter().all(|v| (v - 0.3).abs() < 1e-3), "{lows:?}");
    }
}

#[test]
fn a_loaded_switch_changes_at_each_limit_of_a_triangular_control() {
    // The control crosses 1.2 V at 6 µs and 0.8 V at 16 µs.
    for (control, switch) in [
        (
            "Vc c 0 PWL(0 0 10u 2 20u 0)",
            "S1 in out c 0 M {f}\n.model M SW(RON=1k ROFF=1e12 VT=1 VH=.2)",
        ),
        (
            "Ic 0 c PWL(0 0 10u 2m 20u 0)\nVm c 0 0",
            "W1 in out Vm M {f}\n.model M CSW(RON=1k ROFF=1e12 IT=1m IH=.2m)",
        ),
    ] {
        for flag in ["ON", "OFF"] {
            let circuit = parse_netlist(&format!(
                "Vs in 0 1\n{control}\n{}\nR1 out 0 1k\nC1 out 0 10p\n",
                switch.replace("{f}", flag)
            ))
            .unwrap();
            let out = node(&circuit, "out");
            for step in [1e-6, 0.3e-6, 0.1e-6] {
                let trace = TransientAnalysis::new(20e-6, step)
                    .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
                    .unwrap();
                // τ is 5 ns on and 10 ns off. Compare every sample.
                for (&t, row) in trace.time_points.iter().zip(&trace.voltages) {
                    let expected = if t < 6e-6 {
                        0.
                    } else if t < 16e-6 {
                        -0.5 * (-(t - 6e-6) / 5e-9).exp_m1()
                    } else {
                        0.5 * (-(t - 16e-6) / 10e-9).exp()
                    };
                    assert!(
                        (row[out] - expected).abs() < 5e-3,
                        "{flag} {step:e} at {t:e}: {} vs {expected}",
                        row[out]
                    );
                }
            }
        }
    }
}

// Final voltage of a held output after a brief excursion of the control.
fn latched(control: &str, half_width: &str, step: f64, stop: f64, limit: Option<f64>) -> bool {
    let circuit = parse_netlist(&format!(
        "Vs in 0 1\nRs in out 1k\n{control}\nS1 out 0 c 0 M\n\
         .model M SW(RON=1k ROFF=1G VT=0 VH={half_width})\n"
    ))
    .unwrap();
    let trace = TransientAnalysis::new(stop, step)
        .run_window_with_startup(&circuit, 0., limit, TransientStartup::OperatingPoint)
        .unwrap();
    is_on(trace.voltages.last().unwrap()[node(&circuit, "out")])
}

#[test]
fn brief_excursions_latch_at_default_step_sizes() {
    for (control, half_width, step, stop) in [
        // A corner 0.1 mV above the limit between two shallow ramps.
        ("Vc c 0 PWL(0 0 3.3u 1.0001 7u 0)", "1", 1e-6, 10e-6),
        ("Vc c 0 PULSE(0 1.0001 3.3u 0 0 5n 1)", "1", 1e-6, 10e-6),
        ("Vc c 0 SIN(0 1.0001 100k)", "1", 1e-6, 25e-6),
        ("Vc c 0 SIN(0 1.0001 100k 1.7u)", "1", 1e-6, 25e-6),
        ("Vc c 0 SIN(0 1.0001 100k -1.7u)", "1", 1e-6, 25e-6),
        ("Vc c 0 SIN(0 1.0001 100k 0 0 45)", "1", 1e-6, 25e-6),
    ] {
        assert!(latched(control, half_width, step, stop, None), "{control}");
        let loaded = format!("{control}\nCs out 0 1p");
        assert!(latched(&loaded, half_width, step, stop, None), "{loaded}");
        assert!(
            latched(control, half_width, step, stop, Some(stop / 5e3)),
            "{control}"
        );
        let below = control.replace("1.0001", "0.9999");
        assert!(!latched(&below, half_width, step, stop, None), "{below}");
    }
}

#[test]
fn a_damped_sine_latches_at_its_first_peak() {
    // exp(−αt) sin(ωt) turns first at tan(ωt) = ω/α.
    let omega = std::f64::consts::TAU * 1e5;
    for alpha in [1e4, 1e5, 4e5] {
        let angle = omega.atan2(alpha);
        let peak = (-alpha * angle / omega).exp() * angle.sin();
        for load in ["", "\nCs out 0 1p"] {
            for (level, expected) in [(1.0001, true), (0.9999, false)] {
                let amplitude = level / peak;
                let control = format!("Vc c 0 SIN(0 {amplitude} 100k 1.7u {alpha}){load}");
                assert_eq!(
                    latched(&control, "1", 1e-6, 25e-6, None),
                    expected,
                    "{control}"
                );
            }
        }
    }
}

#[test]
fn an_rlc_overshoot_latches_at_default_step_sizes() {
    // ζ = 0.1 overshoots a unit step by exp(−πζ/√(1−ζ²)).
    let zeta = 0.1_f64;
    let peak = 1. + (-std::f64::consts::PI * zeta / (1. - zeta * zeta).sqrt()).exp();
    let control = "Vi i 0 PWL(0 0 1n 1)\nRi i j 200\nLi j c 1m\nCi c 0 1n";
    for (limit, expected) in [(peak - 2e-3, true), (peak + 2e-3, false)] {
        for maximum in [None, Some(1e-8)] {
            assert_eq!(
                latched(control, &limit.to_string(), 1e-7, 40e-6, maximum),
                expected,
                "{limit} {maximum:?}"
            );
        }
    }
}

#[test]
fn constructors_refuse_an_invalid_band() {
    let voltage = || VoltageControlledSwitch::new("S1", 1, 0, 2, 0, 1., 1e9, 0.5);
    let current = || CurrentControlledSwitch::new("W1", 1, 0, "Vm", 1., 1e9, 0.5);
    for width in [-1e-9, f64::NAN, f64::INFINITY] {
        assert!(HystereticSwitch::voltage(voltage(), width, false).is_err());
        assert!(HystereticSwitch::current(current(), width, false).is_err());
    }
    assert!(HystereticSwitch::voltage(voltage(), 0.1, true).is_ok());
}

#[test]
fn both_parsers_refuse_an_invalid_band() {
    for (from, to, token) in [
        ("VH=.5", "VH=-.5", "'VH' must be zero or positive"),
        ("VT=1 VH=.5", "VT=1e308 VH=1e308", "'VH' exceeds the range"),
    ] {
        let deck = voltage_deck(1., "").replace(from, to);
        let error = parse_netlist(&deck).err().expect(to).to_string();
        assert!(error.contains(token), "{error}");
        let error = strict_error(&deck);
        assert!(
            error.starts_with("band.cir:5:") && error.contains(token),
            "{error}"
        );
    }
    let error = strict_error(&current_deck(1., "").replace("IH=.5m", "VH=.5"));
    assert!(
        error.starts_with("band.cir:6:") && error.contains("'VH'"),
        "{error}"
    );
}

#[test]
fn strict_input_accepts_one_state_flag_only() {
    for (deck, line) in [
        (voltage_deck as fn(f64, &str) -> String, 4),
        (current_deck, 5),
    ] {
        for flag in ["ON", "off", "On ; closed at power-up"] {
            let text = deck(1., flag);
            let session = SimulationSession::from_netlist_strict(&text, "band.cir").unwrap();
            let on = flag.to_uppercase().starts_with("ON");
            assert_eq!(operating_point(session.circuit()), on, "{flag}");
        }
        for (flag, token) in [
            ("ON OFF", "'OFF'"),
            ("IC=1", "'IC=1'"),
            ("CLOSED", "'CLOSED'"),
        ] {
            let error = strict_error(&deck(1., flag));
            assert!(
                error.starts_with(&format!("band.cir:{line}:")) && error.contains(token),
                "{error}"
            );
        }
    }
}

fn strict_error(deck: &str) -> String {
    match SimulationSession::from_netlist_strict(deck, "band.cir") {
        Err(SpicError::Parse(message)) => message,
        Err(error) => panic!("unexpected {error}"),
        Ok(_) => panic!("accepted {deck}"),
    }
}

#[test]
fn monte_carlo_trials_do_not_share_a_state() {
    // The control spreads over 1.12 to 1.68 V around the 1.5 V limit.
    let mut session = SimulationSession::from_netlist(&voltage_deck(1.4, "")).unwrap();
    let analysis = MonteCarloAnalysis::new().with_runs(64).with_tolerance(0.2);
    let mut runs = Vec::new();
    for workers in [1, 1, 2, 4] {
        session.set_sweep_workers(workers).unwrap();
        runs.push(
            session
                .run_seeded_monte_carlo(&analysis, "out", None, 7)
                .unwrap(),
        );
    }
    assert!(runs.iter().all(|run| run == &runs[0]));
    // The divider stays below 0.72 V and an open switch above 0.79 V. Within
    // a shared run, one closed trial would keep every later one closed.
    let on: Vec<_> = runs[0].voltages.iter().map(|&v| v < 0.75).collect();
    let first = on.iter().position(|&on| on).unwrap();
    assert!(on[first..].iter().any(|on| !on));
}

#[test]
fn switches_out_of_band_change_together() {
    // S1 pulls a low, which must leave S2 open and b high, which keeps S3 on.
    let chain = parse_netlist(
        "Vs in 0 1\nRs in out 1k\nVc c 0 2\nVp p 0 2\nR1 p a 1k\nS1 a 0 c 0 M\nR2 p b 1k\n\
         S2 b 0 a 0 M OFF\nS3 out 0 b 0 M ON\n.model M SW(RON=1 ROFF=1G VT=1 VH=.5)\n",
    )
    .unwrap();
    let bias = DCAnalysis::new().run(&chain).unwrap();
    for (name, expected) in [("a", 2. / 1001.), ("b", 2.), ("out", 1. / 1001.)] {
        assert!((bias[node(&chain, name)] - expected).abs() < 1e-5, "{name}");
    }

    // A cross-coupled pair alternates between both on and both off unless
    // the flags break the symmetry.
    let latch = |flag: &str| {
        let circuit = parse_netlist(&format!(
            "Vp p 0 2\nR1 p a 1k\nR2 p b 1k\nS1 a 0 b 0 M {flag}\nS2 b 0 a 0 M\n\
             .model M SW(RON=1 ROFF=1G VT=1 VH=.5)\n"
        ))
        .unwrap();
        DCAnalysis::new()
            .run(&circuit)
            .map(|v| (v[node(&circuit, "a")], v[node(&circuit, "b")]))
    };
    let error = latch("").unwrap_err().to_string();
    assert!(error.contains("do not settle"), "{error}");
    let (a, b) = latch("ON").unwrap();
    assert!((a - 2. / 1001.).abs() < 1e-5 && (b - 2.).abs() < 1e-5);
}

#[test]
fn a_resistive_ramp_crosses_two_switches_in_order() {
    // S1 closes at 1.2 V and halves b, which never reaches the 1.5 V of S2.
    let deck = "Vin in 0 PULSE(0 2 1u 100n 100n 5u 20u)\nRb in b 1k\nS1 b 0 in 0 MA\n\
                Vs s 0 1\nRs s out 1k\nS2 out 0 b 0 MB\n\
                .model MA SW(RON=1k ROFF=1G VT=1 VH=.2)\n\
                .model MB SW(RON=1k ROFF=1G VT=.8 VH=.7)\n";
    for extra in ["", "C1 out 0 1p\n"] {
        let circuit = parse_netlist(&format!("{deck}{extra}")).unwrap();
        let (b, out) = (node(&circuit, "b"), node(&circuit, "out"));
        for step in [1e-6, 1e-7, 1e-8] {
            let trace = TransientAnalysis::new(5e-6, step)
                .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
                .unwrap();
            let peak = trace.voltages.iter().map(|v| v[b]).fold(0., f64::max);
            assert!((peak - 1.2).abs() < 1e-4, "{extra} {step:e} {peak}");
            assert!(trace.voltages.iter().all(|v| v[out] > 0.99999));
        }
    }
}

#[test]
fn an_impossible_initial_state_does_not_block_the_bias() {
    // With S1 open, only the off resistance feeds the 1 mA emitter drain.
    let deck = "Vdd vdd 0 5\nS1 vdd a c 0 M @\nVc c 0 5\nRc a cc 1k\nRb cc b 100k\nQ1 cc b e Q\n\
                Ie e 0 1m\n.model Q NPN(IS=1e-15 BF=100)\n.model M SW(RON=1 VT=1 VH=.5)\n";
    let run = |flag: &str, control: &str| {
        let text = deck.replace('@', flag).replace("Vc c 0 5", control);
        let circuit = parse_netlist(&text).unwrap();
        let bias = DCAnalysis::new().run(&circuit);
        bias.map(|v| [v[node(&circuit, "cc")], v[node(&circuit, "e")]])
    };
    let on = run("ON", "Vc c 0 5").unwrap();
    assert!((on[0] - 3.999).abs() < 1e-5 && (on[1] - 2.294484).abs() < 1e-5);
    let settled = run("", "Vc c 0 5").unwrap();
    for (actual, expected) in settled.into_iter().zip(on) {
        assert!((actual - expected).abs() < 1e-6, "{settled:?}");
    }
    // Inside the band the flag still decides, so OFF has no solution here.
    assert!(run("ON", "Vc c 0 1").is_ok());
    assert!(matches!(
        run("OFF", "Vc c 0 1"),
        Err(SpicError::ConvergenceFailed { .. })
    ));
}

#[test]
fn a_switch_leaves_an_impossible_state_and_then_holds_inside_its_band() {
    // The open lockout leaves the follower without a supply. Closing it
    // loads Rs, which moves the 5 V control into the band around 4 V.
    let lockout = "Vdd p 0 5\nRs p s 1k\nS1 s x s 0 M @\nRc x cc 100\nRb cc b 100k\nQ1 cc b e Q\n\
                   Ie e 0 1m\n.model Q NPN(IS=1e-15 BF=100)\n.model M SW(RON=1 VT=4 VH=.5)\n";
    // An independent switch settles by itself, whatever the other does:
    // closed through its own feedback, or held open inside its band.
    let feedback = "Vp q 0 1\nR1 q a 1k\nS2 a d a 0 N\nR2 d 0 1.5k\n\
                    .model N SW(RON=1 ROFF=1G VT=.6 VH=.2)\n";
    let open = "Vp q 0 1\nR1 q a 1k\nS2 a 0 q 0 N\n.model N SW(RON=1 ROFF=1G VT=1 VH=.2)\n";
    // The first Newton trial puts 2 V on this diode, which settles inside
    // the band near 0.9 V. The trial must not close the switch.
    let overshoot = "Id 0 d 1\nD1 d 0 DX\n.model DX D(IS=1e-15)\nVp q 0 1\nR1 q a 1k\n\
                     S2 a 0 d 0 N\n.model N SW(RON=1 ROFF=1G VT=.9 VH=.5)\n";
    for flag in ["", "ON"] {
        for (block, expected) in [
            ("", None),
            (feedback, Some(1501. / 2501.)),
            (open, Some(1.)),
            (overshoot, Some(1.)),
        ] {
            for deck in [format!("{lockout}{block}"), format!("{block}{lockout}")] {
                let circuit = parse_netlist(&deck.replace('@', flag)).unwrap();
                let bias = DCAnalysis::new().run(&circuit).unwrap();
                assert!((bias[node(&circuit, "s")] - 4.).abs() < 1e-5, "{deck}");
                if let Some(expected) = expected {
                    let a = bias[node(&circuit, "a")];
                    assert!((a - expected).abs() < 1e-5, "{a} in {deck}");
                }
            }
        }
    }
}

#[test]
fn decimal_limits_hold_even_if_their_sum_rounds() {
    for (threshold, width) in [(0.7, 0.1), (0.8, 0.1), (0.3, 0.1), (1.1, 0.2), (2.3, 0.4)] {
        let limit = |sign: f64| format!("{:.1}", threshold + sign * width);
        for (control, flag) in [(limit(1.), "OFF"), (limit(-1.), "ON")] {
            let deck = format!(
                "Vs in 0 1\nRs in out 1k\nVc c 0 {control}\nS1 out 0 c 0 M {flag}\n\
                 .model M SW(RON=1k ROFF=1G VT={threshold} VH={width})\n"
            );
            let on = operating_point(&parse_netlist(&deck).unwrap());
            assert_eq!(on, flag == "ON", "{deck}");
        }
    }
}

#[test]
fn a_sine_crest_inside_the_first_or_a_very_short_step_latches() {
    // Damped crest at 110 ns, undamped at 56 ns, both from a phase offset.
    for control in ["SIN(0 1.02388 100k 0 1e5 77)", "SIN(0 1.0001 100k 0 0 88)"] {
        for load in ["", "\nCs out 0 1p"] {
            for limit in [None, Some(1e-7)] {
                let control = format!("Vc c 0 {control}{load}");
                assert!(
                    latched(&control, "1", 1e-6, 3e-6, limit),
                    "{control} {limit:?}"
                );
            }
        }
    }
    // The output interval spans ten cycles. The first crest is 1.00015 V.
    let control = "Vc c 0 SIN(0 1.0253390543428482 10k 0 1000 0)";
    assert!(latched(control, "1", 1e-3, 1e-3, None));
}

#[test]
fn a_transient_starts_from_the_settled_or_classified_state() {
    // The bias closes S1 through its own feedback and leaves it in band.
    let circuit = parse_netlist(
        "Vp p 0 1\nR1 p a 1k\nS1 a b a 0 M\nR2 b 0 1.5k\nCa a 0 1n\n\
         .model M SW(RON=1 ROFF=1G VT=.6 VH=.2)\n",
    )
    .unwrap();
    let trace = TransientAnalysis::new(5e-6, 1e-6)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
        .unwrap();
    let a = node(&circuit, "a");
    assert!(trace
        .voltages
        .iter()
        .all(|v| (v[a] - 1501. / 2501.).abs() < 1e-6));

    for (initial, flag, expected) in [
        (0.2, "ON", false),
        (0.5, "ON", true),
        (0.5, "OFF", false),
        (0.8, "OFF", true),
    ] {
        let circuit = parse_netlist(&format!(
            "Vs in 0 1\nRs in out 1k\nC1 c 0 1n IC={initial}\nRc c 0 1G\nS1 out 0 c 0 M {flag}\n\
             .model M SW(RON=1k ROFF=1G VT=.5 VH=.2)\n"
        ))
        .unwrap();
        let trace = TransientAnalysis::new(3e-6, 1e-6)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::UseInitialConditions)
            .unwrap();
        let on = states(&circuit, &trace.voltages[1..]);
        assert!(on.iter().all(|&on| on == expected), "{initial} {flag}");
    }

    // A zero start classifies a zero control, whatever the flag says.
    let circuit = parse_netlist(&voltage_deck(1., "ON")).unwrap();
    let trace = TransientAnalysis::new(3e-6, 1e-6)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::Zero)
        .unwrap();
    assert!(!is_on(
        trace.voltages.last().unwrap()[node(&circuit, "out")]
    ));
}

#[test]
fn the_source_text_fallback_reads_the_same_flags_and_bands() {
    // Only the text path assembles a diode without a model name.
    for deck in [voltage_deck as fn(f64, &str) -> String, current_deck] {
        for (control, flag) in [(1., "ON"), (1., "OFF"), (1.8, ""), (0.2, "ON")] {
            let text = format!("{}D1 0 in\n", deck(control, flag));
            let document = NetlistParser::new(&text).parse_document().unwrap();
            let circuit = assemble_document_with_source_fallback(&document)
                .unwrap()
                .circuit;
            let expected = control > 1.5 || (flag == "ON" && control >= 0.5);
            assert_eq!(operating_point(&circuit), expected, "{control} {flag}");
        }
    }
}

#[test]
fn compatibility_input_ignores_the_other_band_parameter() {
    let voltage = voltage_deck(1.2, "ON").replace("VH=.5", "IH=.5");
    assert!(operating_point(&parse_netlist(&voltage).unwrap()));
    let voltage = voltage_deck(0.8, "ON").replace("VH=.5", "IH=.5");
    assert!(!operating_point(&parse_netlist(&voltage).unwrap()));
}

#[test]
fn a_model_sweep_refuses_shadowed_targets_and_negative_resistance() {
    let error = |model: &str, list: &str| {
        let deck = format!(
            ".param x=1k\nVs in 0 1\nRs in out 1k\nVc c 0 2\nS1 out 0 c 0 M\n.model M {model}\n\
             .step PARAM x LIST {list}\n"
        );
        SimulationSession::from_prepared(parse_prepared_netlist(&deck).unwrap())
            .and_then(|mut session| session.run(AnalysisRequest::Infer))
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default()
    };
    for shadowed in ["CSW(VT=1 IT={x})", "CSW(VTH=1 ITH={x})", "SW(VT=1 VTH={x})"] {
        assert!(error(shadowed, "1 2").contains("not used"), "{shadowed}");
    }
    let message = error("SW(RON={x} VT=1)", "1k -1k");
    assert!(
        message.contains("RON must not be negative, got -1000"),
        "{message}"
    );
}

#[test]
fn a_decayed_sine_burst_does_not_clip_the_rest_of_the_run() {
    // The burst latches the switch in its first cycle, or belongs to an
    // unrelated source. Its crests are denormal long before the stop.
    let model = "S1 out 0 c 0 M\nVs in 0 1\nRs in out 1k\n";
    for (deck, stop) in [
        (
            "Vc c 0 SIN(0 2 100k 0 100k)\n.model M SW(RON=1k ROFF=1G VT=0 VH=1)\n",
            1e-2,
        ),
        (
            "Vc c 0 SIN(0 2 10meg 0 800k)\n.model M SW(RON=1k ROFF=1G VT=0 VH=1)\n",
            8e-4,
        ),
        (
            "Vn n 0 SIN(0 5 10meg 1u 5meg)\nRn n 0 1k\nVc c 0 PULSE(0 2 1m 1u 1u 1m 20m)\n\
             .model M SW(RON=1k ROFF=1G VT=1 VH=.2)\n",
            1.5e-3,
        ),
    ] {
        let circuit = parse_netlist(&format!("{model}{deck}")).unwrap();
        let trace = TransientAnalysis::new(stop, 1e-5)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
            .unwrap();
        assert!(
            is_on(trace.voltages.last().unwrap()[node(&circuit, "out")]),
            "{deck}"
        );
        // Quiet intervals grow far beyond one cycle of the burst.
        let last = trace
            .time_points
            .windows(2)
            .map(|t| t[1] - t[0])
            .fold(0., f64::max);
        assert!(last > 2e-6, "{deck} {last:e}");
    }
}

#[test]
fn an_enable_chain_settles_with_every_switch_its_controls_require() {
    // SB drives the enable of SA. Opening SB alone still has a solution,
    // but its 5 V control closes it again.
    let deck = "Vdd p 0 5\nSA p x en 0 M @\nSB p en p 0 M @\nRe en 0 10k\nRc x cc 100\n\
                Rb cc b 100k\nQ1 cc b e Q\nIe e 0 1m\n.model Q NPN(IS=1e-15 BF=100)\n\
                .model M SW(RON=1 VT=2.5 VH=.5)\n";
    // The first Newton trial also puts 2 V on this diode. That must not
    // close S2, even though opening SB as well would upset the chain.
    let deck = format!(
        "{deck}Id 0 d 1\nD1 d 0 DX\n.model DX D(IS=1e-15)\nVp q 0 1\nR1 q a 1k\nS2 a 0 d 0 N\n\
         .model N SW(RON=1 ROFF=1G VT=.9 VH=.5)\n"
    );
    for flag in ["", "ON"] {
        let circuit = parse_netlist(&deck.replace('@', flag)).unwrap();
        let bias = DCAnalysis::new().run(&circuit).unwrap();
        assert!((bias[node(&circuit, "a")] - 1.).abs() < 1e-5);
        assert!((bias[node(&circuit, "en")] - 5. * 1e4 / 10001.).abs() < 1e-7);
        assert!((bias[node(&circuit, "x")] - 4.999).abs() < 1e-7);
    }
}

#[test]
fn restored_flags_do_not_depend_on_the_order_of_the_cards() {
    // All controls end at 4 V, inside their bands. SA can stay open only
    // while SB, flagged ON, carries the current of the second follower.
    let sa = "SA p x2 s 0 M\n";
    let sb = "SB e2 0 0 s MN ON\n";
    for switches in [format!("{sa}{sb}"), format!("{sb}{sa}")] {
        let deck = format!(
            "Vdd p 0 5\nRs p s 1k\nS1 s x s 0 M\nRc x cc 100\nRb cc b 100k\nQ1 cc b e Q\n\
             Ie e 0 1m\n{switches}Rc2 x2 cc2 100\nRb2 cc2 b2 100k\nQ2 cc2 b2 e2 Q\nIe2 e2 0 1m\n\
             .model Q NPN(IS=1e-15 BF=100)\n.model M SW(RON=1 VT=4 VH=.5)\n\
             .model MN SW(RON=1 VT=-4 VH=.5)\n"
        );
        let circuit = parse_netlist(&deck).unwrap();
        let bias = DCAnalysis::new().run(&circuit).unwrap();
        assert!((bias[node(&circuit, "s")] - 4.).abs() < 1e-5);
        assert!(bias[node(&circuit, "x2")].abs() < 0.5, "{deck}");
    }
}

#[test]
fn an_overshoot_does_not_latch_a_pair_that_holds_itself() {
    // Only S1 must close. At its 4 V, inside every band, the cross-coupled
    // SA and SB stay open, but either one closed would hold the other.
    let lockout = "Vdd p 0 5\nRs p s 1k\nS1 s x s 0 M\nRc x cc 100\nRb cc b 100k\nQ1 cc b e Q\n\
                   Ie e 0 1m\n.model Q NPN(IS=1e-15 BF=100)\n.model M SW(RON=1 VT=4 VH=.5)\n";
    let pair = "Ra s a 100k\nRb2 s b2 100k\nSA p b2 a 0 M\nSB p a b2 0 M\n";
    for deck in [format!("{lockout}{pair}"), format!("{pair}{lockout}")] {
        let circuit = parse_netlist(&deck).unwrap();
        let bias = DCAnalysis::new().run(&circuit).unwrap();
        for name in ["s", "a", "b2"] {
            assert!(
                (bias[node(&circuit, name)] - 4.).abs() < 1e-5,
                "{name}: {deck}"
            );
        }
    }
}
