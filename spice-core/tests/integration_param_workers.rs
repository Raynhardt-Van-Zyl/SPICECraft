use spice_core::{
    analysis::{ParamSweepAnalysis, StepResult, StepType, SweepExecutor},
    circuit::elements::VT,
    netlist::{ParameterStep, PreparedNetlist},
    parser::parse_prepared_netlist,
    SpicError,
};
use std::fmt::Write;

fn prepared(deck: &str) -> PreparedNetlist {
    parse_prepared_netlist(deck).unwrap().without_source_text()
}

fn check_rows(actual: &StepResult, serial: &StepResult) {
    assert_eq!(actual.step_values.len(), serial.step_values.len());
    assert_eq!(actual.node_voltages.len(), serial.node_voltages.len());
    for (i, &coordinate) in serial.step_values.iter().enumerate() {
        assert_eq!(actual.step_values[i].to_bits(), coordinate.to_bits());
        let row = &actual.node_voltages[i];
        let expected = &serial.node_voltages[i];
        assert_eq!(row.len(), expected.len());
        for (a, b) in row.iter().zip(expected) {
            assert!(
                (a - b).abs() < 1e-11 * b.abs().max(1.),
                "row {i}: {a} vs {b}"
            );
        }
    }
}

#[test]
fn list_keeps_order_repetitions_and_coordinate_bits_without_source_text() {
    let values: Vec<_> = [2., -0., 1., 1_f64.next_up(), -1.75, 0., 2.]
        .into_iter()
        .cycle()
        .take(137)
        .collect();
    let mut deck = String::from(
        ".PARAM trim=.5 gain={2*trim+1}\nVdrive in 0 {gain}\n\
         Bcopy out 0 V={3*V(in)-trim}\n.STEP PARAM tRiM LIST",
    );
    for value in &values {
        write!(deck, " {value}").unwrap();
    }
    let netlist = prepared(&deck);
    let step = netlist.parameter_step().unwrap().unwrap();
    let sweep = ParamSweepAnalysis::new();
    let serial = sweep.sweep_step(&netlist, step).unwrap();
    assert_eq!(serial.step_values.len(), values.len());
    for (i, &trim) in values.iter().enumerate() {
        assert_eq!(serial.step_values[i].to_bits(), trim.to_bits());
        let row = &serial.node_voltages[i];
        assert!((row[0] - (2. * trim + 1.)).abs() < 1e-12);
        assert!((row[1] - (5. * trim + 3.)).abs() < 1e-12);
    }

    for workers in [1, 2, 4] {
        let executor = SweepExecutor::new(workers).unwrap();
        let result = sweep
            .sweep_step_with_executor(&netlist, step, &executor)
            .unwrap();
        assert!(matches!(&result.step_type, StepType::Param { name } if name == "tRiM"));
        check_rows(&result, &serial);
    }
    assert_eq!(netlist.document().parameters.scalars["TRIM"], 0.5);
}

#[test]
fn descending_decimal_steps_rebind_the_diode_model_and_temperature_per_trial() {
    let netlist = prepared(
        ".PARAM scale=2\n.TEMP {27+10*scale}\nI1 0 out 1m\nD1 out 0 model1\n\
         .MODEL model1 D(IS={scale*1p} EG=0 XTI=0)\n.STEP PARAM scale 5 .1 -.1",
    );
    let step = netlist.parameter_step().unwrap().unwrap();
    let sweep = ParamSweepAnalysis::new();
    let serial = sweep.sweep_step(&netlist, step).unwrap();
    assert_eq!(serial.step_values.len(), 50);
    for (i, row) in serial.node_voltages.iter().enumerate() {
        let scale = (50 - i) as f64 / 10.;
        assert_eq!(serial.step_values[i], scale);
        // EG=XTI=0 holds IS fixed at its trial value as VT changes.
        let thermal = VT * (300.15 + 10. * scale) / 300.15;
        let expected = thermal * (1e-3 / (scale * 1e-12)).ln_1p();
        assert!((row[0] - expected).abs() < 1e-7);
    }
    let executor = SweepExecutor::new(4).unwrap();
    for _ in 0..2 {
        let result = sweep
            .sweep_step_with_executor(&netlist, step, &executor)
            .unwrap();
        check_rows(&result, &serial);
    }
    assert_eq!(netlist.document().temperature_c, Some(47.));
}

#[test]
fn fixed_grid_sparse_trials_preserve_every_node_column() {
    // The 112-stage chain exceeds the sparse solver threshold. Each VCCS
    // drives the following stage through a 1 kΩ load and the 1 pS shunt.
    let mut deck = String::from(".PARAM bias=.5\nV1 x0 0 {bias}\n");
    for i in 1..=112 {
        writeln!(deck, "G{i} 0 x{i} x{} 0 1m\nR{i} x{i} 0 1k", i - 1).unwrap();
    }
    let netlist = prepared(&deck);
    let sweep = ParamSweepAnalysis::new();
    let serial = sweep.sweep_prepared(&netlist, "bias", -1., 2., 13).unwrap();
    let executor = SweepExecutor::new(3).unwrap();
    let result = sweep
        .sweep_prepared_with_executor(&netlist, "bias", -1., 2., 13, &executor)
        .unwrap();
    check_rows(&result, &serial);
    assert_eq!(result.node_voltages.len(), 13);
    let gain = 1. / (1. + 1e-9_f64);
    for (i, row) in result.node_voltages.iter().enumerate() {
        assert_eq!(row.len(), 113);
        let drive = -1. + i as f64 * 0.25;
        assert!((row[112] - drive * gain.powi(112)).abs() < 1e-10);
    }
}

#[test]
fn competing_trial_errors_follow_input_order_and_leave_the_executor_reusable() {
    let netlist = prepared(".PARAM p=2\nV1 in 0 4\nRlow in out {p}\nRhigh out 0 {4-p}");
    let sweep = ParamSweepAnalysis::new();
    let executor = SweepExecutor::new(4).unwrap();
    for prefix in [0, 97] {
        for (bad, first) in [([0., 4.], "Rlow"), ([4., 0.], "Rhigh")] {
            let mut values = vec![2.; prefix];
            values.extend(bad);
            let step = ParameterStep::from_list("p", &values).unwrap();
            let serial = sweep.sweep_step(&netlist, &step).unwrap_err();
            assert!(serial.to_string().contains(first), "{serial}");
            let error = sweep
                .sweep_step_with_executor(&netlist, &step, &executor)
                .unwrap_err();
            assert_eq!(error.to_string(), serial.to_string());
        }
    }
    let nominal = sweep
        .sweep_prepared_with_executor(&netlist, "p", 2., 2., 1, &executor)
        .unwrap();
    assert_eq!(nominal.step_values, [2.]);
    assert!((nominal.node_voltages[0][1] - 2.).abs() < 1e-10);
}

#[test]
fn earlier_solver_failure_wins_over_later_model_binding_failure() {
    let netlist =
        prepared(".PARAM scale=1\nI1 0 out 1m\nD1 out 0 model1\n.MODEL model1 D(IS={scale*1p})");
    let mut sweep = ParamSweepAnalysis::new();
    sweep.inner.max_iterations = 1;
    let executor = SweepExecutor::new(2).unwrap();
    // The second trial has an invalid IS and can fail before the first
    // trial reaches its iteration limit. The serial error must still win.
    let error = sweep
        .sweep_prepared_with_executor(&netlist, "scale", 1., 0., 2, &executor)
        .unwrap_err();
    assert!(
        matches!(error, SpicError::ConvergenceFailed { iterations: 1 }),
        "{error}"
    );
    let reversed = sweep
        .sweep_prepared_with_executor(&netlist, "scale", 0., 1., 2, &executor)
        .unwrap_err();
    assert!(matches!(reversed, SpicError::Circuit(_)), "{reversed}");
}
