use super::{compare, ngspice};
use spice_core::engine::{RunOutput, SimulationSession};

#[test]
#[ignore = "requires ngspice"]
fn one_deck_gives_the_same_five_results() {
    // Both programs read the same cards. ngspice runs them in an order of its
    // own, so the sweeps precede other analyses there than here.
    let deck = "* Loaded diode clamp\nV1 in 0 DC 1.5 AC 1 SIN(1.5 1 200k)\nR1 in out 1k TC1=2m\n\
                D1 out 0 DM\nC1 out 0 1n\n.model DM D(IS=1e-14 N=1 TNOM=27 EG=1.11 XTI=3)\n\
                .dc temp -40 85 125\n.op\n.tran 1n 1.2u 0 1n\n.tf V(out) V1\n\
                .ac lin 1 200k 200k\n";
    let expected = ngspice(
        deck,
        "run",
        [
            "dc1.v(out)[0]",
            "dc1.v(out)[1]",
            "op1.v(out)",
            "tran1.v(out)[0]",
            "tran1.v(out)[length(tran1.v(out))-1]",
            "tf1.transfer_function",
            "tf1.v1#input_impedance",
            "real(ac1.v(out))",
            "imag(ac1.v(out))",
        ],
    );
    let mut session = SimulationSession::from_netlist_strict(deck, "clamp.cir").unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let mut actual = Vec::new();
    for run in session.run_all().unwrap() {
        match run.result.unwrap() {
            RunOutput::DcSweep { result, .. } => {
                assert_eq!(result.source_values, [-40., 85.]);
                actual.extend(result.node_voltages.iter().map(|row| row[out]));
            }
            RunOutput::OperatingPoint { voltages, .. } => actual.push(voltages[out]),
            RunOutput::Transient { result, .. } => {
                assert_eq!(result.time_points.last(), Some(&1.2e-6));
                actual.push(result.voltages[0][out]);
                actual.push(result.voltages.last().unwrap()[out]);
            }
            RunOutput::TransferFunction { result } => {
                actual.extend([result.gain, result.input_impedance]);
            }
            RunOutput::Ac { results, .. } => {
                let value = results[0].voltages[out];
                actual.extend([value.re, value.im]);
            }
            other => panic!("unexpected {} result", other.kind()),
        }
    }
    let labels = [
        ("clamp at -40 C (V)", 2e-6, 0.),
        ("clamp at 85 C (V)", 2e-6, 0.),
        ("clamp bias (V)", 2e-6, 0.),
        ("clamp at 0 s (V)", 2e-6, 0.),
        ("clamp at 1.2 us (V)", 20e-6, 0.),
        ("clamp gain", 0., 1e-5),
        ("clamp input resistance (ohm)", 0., 1e-5),
        ("clamp AC real part (V)", 0., 1e-5),
        ("clamp AC imaginary part (V)", 0., 1e-5),
    ];
    assert_eq!(actual.len(), labels.len());
    for ((label, abs, rel), (value, reference)) in
        labels.into_iter().zip(actual.into_iter().zip(expected))
    {
        compare(label, value, reference, abs, rel);
    }
}
