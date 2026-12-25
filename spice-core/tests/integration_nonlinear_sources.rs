//! Nonlinear behavioral sources in DC and small-signal analyses. Every
//! expected value is a closed form or comes from a bisection in this file.
use spice_core::{
    analysis::{DCAnalysis, SensitivityAnalysis, TransferFunctionAnalysis},
    engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::MNAMatrix,
    SpicError,
};

/// The conductance from every node to ground.
const GMIN: f64 = 1e-12;

fn close(actual: f64, expected: f64, error: f64) {
    assert!(
        (actual - expected).abs() <= error,
        "{actual:e} vs {expected:e}"
    );
}

fn operating_point(deck: &str) -> Result<impl Fn(&str) -> f64, SpicError> {
    let circuit = parse_netlist(deck)?;
    let voltages = DCAnalysis::new().run(&circuit)?;
    Ok(move |node: &str| real_node_value(&circuit, &voltages, node).unwrap())
}

fn bisect(mut low: f64, mut high: f64, rises: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if rises(middle) > 0.0 {
            high = middle;
        } else {
            low = middle;
        }
    }
    low
}

fn failure(deck: &str) -> String {
    match operating_point(deck) {
        Ok(_) => panic!("{deck} should fail"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn products_quotients_and_functions_follow_their_formulas() {
    let deck = "V1 a 0 2\nV2 b 0 -3\nR1 a s 1k\nVs s 0 0\n\
        B1 p 0 V={V(a)*V(b)/(1+V(a)^2)}\nR2 p 0 1k\n\
        B2 0 q I={1m*exp(V(a)/2)*sin(V(b))}\nR3 q 0 1k\n\
        B3 r 0 V=V(a) > 1 && V(b) < 0 ? min(V(a),V(b)) : max(V(a),V(b))\nR4 r 0 1k\n\
        B4 t 0 V={1meg*I(Vs)*I(Vs)*V(a,b)}\nR5 t 0 1k\n\
        B5 u 0 V={if(V(b)>0, ln(V(b)), limit(V(a)*V(a), 0, 3))}\nR6 u 0 1k\n";
    let v = operating_point(deck).unwrap();
    close(v("p"), -1.2, 1e-14);
    close(
        v("q"),
        1f64.exp() * (-3f64).sin() / (1.0 + 1e3 * GMIN),
        1e-12,
    );
    close(v("r"), -3.0, 1e-14);
    close(v("t"), 20.0, 1e-9);
    close(v("u"), 3.0, 1e-14);
}

#[test]
fn a_current_through_its_own_exponential_settles_from_any_supply() {
    // The current of a junction with a thermal voltage of 25 mV.
    for (supply, resistance) in [(0.5_f64, 1e3), (5.0, 1e3), (100.0, 10.0), (-5.0, 1e3)] {
        let v = operating_point(&format!(
            "V1 a 0 {supply}\nR1 a d {resistance}\nB1 d 0 I={{1e-14*(exp(V(d)/0.025)-1)}}\n"
        ))
        .unwrap();
        let expected = bisect(supply.min(0.0) - 1.0, supply.max(0.0) + 1.0, |x| {
            (x - supply) / resistance + 1e-14 * (x / 0.025).exp_m1() + GMIN * x
        });
        close(v("d"), expected, 1e-9);
    }
}

#[test]
fn a_current_across_an_ideal_supply_belongs_to_the_final_voltage() {
    // No node moves by 1 uV while the exponent still climbs to its value. At
    // 0.3 V the whole current is far below 1 uA.
    for supply in [0.3, 0.5, 0.7, 0.8] {
        let deck = format!(
            "V1 a 0 {supply}\nB1 a 0 I={{1e-14*(exp(V(a)/0.025)-1)}}\nH1 o 0 V1 1u\nR1 o 0 1k\n"
        );
        let v = operating_point(&deck).unwrap();
        let expected = -1e-14 * f64::exp_m1(supply / 0.025) - GMIN * supply;
        close(v("o") * 1e6 / expected, 1.0, 1e-6);
    }
}

#[test]
fn feedback_through_the_own_output_gives_the_closed_loop() {
    for (deck, expected) in [
        // An amplifier with a gain of 1e5 between two rails.
        (
            "Vp p 0 3\nB1 o 0 V={limit(1e5*(V(p)-V(o)),-12,12)}\n",
            3e5 / 100001.0,
        ),
        (
            "Vp p 0 13\nB1 o 0 V={limit(1e5*(V(p)-V(o)),-12,12)}\n",
            12.0,
        ),
        // o = 12 tanh(1e5 (10 - o) / 12) to first order in the small step.
        (
            "Vp p 0 10\nB1 o 0 V={12*tanh(1e5*(V(p)-V(o))/12)}\n",
            9.999_856_133_861_09,
        ),
        // Division and square root by feedback.
        (
            "Vx p 0 6\nVy y 0 2\nB1 o 0 V={1e6*(V(p)-V(y)*V(o))}\n",
            6e6 / 2_000_001.0,
        ),
        ("Vp p 0 0\nB1 o 0 V={cos(V(o))}\n", 0.739_085_133_215_160_6),
        // The branch current is negative at the load of 10 ohms.
        (
            "Vp p 0 0\nB1 o 0 V={10-100*I(B1)^2}\nRl o 0 10\n",
            (41f64.sqrt() - 1.0) / 2.0,
        ),
        // The start at zero has an infinite slope.
        ("Vp p 0 0\nI1 0 o 1m\nB1 o 0 I={1m*sqrt(V(o))}\n", 1.0),
        // Here two infinite slopes of opposite sign meet.
        (
            "Vp p 0 0\nI1 0 o 1m\nB1 o 0 I={1m*(2*sqrt(V(o))-sqrt(V(o)))}\n",
            1.0,
        ),
    ] {
        let v = operating_point(deck).unwrap();
        close(v("o"), expected, 1e-8);
    }
}

#[test]
fn a_regulator_settles_at_every_supply() {
    // An error amplifier of gain 1000 drives a square-law pass transistor.
    // The first points need source stepping, others an averaged Newton step.
    let mut session = SimulationSession::from_netlist(
        "* Regulator\nVin in 0 5\nVref r 0 1.2\n\
         B1 g 0 V=min(max(1000*(V(r)-V(f)),0),V(in))\nR0 g 0 1k\n\
         B2 in out I=V(g)>1 ? 0.1*(V(g)-1)^2*tanh((V(in)-V(out))/0.2) : 0\n\
         R1 out f 10k\nR2 f 0 10k\nRL out 0 100\n.dc Vin 0.25 6 0.25\n",
    )
    .unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a sweep")
    };
    assert_eq!(result.node_voltages.len(), 24);
    for (i, row) in result.node_voltages.iter().enumerate() {
        let supply = 0.25 * (i + 1) as f64;
        let v = |node| real_node_value(session.circuit(), row, node).unwrap();
        // The load current rises with the output and the transistor current falls.
        let expected = bisect(0.0, supply, |out| {
            let f = out / (2.0 + 1e4 * GMIN);
            let gate = (1000.0 * (1.2 - f)).max(0.0).min(supply);
            let drive = 0.1 * (gate - 1.0).max(0.0).powi(2);
            out * (0.01 + GMIN) + (out - f) / 1e4 - drive * ((supply - out) / 0.2).tanh()
        });
        close(v("in"), supply, 1e-12);
        close(v("out"), expected, 1e-8);
    }
}

#[test]
fn a_square_law_transistor_from_conditions_sits_in_each_region() {
    for (gate, region) in [(0.5, "off"), (3.0, "saturated"), (5.0, "linear")] {
        let v = operating_point(&format!(
            "Vd s 0 10\nVg g 0 {gate}\nR1 s d 1k\n\
             B1 d 0 I=V(g)<1 ? 0 : V(d) < V(g)-1 ? \
             2m*((V(g)-1)*V(d)-V(d)^2/2) : 1m*(V(g)-1)^2\n"
        ))
        .unwrap();
        // The node shunt adds 1 pS to every case.
        let expected = match region {
            "off" => 10.0 / (1.0 + 1e3 * GMIN),
            "saturated" => 6.0 / (1.0 + 1e3 * GMIN),
            // d² - 9 d + 10 = 0
            _ => (9.0 - 41f64.sqrt()) / 2.0,
        };
        close(v("d"), expected, 1e-8);
    }
}

#[test]
fn a_jump_takes_the_side_of_the_solution() {
    let mut session = SimulationSession::from_netlist_strict(
        "* Comparator\nV1 a 0 0\nB1 o 0 V={V(a)>=1 ? 5 : -5}\nR1 o 0 1k\n\
         B2 s 0 V={sgn(V(a)-1)}\nR2 s 0 1k\n.dc V1 0 2 0.5\n",
        "jump.cir",
    )
    .unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a sweep")
    };
    let circuit = session.circuit();
    let column = |node| {
        let rows = result.node_voltages.iter();
        rows.map(|row| real_node_value(circuit, row, node).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(column("o"), [-5.0, -5.0, 5.0, 5.0, 5.0]);
    assert_eq!(column("s"), [-1.0, -1.0, 0.0, 1.0, 1.0]);

    // No value of the output agrees with this source.
    let error = operating_point("B1 o 0 V={V(o)>1 ? 0 : 2}\nR1 o 0 1k\n").err();
    assert!(matches!(error, Some(SpicError::ConvergenceFailed { .. })));
}

#[test]
fn rounding_at_a_threshold_does_not_keep_the_iteration_running() {
    // V(a) is exactly at the threshold, and the slopes of the other sources
    // change its rounding from trial to trial.
    for threshold in [0.7, 1.1, 2.3] {
        for i in 1..=20 {
            let gain = 0.37 * f64::from(i);
            let v = operating_point(&format!(
                "V2 b 0 3\nR1 a s 1k\nVs s 0 0\nV1 a 0 {threshold}\n\
                 B1 o 0 V={{V(a)>{threshold} ? 1 : 2}}\nR2 o 0 1k\n\
                 B2 p 0 V={{V(a)*V(a)*{gain}}}\nR3 p 0 1k\n\
                 B3 q 0 V={{sin(V(a)*V(b)*{gain})}}\nR4 q 0 1k\n"
            ))
            .unwrap();
            // Either side of the threshold is right.
            assert!([1.0, 2.0].iter().any(|side| (v("o") - side).abs() < 1e-9));
            close(v("p"), threshold * threshold * gain, 1e-9);
            close(v("q"), (threshold * 3.0 * gain).sin(), 1e-9);
        }
    }
}

#[test]
fn a_trial_may_leave_the_domain_but_a_solution_may_not() {
    // Every node starts at zero, where both functions have no value.
    let v = operating_point(
        "V1 a 0 10\nR1 a b 1k\nB1 b 0 I={1m*ln(V(b))}\nB2 c 0 V={1/V(b)}\nR2 c 0 1k\n",
    )
    .unwrap();
    let expected = bisect(1.0, 10.0, |x| x - 10.0 + x.ln() + 1e3 * GMIN * x);
    close(v("b"), expected, 1e-9);
    close(v("c"), 1.0 / expected, 1e-9);

    // The output starts at zero, where the quotient has no value, and nothing
    // else moves it. The fixed points are the two square roots.
    let v = operating_point("V1 a 0 5\nB1 o 0 V={0.5*(V(o)+V(a)/V(o))}\nR1 o 0 1\n").unwrap();
    close(v("o"), 5f64.sqrt(), 1e-9);

    // The root needs 0.5 V, so a point 1 mV from the zero start has no value
    // either. With s = sqrt(V(o)-0.5), s² - s - 4.5 = 0.
    let v = operating_point("V1 a 0 5\nB1 o 0 V=sqrt(V(o)-0.5)+V(a)\nR1 o 0 1\n").unwrap();
    close(v("o"), 5.0 + 0.5 * (1.0 + 19f64.sqrt()), 1e-9);

    // The junction voltage falls over many trials in which the root has no value.
    let v = operating_point(
        "V1 a 0 5\nR1 a d 10\nB1 d 0 I={1e-14*(exp(V(d)/0.025)-1)}\n\
         B2 o 0 V={sqrt(0.79-V(d))}\nR2 o 0 1\n",
    )
    .unwrap();
    let d = bisect(0.0, 1.0, |x| {
        (x - 5.0) / 10.0 + 1e-14 * (x / 0.025).exp_m1() + GMIN * x
    });
    close(v("o"), (0.79 - d).sqrt(), 1e-7);

    for (expression, reason) in [
        ("ln(V(a)-3)", "function 'LN' has no value at -1e0"),
        ("sqrt(-V(a))", "function 'SQRT' has no value at -2e0"),
        ("5/(V(a)-2)", "division by zero"),
        ("(V(a)-4)^3", "negative base"),
        ("exp(1000*V(a))", "function 'EXP' is too large"),
    ] {
        let error = failure(&format!("V1 a 0 2\nB1 o 0 V={{{expression}}}\nR1 o 0 1k\n"));
        assert!(
            error.contains("behavioral source 'B1'") && error.contains(reason),
            "{expression}: {error}"
        );
    }
}

#[test]
fn the_first_power_keeps_the_sign_of_its_base() {
    // In a linear source and in a nonlinear one.
    let v = operating_point(
        "V1 a 0 -2\nV2 b 0 3\nB1 o 0 V=V(a)^1\nR1 o 0 1k\n\
         B2 p 0 V=V(a)^1*V(b)\nR2 p 0 1k\n",
    )
    .unwrap();
    close(v("o"), -2.0, 1e-12);
    close(v("p"), -6.0, 1e-12);
}

#[test]
fn a_source_without_a_solution_is_not_blamed_on_another_one() {
    // B1 has no solution. B2 only follows its trials.
    let error = failure(
        "V1 a 0 5\nR1 a b 1k\nB1 b 0 I={V(b)>2 ? 10m : 0}\n\
         B2 c 0 V={ln(V(b)-3)}\nR2 c 0 1\n",
    );
    assert!(
        error.contains("Convergence failed") && !error.contains("B2"),
        "{error}"
    );
}

#[test]
fn a_wrong_name_in_the_branch_not_taken_is_an_error() {
    for expression in ["2>1 ? V(a) : V(zz)", "if(0, V(zz), V(a))"] {
        let deck = format!("* Name\nV1 a 0 2\nB1 o 0 V={{{expression}}}\nR1 o 0 1\n.op\n");
        for session in [
            SimulationSession::from_netlist(&deck),
            SimulationSession::from_netlist_strict(&deck, "name.cir"),
        ] {
            let error = session
                .and_then(|mut session| session.run(AnalysisRequest::Infer).map(|_| ()))
                .unwrap_err()
                .to_string();
            assert!(error.contains("V(zz) names an unknown node"), "{error}");
        }
    }
}

#[test]
fn bounds_and_signs_are_refused_outside_behavioral_sources() {
    // ngspice gives 4 for the first parameter in its default mode.
    for (call, name) in [("limit(5,0,1)", "'LIMIT'"), ("sgn(0-3)", "'SGN'")] {
        for deck in [
            format!("* Value\n.param x={{{call}}}\nV1 a 0 {{x}}\nR1 a 0 1k\n.op\n"),
            format!("* Value\nV1 a 0 {{{call}}}\nR1 a 0 1k\n.op\n"),
        ] {
            for session in [
                SimulationSession::from_netlist(&deck),
                SimulationSession::from_netlist_strict(&deck, "value.cir"),
            ] {
                let error = session.err().expect("a refusal").to_string();
                assert!(
                    error.contains(name) && error.contains("only available in behavioral sources"),
                    "{deck}: {error}"
                );
            }
        }
    }
}

#[test]
fn functions_with_another_meaning_in_ngspice_are_refused_by_name() {
    for (call, name) in [
        ("pwr(V(a),2)", "PWR"),
        ("pwrs(V(a),2)", "PWRS"),
        ("atan2(V(a),1)", "ATAN2"),
        ("table(V(a),0,0)", "TABLE"),
        ("u(V(a))", "'U'"),
        ("uramp(V(a))", "URAMP"),
    ] {
        let deck = format!("V1 a 0 2\nB1 o 0 V={{V(a)*{call}}}\nR1 o 0 1k\n");
        assert!(failure(&deck).contains(name), "{call}");
    }
    // The same functions of numbers keep their value.
    let v = operating_point("V1 a 0 2\nB1 o 0 V={pwr(2,3)*V(a)^2}\nR1 o 0 1k\n").unwrap();
    close(v("o"), 32.0, 1e-12);
}

#[test]
fn instances_have_their_own_parameters_and_sense_branches() {
    let v = operating_point(
        "V1 a 0 2\nX1 a p square\nX2 p q square k=3\nR1 q 0 1k\n\
         .subckt square in out k=1\n\
         Vs s 0 {k}\nRs s 0 1\nB1 out 0 V={V(in)*V(in)*V(s)-I(Vs)*V(in)}\n.ends\n",
    )
    .unwrap();
    // I(Vs) = -k, apart from the shunt at its node.
    let p = 4.0 + 2.0;
    close(v("p"), p, 1e-10);
    close(v("q"), 3.0 * p * p + 3.0 * p, 1e-9);
}

#[test]
fn parameter_steps_can_change_a_linear_source_into_a_nonlinear_one() {
    let deck = "* Exponent\n.param n=1\nV1 a 0 {n+1}\nB1 o 0 V={V(a)^n}\nR1 o 0 1k\n\
        .op\n.step param n 1 4 1\n";
    let mut runs = [1, 4].map(|workers| {
        let mut session = SimulationSession::from_netlist_strict(deck, "step.cir").unwrap();
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep")
        };
        let node = session.circuit().get_node_index("o").unwrap() - 1;
        let rows = result.node_voltages.iter().map(|row| row[node]);
        rows.collect::<Vec<_>>()
    });
    assert_eq!(runs[0], runs[1]);
    for (actual, expected) in std::mem::take(&mut runs[0])
        .into_iter()
        .zip([2.0, 9.0, 64.0, 625.0])
    {
        close(actual, expected, 1e-11);
    }
}

#[test]
fn small_signal_analyses_use_the_slope_at_the_bias() {
    // V(o) = V(a)² + ln(V(a)) has the slope 2 V(a) + 1 / V(a).
    let deck = "V1 a 0 DC 2 AC 1\nB1 o 0 V={V(a)^2+ln(V(a))}\nR1 o c 1k\nC1 c 0 1u\n";
    let mut circuit = parse_netlist(deck).unwrap();
    let transfer = TransferFunctionAnalysis::new()
        .run(&mut circuit, "V1", "o")
        .unwrap();
    close(transfer.gain, 4.5, 1e-10);
    let sensitivity = SensitivityAnalysis::new().run(&mut circuit, "o").unwrap();
    let source = &sensitivity.sensitivities[0];
    assert_eq!(source.element_name, "V1");
    close(source.sensitivity, 4.5, 1e-10);

    let mut session =
        SimulationSession::from_netlist(&format!("{deck}.ac lin 1 100 100\n")).unwrap();
    let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected an AC sweep")
    };
    let pole = std::f64::consts::TAU * 100.0 * 1e-3;
    let c = results[0].voltages[session.circuit().get_node_index("c").unwrap() - 1];
    let expected = 4.5 / num_complex::Complex64::new(1.0, pole);
    assert!((c - expected).norm() < 1e-8, "{c} vs {expected}");

    // The slope of 2^V(b) by V(b) is 2 ln(2) at 1 V.
    let mut session = SimulationSession::from_netlist(
        "V1 a 0 2\nV2 b 0 DC 1 AC 1\nB1 o 0 V={V(a)^V(b)}\nR1 o 0 1k\n.ac lin 1 100 100\n",
    )
    .unwrap();
    let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected an AC sweep")
    };
    let o = results[0].voltages[session.circuit().get_node_index("o").unwrap() - 1];
    close(o.re, 2.0 * 2f64.ln(), 1e-9);
}

#[test]
fn a_small_newton_step_is_no_proof_of_a_solution() {
    // At a corner, a double root or a steep slope, trials 10 µV from zero have
    // a next step below 50 µV, but the current there is far from balanced.
    for (deck, roots) in [
        (
            "V1 a 0 3\nR1 a d 1k\nB1 d 0 I=(V(d)-sqrt(abs(V(d)*V(a))))/0.01\n",
            &[3.0][..],
        ),
        (
            "V1 a 0 -1\nR1 a d 1k\nB1 d 0 I=100*abs(V(d))*(1+V(d)/5)\n",
            &[-4.99996],
        ),
        ("V1 a 0 -1\nR1 a d 1k\nB1 d 0 I=100*abs(V(d))\n", &[]),
        ("I1 d 0 20m\nB1 d 0 I=1k*abs(V(d))\n", &[]),
        ("I1 d 0 1n\nB1 d 0 I=V(d)^2*(V(d)+5)\nR1 d 0 1g\n", &[-5.0]),
        // The error of 0.5 µA is small beside the product of slope and voltage.
        ("V1 a 0 1\nR1 a d 1meg\nB1 d 0 I=-1k*max(V(d)-0.5,0)\n", &[]),
        (
            "I1 0 d 1n\nR1 d 0 1g\nB1 d 0 I=abs(V(d)-1)*(1-V(d)/3)\n",
            &[3.0],
        ),
        // The same for the voltage of a source behind a small resistor.
        (
            "V1 a 0 1\nR1 a d 1k\nB1 w 0 V=V(d)+100*abs(V(d))\nR2 w d 1\n",
            &[],
        ),
        (
            "V1 a 0 3\nR1 a d 1k\nB1 w 0 V=sqrt(abs(V(d)*V(a)))\nR2 w d 0.01\n",
            &[3.0],
        ),
    ] {
        if let Ok(v) = operating_point(deck) {
            let d = v("d");
            assert!(roots.iter().any(|x| (d - x).abs() < 1e-6), "{deck}{d}");
        }
    }
}

#[test]
fn an_amplifier_between_its_limits_reaches_the_only_solution() {
    // From zero, the trials alternate between -5 V and -200/39 V.
    for a in [1.96, 2.0, 2.05, -1.96, -2.05] {
        let deck = format!("V1 a 0 {a}\nB1 o 0 V=limit(100*(V(a)+0.4*V(o)),-5,5)\nR1 o 0 1k\n");
        close(operating_point(&deck).unwrap()("o"), 5f64.copysign(a), 1e-9);
    }
    // The start needs the current of the input as well.
    let deck = "V1 a 0 2\nR1 a x 1k\nVs x 0 0\nR2 o 0 1k\n\
                B1 o 0 V=limit(100*(I(Vs)*1k+0.4*V(o)),-5,5)\n";
    close(operating_point(deck).unwrap()("o"), 5.0, 1e-9);
}

#[test]
fn slopes_belong_to_the_solution_and_not_to_a_limited_trial() {
    // The exponential is too small to change V(o), but its limit still holds
    // the trial of V(b) back when all node voltages have settled.
    let mut session = SimulationSession::from_netlist(
        "V1 a 0 DC 0 AC 1\nV2 b 0 40\nB1 o 0 V={V(a)*V(b)+1e-30*exp(V(b))}\nR1 o 0 1\n\
         .ac lin 1 1 1\n",
    )
    .unwrap();
    let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected an AC sweep")
    };
    let o = results[0].voltages[session.circuit().get_node_index("o").unwrap() - 1];
    close(o.re, 40.0, 1e-9);
}

#[test]
fn a_nonlinear_load_moves_a_pole_and_scales_noise_without_adding_any() {
    // 1 mA into 1 kΩ and 1 mA/V² settles at the golden ratio less one.
    let deck = "I1 0 a DC 1m\nR1 a 0 1k\nC1 a 0 1u\nB1 a 0 I={1m*V(a)^2}\n";
    let bias = (5f64.sqrt() - 1.0) / 2.0;
    let conductance = 1e-3 + 2e-3 * bias;
    let run = |directive: &str| {
        let mut session = SimulationSession::from_netlist(&format!("{deck}{directive}\n")).unwrap();
        session.run(AnalysisRequest::Infer).unwrap()
    };
    let RunOutput::PoleZero { result, .. } = run(".pz a 0 a 0 CUR POL") else {
        panic!("expected poles")
    };
    assert_eq!(result.pole_real.len(), 1);
    close(result.pole_real[0], -conductance / 1e-6, 1e-4);

    let RunOutput::Noise { results, .. } = run(".noise V(a) I1 lin 1 1u 1u") else {
        panic!("expected noise")
    };
    // Only the resistor is a source of noise. 300 K is the default.
    let thermal = (4.0 * 1.380649e-23 * 300.0 / 1e3f64).sqrt() / conductance;
    close(results[0].total_noise / thermal, 1.0, 1e-6);
}

#[test]
fn analyses_without_a_tangent_refuse_the_source_by_name() {
    let root = "V1 a 0 DC 0 AC 1 DISTOF1 1\nB1 o 0 V={sqrt(V(a))}\nR1 o 0 1k\n";
    let mut circuit = parse_netlist(root).unwrap();
    let error = TransferFunctionAnalysis::new().run(&mut circuit, "V1", "o");
    let error = error.unwrap_err().to_string();
    assert!(error.contains("'B1'") && error.contains("infinite slope"));
    let error = SensitivityAnalysis::new().run(&mut circuit, "o");
    assert!(error.unwrap_err().to_string().contains("infinite slope"));
    // The matrix alone has no bias to linearize at.
    let error = MNAMatrix::stamp_dc(&circuit).solve_dc().unwrap_err();
    assert!(error.to_string().contains("needs a DC operating point"));

    for (directive, reason) in [
        (".ac lin 1 1 1", "infinite slope"),
        (".noise V(o) V1 lin 1 1 1", "infinite slope"),
        (".pz a 0 o 0 VOL PZ", "infinite slope"),
        (
            ".disto lin 1 1 2",
            "does not support nonlinear element 'B1'",
        ),
    ] {
        let mut session = SimulationSession::from_netlist(&format!("{root}{directive}\n")).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains(reason), "{directive}: {error}");
    }
    let timed = parse_netlist("V1 a 0 AC 1\nB1 o 0 V={TIME*V(a)^2}\nR1 o 0 1k\n").unwrap();
    let error = spice_core::analysis::ACAnalysis::new(1.0, 1.0, 1).run(&timed);
    assert!(error.unwrap_err().to_string().contains("TIME-dependent"));
}
