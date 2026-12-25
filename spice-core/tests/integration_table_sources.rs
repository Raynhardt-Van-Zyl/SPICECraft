//! `VALUE` and `TABLE` forms of E and G sources, and `table()` and `pwl()` in
//! behavioral sources. Every expected value is a closed form.
use spice_core::{
    analysis::{SensitivityAnalysis, TransferFunctionAnalysis, TransientResult},
    engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession},
    parser::{netlist_warnings, parse_netlist},
    SpicError,
};

const FILE: &str = "t.cir";

fn close(actual: f64, expected: f64, error: f64) {
    assert!(
        (actual - expected).abs() <= error,
        "{actual:e} vs {expected:e}"
    );
}

/// Import a deck in the strict and in the default mode.
fn import(deck: &str) -> [Result<SimulationSession, SpicError>; 2] {
    [
        SimulationSession::from_netlist_strict(deck, FILE),
        SimulationSession::from_netlist(deck),
    ]
}

fn sessions(deck: &str) -> [SimulationSession; 2] {
    import(deck).map(|session| session.unwrap_or_else(|error| panic!("{error}\n{deck}")))
}

/// The operating point of a deck, after a check that both modes agree.
fn operating_point(cards: &str) -> impl Fn(&str) -> f64 {
    let deck = format!("* t\n{cards}\n.op\n.end\n");
    let [strict, default] = sessions(&deck).map(|mut session| {
        let RunOutput::OperatingPoint { voltages, .. } = session
            .run(AnalysisRequest::Infer)
            .unwrap_or_else(|error| panic!("{error}\n{deck}"))
        else {
            panic!("expected an operating point")
        };
        (session, voltages)
    });
    assert_eq!(strict.1, default.1, "{deck}");
    let (session, voltages) = strict;
    move |node| real_node_value(session.circuit(), &voltages, node).unwrap()
}

/// The refusals of a deck: strict and default mode.
fn refusals(deck: &str) -> [String; 2] {
    import(deck).map(|session| match session {
        Ok(_) => panic!("accepted\n{deck}"),
        Err(error) => error.to_string(),
    })
}

fn infer(deck: &str) -> (SimulationSession, RunOutput) {
    let [mut session, _] = sessions(deck);
    let output = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{error}\n{deck}"));
    (session, output)
}

#[test]
fn every_way_to_write_value_gives_the_same_source() {
    for card in [
        "E1 o 0 VALUE={V(a)*V(a)+gain}",
        "E1 o 0 VALUE = {V(a)*V(a) + gain}",
        "E1 o 0 value {V(a)*V(a)+gain}",
        "E1 o 0 VALUE\n+ = { V(a) * V(a)\n+ + gain }",
        "E1 o 0 VALUE='V(a)*V(a)+gain'",
        "E1 o 0 VALUE = 'V(a)*V(a) + gain'",
        "E1 o 0 VALUE 'V(a)*V(a) + gain'",
        "E1 o 0 VALUE=V(a)*V(a) + gain",
        "E1 o 0 VALUE = (V(a)*V(a) + gain)",
        "E1 o 0 VALUE={V(a)*V(a)} + gain",
        "E1 o 0 VOL={V(a)*V(a)+gain}",
        "E1 o 0 Vol = 'V(a)*V(a) + gain'",
        "E1 o 0 VOL=V(a)*V(a)+gain ; a comment",
        "E1 (o 0) VALUE={V(a)*V(a)+gain}",
        "E1 (o,0) VALUE={V(a,0)*V(a, 0)+gain}",
        "G1 0 o VALUE={(V(a)*V(a)+gain)/1k}",
        "G1 0 o CUR='(V(a)*V(a) + gain)/1k'",
        "G1 0 o CUR = {(V(a)*V(a) + gain)/1k}",
    ] {
        let v = operating_point(&format!(".param gain=1\nV1 a 0 3\nR1 o 0 1k\n{card}"));
        close(v("o"), 10.0, 1e-7);
    }
    // A constant and a source that is linear in the circuit quantities.
    let v = operating_point(
        "V1 a 0 3\nE1 o 0 VALUE={5}\nR1 o 0 1k\nG1 0 p VALUE={2m*V(a)-1m}\nR2 p 0 1k",
    );
    close(v("o"), 5.0, 1e-7);
    close(v("p"), 5.0, 1e-7);
}

#[test]
fn every_way_to_write_a_table_gives_the_same_points() {
    for table in [
        "TABLE {V(a)} = (0,0) (1,10) (2,12)",
        "TABLE {V(a)} (0,0) (1,10) (2,12)",
        "TABLE {V(a)}=(0,0)(1,10)(2,12)",
        "TABLE{V(a)} = (0,0) (1,10) (2,12)",
        "table = {V(a)} (0,0) (1,10) (2,12)",
        "TABLE 'V(a)' = (0,0) (1,10) (2,12)",
        "TABLE {V(a)} = (0 0) (1 10) (2 12)",
        "TABLE {V(a)} = (0,0), (1,10), (2,12)",
        "TABLE {V(a)} = ( 0 , 0 ) ( 1 , 10 ) ( 2 , 12 )",
        "TABLE {V(a)} = 0,0 1,10 2,12",
        "TABLE {V(a)} = 0 0 1 10 2 12",
        "TABLE {V(a)} = ((0,0) (1,10) (2,12))",
        "TABLE {V(a)} = (0,0,1,10,2,12)",
        "TABLE\n+ {V(a)}\n+ = (0,0)\n+ (1,10)\n+ (2,\n+ 12)",
        "TABLE {V(a)} = (0,0) ({unit},{10*unit}) ('2*unit',12)",
        "TABLE {V(a)} = (0,0) (unit,10) (2k,12k)",
    ] {
        let mut points = vec![(-3.0, 0.0), (0.0, 0.0), (0.25, 2.5), (1.0, 10.0)];
        if !table.contains("2k") {
            points.extend([(1.5, 11.0), (2.0, 12.0), (7.0, 12.0)]);
        }
        for (a, o) in points {
            for source in ["E1 o 0", "G1 0 p"] {
                let v = operating_point(&format!(
                    ".param unit=1\nV1 a 0 {a}\n{source} {table}\nR1 o 0 1k\nR2 p 0 1"
                ));
                let node = if source.starts_with('E') { "o" } else { "p" };
                close(v(node), o, 1e-7);
            }
        }
    }
}

#[test]
fn table_is_constant_outside_and_pwl_goes_on() {
    for (a, table, pwl) in [
        (-1.0, 0.0, -10.0),
        (0.0, 0.0, 0.0),
        (0.5, 5.0, 5.0),
        (1.0, 10.0, 10.0),
        (1.5, 11.0, 11.0),
        (3.0, 12.0, 14.0),
    ] {
        let v = operating_point(&format!(
            "V1 a 0 {a}\nR1 o 0 1k\nR2 p 0 1k\nR3 q 0 1k\nR4 r 0 1k\n\
             B1 o 0 V=table(V(a),0,0,1,10,2,12)\nB2 p 0 V={{pwl(V(a), 0,0, 1,10, 2,12)}}\n\
             B3 q 0 V=table({a},0,0,1,10,2,12)\nE4 r 0 VALUE={{1+2*TABLE(V(a)*1, 0,0, 1,10, 2,12)}}"
        ));
        close(v("o"), table, 1e-7);
        close(v("p"), pwl, 1e-7);
        close(v("q"), table, 1e-7);
        close(v("r"), 1.0 + 2.0 * table, 1e-7);
    }
}

#[test]
fn a_jump_belongs_to_the_segment_on_its_right() {
    for (a, expected) in [
        (0.0, 3.0),
        (0.999, 3.0),
        (1.0, 10.0),
        (1.5, 9.0),
        (4.0, 8.0),
    ] {
        let v = operating_point(&format!(
            "V1 a 0 {a}\nR1 o 0 1k\nR2 p 0 1k\n\
             E1 o 0 TABLE {{V(a)}} = (0,3) (1,3) (1,10) (2,8)\n\
             B2 p 0 V=table(V(a),0,3,1,3,1,10,2,8)"
        ));
        close(v("o"), expected, 1e-7);
        close(v("p"), expected, 1e-7);
    }
}

#[test]
fn a_table_in_a_loop_settles_at_its_only_solution() {
    // A resistor feeds a load of three segments: 1 mA at 1 V, 1.5 mA at 2 V
    // and 10 mA at 3 V. V + 1k I(V) crosses each supply once.
    let deck = |supply: f64| {
        format!("V1 s 0 {supply}\nR1 s d 1k\nG1 d 0 TABLE {{V(d)}} = (0,0) (1,1m) (2,1.5m) (3,10m)")
    };
    for (supply, d) in [
        (-2.0, -2.0),
        (1.0, 0.5),
        (2.0, 1.0),
        (2.75, 1.5),
        (3.5, 2.0),
        (13.0, 3.0),
        (15.0, 5.0),
    ] {
        close(operating_point(&deck(supply))("d"), d, 1e-6);
    }
    // An amplifier between its rails with feedback.
    for (a, o) in [
        (0.1, 1.0 / 1.001),
        (-0.1, -1.0 / 1.001),
        (3.0, 12.0),
        (-3.0, -12.0),
    ] {
        let v = operating_point(&format!(
            "V1 a 0 {a}\nE1 o 0 TABLE {{V(a)-V(n)}} = (-1.2m,-12) (1.2m,12)\n\
             R1 o n 9k\nR2 n 0 1k"
        ));
        close(v("o"), o, 1e-6);
    }
}

#[test]
fn the_branch_of_the_card_serves_other_sources_and_probes() {
    let deck = "V1 a 0 2\nE1 o 0 VALUE={V(a)^2}\nR1 o 0 1k\n\
        F1 0 f E1 -1\nR2 f 0 1k\nH1 h 0 E1 -2k\nR3 h 0 1k\nB1 b 0 V={I(E1)*1k}\nR4 b 0 1k\n\
        X1 a u v cell\nR5 u 0 1k\nR6 v 0 1k\n\
        .subckt cell in out sense\nE1 out 0 TABLE {V(in)} = (0,0) (4,20)\nF1 0 sense E1 -1\n.ends";
    let v = operating_point(deck);
    for (node, expected) in [
        ("f", 4.0),
        ("h", 8.0),
        ("b", -4.0),
        ("u", 10.0),
        ("v", 10.0),
    ] {
        close(v(node), expected, 1e-6);
    }
    let (_, output) = infer(&format!(
        "* t\n{deck}\n.tran 1u 10u\n.meas tran root max I(E1)\n.meas tran cell max I(X1.E1)\n.end\n"
    ));
    let RunOutput::Measurements { results, .. } = output else {
        panic!("expected measurements")
    };
    for (result, expected) in results.iter().zip([-4e-3, -10e-3]) {
        close(result.value, expected, 1e-9);
    }
}

#[test]
fn instances_use_their_own_parameters_and_nodes() {
    let v = operating_point(
        "V1 a 0 3\nX1 a p cell\nX2 a q cell PARAMS: top=4 gain=2\nR1 p 0 1k\nR2 q 0 1k\n\
         .subckt cell in out PARAMS: top=2 gain=1\n\
         Rn n 0 1k\nG1 0 n VALUE={gain*V(in)*V(in)/1k}\n\
         E1 out 0 TABLE {V(n)/9} =\n+ (0,0) ({top/2},{10*gain})\n+ ({top},40)\n.ends",
    );
    // X1 reads 1 V at its corner. X2 reads 2 V at its corner.
    close(v("p"), 10.0, 1e-5);
    close(v("q"), 20.0, 1e-5);
}

#[test]
fn a_parameter_sweep_moves_points_and_gains() {
    let deck = "* t\n.param k=1\nV1 a 0 3\nE1 o 0 TABLE {V(a)} = (0,0) ({k},8) (4,0)\nR1 o 0 1k\n\
        E2 p 0 VALUE={k*V(a)^2}\nR2 p 0 1k\n.op\n.step param k 1 3 1\n.end\n";
    for workers in [1, 4] {
        let [mut session, _] = sessions(deck);
        session.set_sweep_workers(workers).unwrap();
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep")
        };
        let node = |name| session.circuit().get_node_index(name).unwrap() - 1;
        let (o, p) = (node("o"), node("p"));
        for (row, k) in result.node_voltages.iter().zip([1.0, 2.0, 3.0]) {
            close(row[o], 8.0 / (4.0 - k), 1e-7);
            close(row[p], 9.0 * k, 1e-7);
        }
        assert_eq!(result.node_voltages.len(), 3);
    }
    // The points of one trial are out of order.
    let deck = deck.replace("k 1 3 1", "k 3 5 1");
    let [mut session, _] = sessions(&deck);
    let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
    assert!(error.contains("sort the points"), "{error}");
}

#[test]
fn a_dc_sweep_follows_the_points() {
    let (session, output) = infer(
        "* t\nV1 a 0 0\nE1 o 0 TABLE {V(a)} = (-1,2) (0,0) (1,3)\nR1 o 0 1k\n\
         .dc V1 -2 2 0.25\n.end\n",
    );
    let RunOutput::DcSweep { result, .. } = output else {
        panic!("expected a DC sweep")
    };
    assert_eq!(result.node_voltages.len(), 17);
    for (index, row) in result.node_voltages.iter().enumerate() {
        let a = -2.0 + 0.25 * index as f64;
        let expected = if a < 0.0 {
            2.0 * (-a).min(1.0)
        } else {
            3.0 * a.min(1.0)
        };
        let actual = real_node_value(session.circuit(), row, "o").unwrap();
        close(actual, expected, 1e-7);
    }
}

#[test]
fn small_signal_analyses_use_the_segment_of_the_bias() {
    // At a corner the segment on the right counts, and outside the slope is 0.
    for (bias, slope) in [
        (-1.0, 0.0),
        (0.0, 10.0),
        (0.5, 10.0),
        (1.0, 2.0),
        (1.5, 2.0),
        (2.0, 0.0),
    ] {
        let deck = format!(
            "* t\nV1 a 0 DC {bias} AC 1\nE1 o 0 TABLE {{V(a)}} = (0,0) (1,10) (2,12)\n\
             R1 o c 1k\nC1 c 0 1u\nG1 0 q VALUE={{1m*table(V(a),0,0,1,10,2,12)}}\nR2 q 0 1k\n"
        );
        let (session, output) = infer(&format!("{deck}.ac lin 1 100 100\n.end\n"));
        let RunOutput::Ac { results, .. } = output else {
            panic!("expected an AC sweep")
        };
        let value = |node| results[0].voltages[session.circuit().get_node_index(node).unwrap() - 1];
        let pole = num_complex::Complex64::new(1.0, std::f64::consts::TAU * 0.1);
        assert!((value("c") - slope / pole).norm() < 1e-7, "{bias}");
        assert!((value("q") - slope).norm() < 1e-7, "{bias}");

        let mut circuit = parse_netlist(&deck).unwrap();
        let transfer = TransferFunctionAnalysis::new().run(&mut circuit, "V1", "o");
        close(transfer.unwrap().gain, slope, 1e-7);
        let sensitivity = SensitivityAnalysis::new().run(&mut circuit, "o").unwrap();
        let source = &sensitivity.sensitivities[0];
        assert_eq!(source.element_name, "V1");
        close(source.sensitivity, slope, 1e-7);
    }
}

#[test]
fn a_table_load_moves_a_pole_and_scales_noise() {
    // 3 mA into 1 kΩ and a table with 2 mS around 1 V.
    let deck = "* t\nI1 0 a DC 3m\nR1 a 0 1k\nC1 a 0 1u\nG1 a 0 TABLE {V(a)} = (0,0) (2,4m)\n";
    let (_, output) = infer(&format!("{deck}.pz a 0 a 0 CUR POL\n.end\n"));
    let RunOutput::PoleZero { result, .. } = output else {
        panic!("expected poles")
    };
    assert_eq!(result.pole_real.len(), 1);
    close(result.pole_real[0], -3000.0, 1e-3);
    let (_, output) = infer(&format!("{deck}.noise V(a) I1 lin 1 1u 1u\n.end\n"));
    let RunOutput::Noise { results, .. } = output else {
        panic!("expected noise")
    };
    let thermal = (4.0 * 1.380649e-23 * 300.0 / 1e3f64).sqrt() / 3e-3;
    close(results[0].total_noise / thermal, 1.0, 1e-6);
}

#[test]
fn distortion_refuses_the_card_by_its_name() {
    for card in [
        "E1 o 0 VALUE={V(a)^2}",
        "E1 o 0 TABLE {V(a)} = (0,0) (1,10)",
    ] {
        let [mut session, _] = sessions(&format!(
            "* t\nV1 a 0 DC 0.5 DISTOF1 1\n{card}\nR1 o 0 1k\n.disto lin 1 1 2\n.end\n"
        ));
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains("nonlinear element 'E1'"), "{error}");
    }
}

fn transient(cards: &str, directive: &str) -> (SimulationSession, TransientResult) {
    let (session, output) = infer(&format!("* t\n{cards}\n{directive}\n.end\n"));
    let RunOutput::Transient { result, .. } = output else {
        panic!("expected a transient run")
    };
    (session, result)
}

fn trace(run: &(SimulationSession, TransientResult), node: &str) -> Vec<(f64, f64)> {
    run.1
        .node_voltage(run.0.circuit().get_node_index(node).unwrap())
}

/// The voltage of an RC circuit whose input starts to rise with this slope.
fn ramp(time: f64, slope: f64, constant: f64) -> f64 {
    let time = time.max(0.0);
    slope * (time + constant * (-time / constant).exp_m1())
}

#[test]
fn an_rc_circuit_follows_the_corners_of_a_table() {
    // V(a) = 1 V/ms. The table has corners at 0.3 ms and 0.7 ms.
    let run = transient(
        "V1 a 0 PWL(0 0 1m 1)\nE1 o 0 TABLE {V(a)} = (0,0) (0.3,3) (0.7,2)\n\
         R1 o c 1k\nC1 c 0 50n",
        ".tran 2u 1m",
    );
    let constant = 50e-6;
    let (o, c) = (trace(&run, "o"), trace(&run, "c"));
    assert!(o.len() > 100);
    for (&(time, o), &(_, c)) in o.iter().zip(&c) {
        let expected = if time < 0.3e-3 {
            1e4 * time
        } else {
            (3.75 - 2.5e3 * time).max(2.0)
        };
        close(o, expected, 1e-7);
        let expected = ramp(time, 1e4, constant) - ramp(time - 0.3e-3, 1.25e4, constant)
            + ramp(time - 0.7e-3, 2.5e3, constant);
        close(c, expected, 2e-3);
    }
}

#[test]
fn a_transient_run_finds_the_time_of_a_jump_in_a_table() {
    // The input crosses the jump at 0.4567 ms, between two samples.
    for source in [
        "E1 o 0 TABLE {V(a)} = (0,1) (0.4567,1) (0.4567,5)",
        "B1 o 0 V=table(V(a),0,1,0.4567,1,0.4567,5)",
        "B1 o 0 V=table(TIME*1k,0,1,0.4567,1,0.4567,5)",
        "B1 o 0 V=pwl(TIME*1k,0,1,0.4567,1,0.4567,5,2,5)",
    ] {
        let run = transient(
            &format!("V1 a 0 PWL(0 0 1m 1)\n{source}\nR1 o c 1k\nC1 c 0 50n"),
            ".tran 10u 1m",
        );
        let o = trace(&run, "o");
        let after = o.iter().position(|&(_, o)| o > 3.0).unwrap();
        assert!(o[after].0 - o[after - 1].0 < 1e-8, "{source}");
        close(o[after].0, 0.4567e-3, 1e-8);
        for (time, c) in trace(&run, "c") {
            let expected = 1.0 - 4.0 * (-(time - 0.4567e-3).max(0.0) / 50e-6).exp_m1();
            close(c, expected, 5e-3);
        }
    }
}

#[test]
fn an_expression_card_before_the_first_device_is_no_title() {
    // This line has no number and fewer fields than an ordinary E card.
    let deck = "Eamp out ref VALUE={V(a)*V(a)}\nV1 a 0 3\nR1 out 0 1k\nR2 ref 0 1k\n.op\n.end\n";
    let deck = format!("* t\n{deck}");
    for mut session in sessions(&deck) {
        let RunOutput::OperatingPoint { voltages, .. } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected an operating point")
        };
        let value = |node| real_node_value(session.circuit(), &voltages, node).unwrap();
        close(value("out") - value("ref"), 9.0, 1e-7);
    }
}

#[test]
fn cards_with_a_fault_name_the_line_and_the_field() {
    // Card, line of the fault, field and reason.
    for (card, line, field, reason) in [
        (
            "G1 0 o VOL={V(a)}",
            4,
            "VOL",
            "write VALUE or CUR on this card",
        ),
        (
            "E1 o 0 cur='V(a)'",
            4,
            "cur",
            "write VALUE or VOL on this card",
        ),
        ("E1 o 0 VALUE=", 4, "VALUE", "the expression is missing"),
        ("E1 o 0 VALUE=''", 4, "VALUE", "the expression is missing"),
        ("E1 o 0 VALUE={}", 4, "{}", "invalid expression"),
        ("E1 o 0 VALUE={V(a)*}", 4, "{V(a)*}", "invalid expression"),
        (
            "E1 o 0 VALUE={V(a)}\n+ {1}",
            5,
            "{1}",
            "unexpected text after the expression",
        ),
        (
            "E1 o 0 VALUE={V(a)} m=2",
            4,
            "m=2",
            "unexpected text after the expression",
        ),
        (
            "E1 o 0 VALUE='V(a)' TC1=0",
            4,
            "TC1=0",
            "unexpected text after the expression",
        ),
        (
            "E1 o 0 VALUE='V(a)' +1",
            4,
            "+1",
            "unexpected text after the expression",
        ),
        (
            "E1 o 0 VALUE={nosuch*V(a)}",
            4,
            "{nosuch*V(a)}",
            "unknown global parameter 'NOSUCH'",
        ),
        (
            "E1 o 0 VALUE='V(a)",
            4,
            "'V(a)",
            "missing the closing quote",
        ),
        (
            "E1 o 0 TABLE V(a) = (0,0) (1,1)",
            4,
            "TABLE",
            "write the input of the table in braces",
        ),
        (
            "E1 o 0 TABLE V(a, 0) =(0,0) (1,1)",
            4,
            "TABLE",
            "write the input of the table in braces",
        ),
        (
            "E1 o 0 TABLE i(V1)=(0,0) (1,1)",
            4,
            "TABLE",
            "write the input of the table in braces",
        ),
        (
            "E1 o 0 TABLE '' = (0,0) (1,1)",
            4,
            "TABLE",
            "the expression is missing",
        ),
        (
            "E1 o 0 TABLE {V(a)}",
            4,
            "TABLE",
            "the table needs at least two points",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,3)",
            4,
            "3",
            "the table needs at least two points",
        ),
        (
            "E1 o 0 TABLE {V(a)} = 0,0\n+ 1,1 2",
            5,
            "2",
            "the table has 5 values, write pairs",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (2,1)\n+ (1,5)",
            5,
            "1",
            "the table input 1e0 comes after 2e0, sort the points",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,1e400)",
            4,
            "1e400",
            "the table cannot use this value: ",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,{1/0})",
            4,
            "{1/0}",
            "the table cannot use this value: ",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,x)",
            4,
            "x",
            "the table cannot use this value: ",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,{V(a)})",
            4,
            "{V(a)}",
            "the table cannot use this value: ",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,{sgn(2)})",
            4,
            "{sgn(2)}",
            "the table cannot use this value: ",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,2+3)",
            4,
            "2+3",
            "write this value of the table in braces",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,-1e308) (1,1e308)",
            4,
            "1",
            "the table has no finite slope between 0e0 and 1e0",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1) (3,4) 5",
            4,
            "1",
            "a point of the table needs two values",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) 1 (3,4) 5",
            4,
            "1",
            "a point of the table needs two values",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,,2)",
            4,
            ",",
            "a value of the table is missing before ','",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (,2)",
            4,
            ",",
            "a value of the table is missing before ','",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) ()",
            4,
            ")",
            "a value of the table is missing before ')'",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,2,)",
            4,
            ")",
            "a value of the table is missing before ')'",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,2) , ",
            4,
            ",",
            "a value of the table is missing after ','",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,2))",
            4,
            ")",
            "the table has an unmatched ')'",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,2",
            4,
            "(",
            "the table lacks a closing ')'",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,'2)",
            4,
            "'2)",
            "the table lacks a closing quote or '}'",
        ),
        (
            "E1 o 0 TABLE {V(a)} = (0,0) (1,2) m=2",
            4,
            "m=2",
            "unexpected text after the table points",
        ),
        (
            "B1 o 0 V=table(V(a))",
            4,
            "table(V(a))",
            "the table needs at least two points",
        ),
        (
            "B1 o 0 V=1+table(V(a),1)",
            4,
            "1",
            "the table has 1 values, write pairs",
        ),
        (
            "B1 o 0 V=table(V(a),0,0,\n+ 2,1, 1,5)",
            5,
            "1",
            "the table input 1e0 comes after 2e0, sort the points",
        ),
        (
            "B1 o 0 V={pwl(V(a),0,0,1,1,2)}",
            4,
            "2",
            "the table has 5 values, write pairs",
        ),
        (
            "B1 o 0 V=pwl(V(a),0,0,1,1,1,2)",
            4,
            "1",
            "the table pwl() cannot start or end with a jump",
        ),
        (
            "B1 o 0 V=table(V(a),0,0,1,V(a))",
            4,
            "V(a)",
            "the points of a table must be constant",
        ),
        (
            "B1 o 0 V=table(V(a),0,0,1,TIME)",
            4,
            "TIME",
            "the points of a table must be constant",
        ),
        (
            "B1 o 0 V=table(V(a),0,0,1,1/0)",
            4,
            "1/0",
            "a point of the table has no finite value",
        ),
        (
            "E1 o 0 VALUE={table(V(a),0,0,-1,3)}",
            4,
            "-1",
            "the table input -1e0 comes after 0e0, sort the points",
        ),
        (
            "E1 o 0 TABLE {pwl(V(a),2,2,1,1)} = (0,0) (1,1)",
            4,
            "1",
            "the table input 1e0 comes after 2e0, sort the points",
        ),
    ] {
        let deck = format!("* t\nV1 a 0 1\nR1 o 0 1k\n{card}\n.op\n.end\n");
        let [strict, default] = refusals(&deck);
        let message = format!("{FILE}:{line}: '{field}' on '{}': {reason}", &card[..2]);
        assert!(strict.contains(&message), "{message}\n{strict}");
        assert!(default.contains(reason), "{reason}\n{default}");
        assert!(default.contains(&format!("'{}'", &card[..2])), "{default}");
        // The default mode names the line of every table with a fault.
        if reason.contains(" table ") {
            assert!(default.ends_with(&format!("(line {line})")), "{default}");
        }
    }
}

#[test]
fn a_fault_in_a_definition_is_found_at_the_call() {
    let deck = |call: &str, card: &str| {
        format!(
            "* t\nV1 a 0 1\nR1 o 0 1k\n{call}\n.subckt cell in out PARAMS: x=2\n{card}\n.ends\n.op\n.end\n"
        )
    };
    let table = "E1 out 0 TABLE {V(in)} = (0,0) (1,1) ({x},2)";
    sessions(&deck("X1 a o cell", table));
    for card in [table, "B1 out 0 V=table(V(in),0,0,1,1,{x},2)"] {
        // The definition holds. This caller breaks the order.
        let [strict, default] = refusals(&deck("X1 a o cell x=0.5", card));
        let reason = "the table input 5e-1 comes after 1e0, sort the points";
        let field = format!(
            "{FILE}:6: .SUBCKT cell: '{{x}}' on '{}': {reason}",
            &card[..2]
        );
        assert!(
            strict.contains(&field) && strict.contains("X1."),
            "{strict}"
        );
        assert!(default.contains(reason), "{default}");
        assert!(default.ends_with("(line 6)"), "{default}");
    }
    // The defaults of the definition hide a global parameter.
    sessions(&deck("X1 a o cell\n.param x=0.5", table));
    // Another table with another fault is not the reason.
    let faults = "E1 o 0 TABLE {V(a)} = 0 0 1\nE2 o 0 TABLE {V(a)} = (1,0) (0,1)";
    let [_, default] = refusals(&deck(faults, table));
    assert!(default.ends_with("write pairs (line 4)"), "{default}");
    // Only the number of values is known without the parameter.
    let odd = "E1 out 0 TABLE {V(in)} = 0 0 1 1 {x}";
    let [strict, _] = refusals(&deck("X1 a o cell", odd));
    assert!(strict.contains("the table has 5 values"), "{strict}");
    // A deck may include a library without calling a definition with a fault.
    for card in [odd, table, "G1 out 0 VALUE={nosuch*V(in)} m=2"] {
        sessions(&deck("R2 a 0 1", card));
    }
}

#[test]
fn nodes_and_gains_with_these_names_keep_their_meaning() {
    for card in [
        "E1 o 0 value 0 5",
        "E1 o 0 table 0 5",
        "E1 o 0 vol 0 {5}",
        "E1 o 0 table cur 5",
        "E1 o 0 table vin 5",
    ] {
        let v = operating_point(&format!(
            "V1 a 0 1\nR1 value a 1\nR2 table a 1\nR3 vol a 1\nR4 cur 0 1\nR6 vin 0 1\nR5 o 0 1k\n{card}"
        ));
        close(v("o"), 5.0, 1e-7);
    }
    let v = operating_point("V1 table 0 2\nB1 o 0 V=V(table)*V(table,0)\nR1 o 0 1k");
    close(v("o"), 4.0, 1e-7);
    // The name of a probe is no call.
    for error in refusals("* t\nV1 a 0 1\nB1 o 0 V=V(table(1))\nR1 o 0 1k\n.op\n.end\n") {
        assert!(!error.contains("the table"), "{error}");
    }
}

#[test]
fn unclear_powers_in_these_cards_are_refused_or_reported() {
    for (card, power) in [
        ("E1 o 0 VALUE={V(a)^2^3}", "V(a)^2^3"),
        ("E1 o 0 TABLE {V(a)^2^3} = (0,0) (1,1)", "V(a)^2^3"),
        ("E1 o 0 TABLE {V(a)} = (0,0) (1,{2^1^2})", "2^1^2"),
    ] {
        let deck = format!("* t\nV1 a 0 1\n{card}\nR1 o 0 1k\n.op\n.end\n");
        let message = format!("{FILE}:3: unclear power '{power}'");
        let [strict, default] = import(&deck);
        let strict = strict.err().expect(card).to_string();
        assert!(strict.contains(&message), "{strict}");
        assert!(default.is_ok());
        let warnings = netlist_warnings(&deck, FILE);
        assert!(
            warnings.iter().any(|text| text.contains(&message)),
            "{warnings:?}"
        );
    }
}

#[test]
fn a_deep_nest_of_tables_is_refused_without_a_long_search() {
    let depth = 50_000;
    let deck = format!(
        "* t\nV1 a 0 1\nB1 o 0 V={}1{}\nR1 o 0 1k\n",
        "table(".repeat(depth),
        ",0,0,1,1)".repeat(depth)
    );
    let start = std::time::Instant::now();
    refusals(&deck);
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn tables_and_pwl_are_refused_in_parameters() {
    for name in ["table", "pwl"] {
        for card in ["R2 a 0 {CALL}", ".param k={CALL}", "E1 b 0 a 0 {CALL}"] {
            let call = format!("{name}(1,0,0,2,4)");
            let card = card.replace("CALL", &call);
            for error in refusals(&format!("* t\nV1 a 0 1\nR1 a b 1k\n{card}\n.op\n.end\n")) {
                assert!(error.to_lowercase().contains(name), "{card}: {error}");
            }
        }
    }
}

#[test]
fn a_long_table_stays_within_the_size_of_an_expression() {
    let points = |count: usize| {
        let points = (0..count).map(|x| format!("({x},{})", x * x));
        points.collect::<Vec<_>>().join("\n+ ")
    };
    let deck = |count| {
        format!(
            "V1 a 0 500.5\nE1 o 0 TABLE {{V(a)}} = {}\nR1 o 0 1k",
            points(count)
        )
    };
    close(operating_point(&deck(1000))("o"), 250500.5, 1e-3);
    for error in refusals(&format!("* t\n{}\n.op\n.end\n", deck(1100))) {
        assert!(error.contains("4096"), "{error}");
    }
}
