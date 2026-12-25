use super::{compare, ngspice, real_node_value, AnalysisRequest, RunOutput, SimulationSession};

fn run(deck: &str, directive: &str) -> (SimulationSession, RunOutput) {
    let input = format!("{deck}{directive}\n");
    let mut session = SimulationSession::from_netlist_strict(&input, "nonlinear.cir").unwrap();
    let output = session.run(AnalysisRequest::Infer).unwrap();
    (session, output)
}

/// Every supported function with a meaning that does not depend on the
/// compatibility mode of ngspice. `limit` and `if` need the PSPICE mode there.
const EXPRESSIONS: [&str; 24] = [
    "V(a)*V(b)*I(Vs)",
    "V(a)/V(b)",
    "V(a)^2-V(b)^3",
    "abs(V(a))^1.5",
    "V(b)^V(a)",
    "exp(V(a))",
    "ln(V(a)+V(b))",
    "log(V(a)+V(b))",
    "log10(V(a)+V(b))",
    "sqrt(V(a)+V(b))",
    "abs(V(a))",
    "sin(V(a)*V(b))",
    "cos(V(a))",
    "tan(V(a)/2)",
    "atan(V(a)*V(a)*V(a))",
    "sinh(V(a))+cosh(V(a))",
    "tanh(V(a))",
    "min(V(a),V(b)/6)",
    "max(V(a)*V(a),V(b)/2)",
    "sgn(V(a))",
    "V(a)>0 ? V(b)*V(a) : V(a)<-1 ? 7 : V(b)",
    "(V(a)>=1)+2*(V(a)<0)+4*(V(a)==1)+8*(V(a)!=0)+16*(V(a)<=-1)",
    "!(V(a)>0) && V(b)>1 || V(a)>1",
    "-V(a)^2+V(a)*-V(b)",
];

#[test]
#[ignore = "requires ngspice"]
fn functions_and_conditions_over_a_dc_sweep() {
    let mut deck = String::from("* Functions\nV1 a 0 0\nV2 b 0 3\nR1 a s 1k\nVs s 0 0\n");
    for (i, expression) in EXPRESSIONS.iter().enumerate() {
        deck.push_str(&format!("B{i} o{i} 0 V={expression}\nRl{i} o{i} 0 1k\n"));
    }
    let probes: [String; 5 * EXPRESSIONS.len()] =
        std::array::from_fn(|i| format!("v(o{})[{}]", i / 5, i % 5));
    // The grid avoids the thresholds, where rounding selects the side.
    let expected = ngspice(&deck, "dc V1 -1.9 2.1 1", probes);
    let (session, output) = run(&deck, ".dc V1 -1.9 2.1 1");
    let RunOutput::DcSweep { result, .. } = output else {
        panic!("expected a DC sweep")
    };
    for (i, reference) in expected.into_iter().enumerate() {
        let (source, point) = (i / 5, i % 5);
        let row = &result.node_voltages[point];
        let actual = real_node_value(session.circuit(), row, &format!("o{source}")).unwrap();
        let label = format!("{}[{point}] V", EXPRESSIONS[source]);
        compare(&label, actual, reference, 1e-11, 1e-11);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn operating_points_with_feedback() {
    // A junction, a square-law transistor, an amplifier between two rails
    // with its gain set by feedback, a divider and a source of its own output.
    let deck = "* Feedback\nV1 s 0 5\nR1 s d 1k\nB1 d 0 I=1e-14*(exp(V(d)/0.02585)-1)\n\
        Vg g 0 4\nR2 s m 1k\n\
        B2 m 0 I=V(g)<1 ? 0 : V(m)<V(g)-1 ? 2m*((V(g)-1)*V(m)-V(m)*V(m)/2) : 1m*(V(g)-1)^2\n\
        Vp p 0 1\nB3 o 0 V=min(max(1e5*(V(p)-V(n)),-12),12)\nR3 o n 9k\nR4 n 0 1k\n\
        B4 q 0 V=1e6*(V(s)-V(g)*V(q))\nR5 q 0 1k\n\
        B5 c 0 V=cos(V(c))\nR6 c 0 1k\n";
    let nodes = ["d", "m", "o", "n", "q", "c"];
    let expected = ngspice(deck, "op", nodes.map(|node| format!("v({node})")));
    let (session, output) = run(deck, ".op");
    let RunOutput::OperatingPoint { voltages, .. } = output else {
        panic!("expected an operating point")
    };
    for (node, reference) in nodes.into_iter().zip(expected) {
        let actual = real_node_value(session.circuit(), &voltages, node).unwrap();
        compare(&format!("feedback V({node})"), actual, reference, 5e-8, 0.);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn small_signal_gains_at_a_nonlinear_bias() {
    let deck = "* Slopes\nV1 a 0 DC 0.7 AC 1\nVb b 0 DC 2 AC 0.5 90\n\
        B1 o 0 V=V(a)*V(b)+ln(V(b))/V(a)\nR1 o c 1k\nC1 c 0 1u\n\
        B2 0 q I=1m*tanh(V(c)-1)*sqrt(V(b))\nR2 q 0 2k\nC2 q 0 10n\n";
    for frequency in ["10", "1k", "100k"] {
        let probes = ["re(v(c))", "im(v(c))", "re(v(q))", "im(v(q))"];
        let expected = ngspice(deck, &format!("ac lin 1 {frequency} {frequency}"), probes);
        let (session, output) = run(deck, &format!(".ac lin 1 {frequency} {frequency}"));
        let RunOutput::Ac { results, .. } = output else {
            panic!("expected an AC sweep")
        };
        let value = |node| results[0].voltages[session.circuit().get_node_index(node).unwrap() - 1];
        let (c, q) = (value("c"), value("q"));
        for ((probe, reference), actual) in
            probes.iter().zip(expected).zip([c.re, c.im, q.re, q.im])
        {
            compare(
                &format!("{probe} at {frequency}Hz V"),
                actual,
                reference,
                1e-12,
                3e-8,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn transient_voltage_behind_a_squarer_and_a_comparator() {
    let deck = "* Transient\nV1 a 0 SIN(0 1 1k)\nB1 p 0 V=V(a)*V(a)\nR1 p c 1k\nC1 c 0 100n\n\
        B2 s 0 V=V(a)>0.3 ? 5 : 0\nR2 s d 1k\nC2 d 0 100n\n";
    for stop in ["0.2m", "0.5m", "0.8m", "1.3m"] {
        let probes = ["c", "d"].map(|node| format!("v({node})[length(v({node}))-1]"));
        let expected = ngspice(deck, &format!("tran 0.1u {stop} 0 0.1u"), probes);
        let (session, output) = run(deck, &format!(".tran 1u {stop}"));
        let RunOutput::Transient { result, .. } = output else {
            panic!("expected a transient run")
        };
        let last = result.voltages.last().unwrap();
        for (node, reference) in ["c", "d"].into_iter().zip(expected) {
            let actual = real_node_value(session.circuit(), last, node).unwrap();
            compare(
                &format!("V({node}) at {stop}s"),
                actual,
                reference,
                5e-6,
                0.,
            );
        }
    }
}

/// Controlled sources with expressions. `TABLE` needs code models in ngspice
/// and rounds its corners there, so `pwl()` of a B source with a flat segment
/// at both ends is the reference.
fn expression_cards(is_reference: bool) -> String {
    let tables = if is_reference {
        "Bt t 0 V=pwl(V(a)-V(s)/8,-9,1,-1,1,0,-2,0.5,3,0.5,5,1,4,9,4)\n\
         Bu 0 u I=pwl(V(a),-9,0,0,0,1,10m,2,12m,9,12m)\n"
    } else {
        "Et t 0 TABLE {V(a)-V(s)/8} = (-1,1) (0,-2) (0.5,3)\n+ (0.5,5) (1,4)\n\
         Gu 0 u TABLE {V(a)} (0,0) (1,10m) (2,12m)\n"
    };
    format!(
        "* Controlled sources\n.param k=3\nVs s 0 2\nRs s 0 1k\n\
         E1 e 0 VALUE={{k*V(a)*V(a)+V(s)}}\nR1 e 0 1k\n\
         E2 f 0 VOL = 'V(e)/(1+V(a)^2)'\nR2 f 0 1k\n\
         G3 0 g CUR='1m*exp(V(a))'\nR3 g 0 1k\n\
         G4 0 h VALUE = {{1m*V(a)*I(E1)*\n+ 1k}}\nR4 h 0 1k\n\
         F5 0 i E1 -2\nR5 i 0 1k\nX6 a j cell k=2\nR6 j 0 1k\n\
         B7 p 0 V=1+pwl(V(a),-0.5,1,0.5,-1,1,4)\nR7 p 0 1k\n\
         .subckt cell in out k=1\nE1 out 0 VALUE={{k*V(in)*abs(V(in))}}\n.ends\n\
         Rt t 0 1k\nRu u 0 1k\n{tables}"
    )
}

const EXPRESSION_NODES: [&str; 9] = ["e", "f", "g", "h", "i", "j", "p", "t", "u"];

#[test]
#[ignore = "requires ngspice"]
fn controlled_sources_with_expressions_over_a_dc_sweep() {
    // The grid avoids the jump of the table, where rounding selects the side.
    let points = 9;
    let probes: [String; 9 * EXPRESSION_NODES.len()] =
        std::array::from_fn(|i| format!("v({})[{}]", EXPRESSION_NODES[i / points], i % points));
    let source = "V1 a 0 0\n";
    let expected = ngspice(
        &(expression_cards(true) + source),
        "dc V1 -1.3 2.7 0.5",
        probes,
    );
    let (session, output) = run(&(expression_cards(false) + source), ".dc V1 -1.3 2.7 0.5");
    let RunOutput::DcSweep { result, .. } = output else {
        panic!("expected a DC sweep")
    };
    for (i, reference) in expected.into_iter().enumerate() {
        let (node, point) = (EXPRESSION_NODES[i / points], i % points);
        let row = &result.node_voltages[point];
        let actual = real_node_value(session.circuit(), row, node).unwrap();
        let label = format!("expression card V({node})[{point}]");
        compare(&label, actual, reference, 2e-8, 1e-8);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn small_signal_gains_of_controlled_sources_with_expressions() {
    // At 1 V the input of Gu is at a corner. The gain belongs to the right.
    for bias in ["0.35", "0.6", "1"] {
        let source = format!("V1 a 0 DC {bias} AC 1\nCt t x 1u\nRx x 0 1k\n");
        let probes: [String; 2 * EXPRESSION_NODES.len() + 2] = std::array::from_fn(|i| {
            let node = EXPRESSION_NODES.get(i / 2).unwrap_or(&"x");
            format!("{}(v({node}))", ["re", "im"][i % 2])
        });
        let analysis = "ac lin 1 200 200";
        let expected = ngspice(
            &(expression_cards(true) + &source),
            analysis,
            probes.clone(),
        );
        let (session, output) = run(&(expression_cards(false) + &source), ".ac lin 1 200 200");
        let RunOutput::Ac { results, .. } = output else {
            panic!("expected an AC sweep")
        };
        for (i, reference) in expected.into_iter().enumerate() {
            let node = EXPRESSION_NODES.get(i / 2).unwrap_or(&"x");
            let index = session.circuit().get_node_index(node).unwrap() - 1;
            let value = results[0].voltages[index];
            let actual = [value.re, value.im][i % 2];
            let label = format!("{} at {bias} V", probes[i]);
            compare(&label, actual, reference, 5e-8, 5e-8);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn transient_voltages_behind_controlled_sources_with_expressions() {
    let filters: String = ["e", "h", "p", "t", "u"]
        .map(|node| format!("Rf{node} {node} c{node} 1k\nCf{node} c{node} 0 100n\n"))
        .concat();
    let source = format!("V1 a 0 SIN(0.4 1.3 1k)\n{filters}");
    for stop in ["0.2m", "0.45m", "0.7m"] {
        let nodes = ["ce", "ch", "cp", "ct", "cu"];
        let probes = nodes.map(|node| format!("v({node})[length(v({node}))-1]"));
        let expected = ngspice(
            &(expression_cards(true) + &source),
            &format!("tran 0.1u {stop} 0 0.1u"),
            probes,
        );
        let cards = expression_cards(false) + &source;
        let (session, output) = run(&cards, &format!(".tran 1u {stop}"));
        let RunOutput::Transient { result, .. } = output else {
            panic!("expected a transient run")
        };
        let last = result.voltages.last().unwrap();
        for (node, reference) in nodes.into_iter().zip(expected) {
            let actual = real_node_value(session.circuit(), last, node).unwrap();
            let label = format!("expression card V({node}) at {stop}s");
            compare(&label, actual, reference, 5e-6, 0.);
        }
    }
}
