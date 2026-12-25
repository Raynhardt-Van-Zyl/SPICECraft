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
