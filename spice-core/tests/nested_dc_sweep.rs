use spice_core::{
    analysis::{DCAnalysis, DCSweepAnalysis},
    circuit::{elements::VT, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::DcSweepRange,
    parser::{parse_netlist, parse_prepared_netlist},
    SpicError,
};

const DIVIDER: &str = "V1 src 0 3\nI1 0 out 2m\nR1 src out 1k\nR2 out 0 1k\n";

fn range(target: &str, start: f64, stop: f64, step: f64) -> DcSweepRange {
    DcSweepRange {
        target: target.into(),
        start,
        stop,
        step,
    }
}

fn close(actual: f64, expected: f64) {
    // Includes a 1 pS shunt per node.
    assert!(
        (actual - expected).abs() <= 1e-8 * expected.abs().max(1.),
        "{actual} != {expected}"
    );
}

#[test]
fn inferred_sweep_repeats_the_first_grid_for_each_outer_value() {
    let deck = format!("{DIVIDER}.DC v1 0 1 .1 I1 0 1m .25m\n");
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::NestedDcSweep { nodes, result } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a nested DC sweep")
    };
    assert_eq!(nodes, ["src", "out"]);
    assert_eq!(result.inner_name, "v1");
    assert_eq!(result.outer_name, "I1");
    assert_eq!(result.inner_values.len(), 11);
    assert_eq!(result.outer_values.len(), 5);
    assert_eq!(result.node_voltages.len(), 55);
    for j in 0..5 {
        let current = j as f64 / 4000.;
        assert_eq!(result.outer_values[j], current);
        for i in 0..11 {
            let voltage = i as f64 / 10.;
            assert_eq!(result.inner_values[i], voltage);
            let row = &result.node_voltages[j * 11 + i];
            assert_eq!(row.len(), 2);
            close(row[0], voltage);
            close(row[1], (voltage + 1000. * current) / 2.);
        }
    }
    assert_eq!(session.circuit().elements()[0].get_value(), 3.);
    assert_eq!(session.circuit().elements()[1].get_value(), 2e-3);
    close(DCAnalysis::new().run(session.circuit()).unwrap()[1], 2.5);
}

#[test]
fn descending_scoped_resistance_and_signed_current_do_not_append_off_grid_stops() {
    let mut circuit = parse_netlist(
        "I1 0 left 1m\nI2 0 right 2m\nXleft left load\nXright right load\n\
         .SUBCKT load p\nR1 p 0 2k\n.ENDS\n",
    )
    .unwrap();
    let result = DCSweepAnalysis::new()
        .sweep_2d(
            &mut circuit,
            &range("xLeFt.r1", 3500., 800., -1000.),
            &range("i1", -0.75e-3, 1e-3, 0.5e-3),
        )
        .unwrap();
    assert_eq!(result.inner_values, [3500., 2500., 1500.]);
    assert_eq!(result.outer_values, [-0.75e-3, -0.25e-3, 0.25e-3, 0.75e-3]);
    assert_eq!(result.node_voltages.len(), 12);
    let left = circuit.get_node_index("left").unwrap() - 1;
    let right = circuit.get_node_index("right").unwrap() - 1;
    for (index, row) in result.node_voltages.iter().enumerate() {
        close(
            row[left],
            result.inner_values[index % 3] * result.outer_values[index / 3],
        );
        close(row[right], 4.);
    }
    close(DCAnalysis::new().run(&circuit).unwrap()[left], 2.);
}

fn biased_diode(model: &str) -> Circuit {
    let mut circuit = parse_netlist(&format!(
        "I1 0 out 1m\nR1 out j 1250\nD1 j 0 DM\n.MODEL DM D(IS=1e-14 {model})\n"
    ))
    .unwrap();
    circuit.set_temperature(37.).unwrap();
    circuit.elements_mut()[2].set_temperature(11.);
    circuit
}

fn check_diode_restored(circuit: &Circuit) {
    assert_eq!(circuit.ambient_temperature_c(), Some(37.));
    assert_eq!(circuit.elements()[2].get_temperature(), 11.);
    assert_eq!(circuit.elements()[1].get_value(), 1250.);
}

#[test]
fn temperature_and_resistance_work_in_either_order_and_restore_local_bias() {
    // EG=XTI=0 fixes Is, leaving just the thermal voltage proportional to T.
    let mut circuit = biased_diode("EG=0 XTI=0");
    let temp = range("TeMp", 85., -31., -35.);
    let resistor = range("r1", 500., 1600., 500.);
    let junction = circuit.get_node_index("j").unwrap() - 1;
    let out = circuit.get_node_index("out").unwrap() - 1;
    let initial = DCAnalysis::new().run(&circuit).unwrap();
    for (inner, outer) in [(&temp, &resistor), (&resistor, &temp)] {
        let result = DCSweepAnalysis::new()
            .sweep_2d(&mut circuit, inner, outer)
            .unwrap();
        let temp_first = inner == &temp;
        let (temperatures, resistances) = if temp_first {
            (&result.inner_values, &result.outer_values)
        } else {
            (&result.outer_values, &result.inner_values)
        };
        assert_eq!(temperatures, &[85., 50., 15., -20.]);
        assert_eq!(resistances, &[500., 1000., 1500.]);
        assert_eq!(result.node_voltages.len(), 12);
        for (i, &celsius) in temperatures.iter().enumerate() {
            let vj = VT * ((celsius + 273.15) / 300.15) * 1e11_f64.ln_1p();
            for (j, &ohms) in resistances.iter().enumerate() {
                let index = if temp_first {
                    j * temperatures.len() + i
                } else {
                    i * resistances.len() + j
                };
                let row = &result.node_voltages[index];
                assert!((row[junction] - vj).abs() < 2e-6, "{celsius} °C, {ohms} Ω");
                close(row[out] - row[junction], ohms * 1e-3);
            }
        }
        check_diode_restored(&circuit);
        close(DCAnalysis::new().run(&circuit).unwrap()[out], initial[out]);
    }
}

#[test]
fn a_late_temperature_error_restores_both_axes_in_either_order() {
    let mut circuit = biased_diode("");
    // The second temperature is above absolute zero but underflows the model's Is.
    let temp = range("temp", 27., -273., -300.);
    let resistor = range("R1", 500., 1000., 500.);
    for (inner, outer) in [(&temp, &resistor), (&resistor, &temp)] {
        let error = DCSweepAnalysis::new()
            .sweep_2d(&mut circuit, inner, outer)
            .unwrap_err();
        assert!(error.to_string().contains("D1"), "{error}");
        check_diode_restored(&circuit);
    }
}

#[test]
fn failed_final_bias_restores_source_and_resistor_without_returning_partial_data() {
    // Only the final pair has no consistent switch state. At 1 V with 2 Ω
    // the open state exceeds 0.5 V and the closed state drops below it.
    let mut circuit = parse_netlist(
        "V1 in 0 0.8\nR1 in out 0.25\nS1 out 0 out 0 SM\n.MODEL SM SW RON=1 ROFF=1Meg VT=0.5\n",
    )
    .unwrap();
    let result = DCSweepAnalysis::new().sweep_2d(
        &mut circuit,
        &range("V1", 0.1, 1., 0.9),
        &range("R1", 0.5, 2., 1.5),
    );
    assert!(matches!(result, Err(SpicError::ConvergenceFailed { .. })));
    assert_eq!(circuit.elements()[0].get_value(), 0.8);
    assert_eq!(circuit.elements()[1].get_value(), 0.25);
    let out = circuit.get_node_index("out").unwrap() - 1;
    close(DCAnalysis::new().run(&circuit).unwrap()[out], 0.64);
}

#[test]
fn duplicate_targets_invalid_controls_and_bad_ranges_fail_without_mutation() {
    let mut circuit = parse_netlist(&format!("{DIVIDER}C1 out 0 1n\nE1 copy 0 out 0 1\n")).unwrap();
    let dc = DCSweepAnalysis::new();
    let source = range("V1", 1., 2., 1.);
    for (first, second) in [("V1", "v1"), ("I1", "i1"), ("R1", "r1"), ("TEMP", "Temp")] {
        assert!(
            dc.sweep_2d(
                &mut circuit,
                &range(first, 1., 2., 1.),
                &range(second, 3., 4., 1.)
            )
            .is_err(),
            "{first} and {second}"
        );
    }
    for invalid in [
        range("missing", 1., 2., 1.),
        range("C1", 1., 2., 1.),
        range("E1", 1., 2., 1.),
        range("R1", 1000., -1000., -500.),
        range("TEMP", 27., -274., -200.),
        range("I1", 0., 1., 0.),
        range("I1", 0., 1., -1.),
        range("I1", 0., f64::NAN, 1.),
    ] {
        for (inner, outer) in [(&invalid, &source), (&source, &invalid)] {
            assert!(
                dc.sweep_2d(&mut circuit, inner, outer).is_err(),
                "{inner:?} and {outer:?}"
            );
        }
    }
    assert_eq!(circuit.elements()[0].get_value(), 3.);
    assert_eq!(circuit.elements()[1].get_value(), 2e-3);
    assert_eq!(circuit.elements()[2].get_value(), 1000.);
    assert_eq!(circuit.ambient_temperature_c(), None);
}

#[test]
fn rejects_more_than_one_million_pairs_before_solving_the_first() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let mut dc = DCSweepAnalysis::new();
    // Each range alone fits. Solving even one sample would fail convergence.
    dc.newton.max_iterations = 1;
    let error = dc
        .sweep_2d(
            &mut circuit,
            &range("V1", 1., 1001., 1.),
            &range("I1", 1., 1000., 1.),
        )
        .unwrap_err();
    assert!(matches!(error, SpicError::Analysis(_)), "{error}");
    assert_eq!(circuit.elements()[0].get_value(), 3.);
    assert_eq!(circuit.elements()[1].get_value(), 2e-3);
}
