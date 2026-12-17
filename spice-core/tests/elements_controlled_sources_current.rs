use num_complex::Complex64;
use spice_core::analysis::{ACAnalysis, DCAnalysis, TransientAnalysis};
use spice_core::circuit::elements::{SourceWaveform, CCCS, CCVS};
use spice_core::parser::parse_netlist;

#[test]
fn cccs_uses_named_voltage_source_branch_current() {
    let circuit = parse_netlist(
        r#"
VS sense 0 DC 1
RS sense 0 1k
F1 out 0 VS 3
RLOAD out 0 1k
"#,
    )
    .unwrap();

    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;

    // I(VS) is -1 mA. The load balances the controlled current.
    assert!((result[out] - 3.0).abs() < 1e-3);
}

#[test]
fn ccvs_uses_named_voltage_source_branch_current() {
    let circuit = parse_netlist(
        r#"
VS sense 0 DC 1
RS sense 0 1k
H1 out 0 VS 2k
RLOAD out 0 1k
"#,
    )
    .unwrap();

    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;

    // I(VS) is -1 mA, giving a negative voltage across H1.
    assert!((result[out] + 2.0).abs() < 1e-3);
}

#[test]
fn named_and_resistive_sensing_agree_on_current_into_the_positive_terminal() {
    let mut circuit = parse_netlist(
        "Vref ref 0 DC 1 AC 0.5\nVin input ref DC 3 AC 2 90\n\
         Rs input sense 1k\nVsense sense ref DC 1 PWL(0 1 1 2 2 4)\n\
         F1 f ref Vsense 3\nH1 h ref Vsense 2k\n\
         Rf f ref 1k\nRh h ref 1k\nRf2 f2 ref 1k\nRh2 h2 ref 1k\n",
    )
    .unwrap();
    let node = |name| circuit.get_node_index(name).unwrap();
    let input = node("input");
    let reference = node("ref");
    let outputs = [(node("f"), node("h")), (node("f2"), node("h2"))];
    // Reconstruct I(Vsense) from the drop across Rs, with no named control
    // branch. The voltage across Rs is V(input,ref) - Vsense(t).
    let waveform = Some(SourceWaveform::Pwl {
        points: vec![(0., 1.), (1., 2.), (2., 4.)],
    });
    circuit.add_element(Box::new(
        CCCS::new("F2", outputs[1].0, reference, 0, 3.).with_sense_source(
            input,
            reference,
            1.,
            waveform.clone(),
            1e3,
        ),
    ));
    circuit.add_element(Box::new(
        CCVS::new("H2", outputs[1].1, reference, 0, 2e3)
            .with_sense_source(input, reference, 1., waveform, 1e3),
    ));

    let dc = DCAnalysis::new().run(&circuit).unwrap();
    let ac = ACAnalysis::new(1e3, 1e3, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    let mut transient = TransientAnalysis::new(2., 1.);
    transient.timestep_controller.min_timestep = 1.;
    transient.timestep_controller.max_timestep = 1.;
    let trace = transient.run(&circuit).unwrap();
    assert_eq!(trace.time_points, [0., 1., 2.]);
    // DC and AC sense currents are +2 mA and +j2 mA. The DC setpoint is
    // absent from the small-signal circuit. The PWL ramp reverses I(Vsense).
    assert!((ac.branch_currents["vsense"] - Complex64::I * 2e-3).norm() < 1e-10);
    for (f, h) in outputs {
        assert!((dc[f - 1] - dc[reference - 1] + 6.).abs() < 1e-7);
        assert!((dc[h - 1] - dc[reference - 1] - 4.).abs() < 1e-7);
        let v = &ac.voltages;
        assert!((v[f - 1] - v[reference - 1] + Complex64::I * 6.).norm() < 1e-7);
        assert!((v[h - 1] - v[reference - 1] - Complex64::I * 4.).norm() < 1e-7);
        for (row, milliamps) in trace.voltages.iter().skip(1).zip([1., -1.]) {
            assert!((row[f - 1] - row[reference - 1] + 3. * milliamps).abs() < 1e-7);
            assert!((row[h - 1] - row[reference - 1] - 2. * milliamps).abs() < 1e-7);
        }
    }
}
