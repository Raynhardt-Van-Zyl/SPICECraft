use std::collections::HashMap;

use spice_core::{
    analysis::{
        DCAnalysis, DCSweepAnalysis, MonteCarloAnalysis, ParamSweepAnalysis, PoleZeroAnalysis,
        TransferFunctionAnalysis, WorstCaseAnalysis,
    },
    circuit::{elements::BehavioralVoltageSource, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, Expr},
    solver::MNAMatrix,
    SpicError,
};

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn operating_point_binds_differential_voltage_and_global_parameters() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE Behavioral differential voltage\n\
         .PARAM GAIN=2\n\
         VMAIN input 0 3\n\
         VREF ref 0 1\n\
         BDIFF out ref V={GAIN*V(INPUT,ref) + V(0) + 0.5 + TIME}\n\
         RLOAD out 0 1k\n",
    )
    .unwrap();
    let RunOutput::OperatingPoint { nodes, voltages } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected an operating point");
    };

    // V(out) - V(ref) = 2 * (3 V - 1 V) + 0.5 V.
    let out = nodes.iter().position(|node| node == "out").unwrap();
    close(voltages[out], 5.5, 1e-10);
}

#[test]
fn current_expression_stamps_both_terminal_rows_with_opposite_signs() {
    let circuit = parse_netlist(
        ".TITLE Behavioral current\n\
         V1 in 0 3\n\
         BLOAD positive negative I={2m*V(in)+1m}\n\
         RPOS positive 0 1k\n\
         RNEG negative 0 2k\n",
    )
    .unwrap();
    let voltages = DCAnalysis::new().run(&circuit).unwrap();
    let positive = circuit.get_node_index("positive").unwrap();
    let negative = circuit.get_node_index("negative").unwrap();

    // 7 mA leaves the positive terminal and enters the negative terminal.
    close(voltages[positive - 1], -7.0, 1e-7);
    close(voltages[negative - 1], 14.0, 1e-7);
}

#[test]
fn forward_branch_reference_solves_feedback_with_signed_current() {
    let circuit = parse_netlist(
        ".TITLE Behavioral feedback via a sense source\n\
         BFEEDBACK out 0 V={4+2k*I(Vsense)}\n\
         VSENSE out load 0\n\
         RLOAD load 0 1k\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap();

    // The ideal sense source holds out and load at the same voltage.
    // Without gmin, I(Vsense) = V(out) / 1k, so V(out) = 4 + 2 V(out).
    // A fix that only samples the last solve's result would diverge for this gain.
    let voltages = DCAnalysis::new().run(&circuit).unwrap();
    close(voltages[out - 1], -4.0, 1e-7);

    let mut mna = MNAMatrix::stamp_dc(&circuit);
    let full_solution = mna.solve_dc_sparse().unwrap();
    let currents = mna.branch_current_solution(&full_solution);
    close(currents["vsense"], -0.004, 1e-10);
    close(currents["bfeedback"], 0.004, 1e-10);
}

#[test]
fn ideal_behavioral_voltage_can_reference_its_own_branch() {
    let circuit = parse_netlist(
        ".TITLE Self-sensing behavioral voltage source\n\
         BSELF out 0 V={5+2k*I(BSELF)}\n\
         RLOAD out 0 1k\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap();
    let voltages = DCAnalysis::new().run(&circuit).unwrap();

    // I(BSELF) flows into the source and equals -V(out)/1k without gmin.
    // V(out) = 5 - 2 V(out).
    close(voltages[out - 1], 5.0 / 3.0, 1e-8);
}

#[test]
fn nested_instances_read_their_own_local_nodes_and_branch_currents() {
    let circuit = parse_netlist(
        ".TITLE Nested behavioral gain\n\
         .SUBCKT GAIN input output\n\
         VSENSE input inner 0\n\
         RLOAD inner 0 1k\n\
         BGAIN output 0 V={1k*I(VSENSE)+V(inner)}\n\
         .ENDS\n\
         .SUBCKT WRAPPER input output\n\
         XGAIN input output GAIN\n\
         .ENDS\n\
         VIN1 in_left 0 2\n\
         VIN2 in_right 0 7\n\
         XLEFT in_left out_left WRAPPER\n\
         XRIGHT in_right out_right WRAPPER\n",
    )
    .unwrap();
    let voltages = DCAnalysis::new().run(&circuit).unwrap();

    for (node, expected) in [("out_left", 4.0), ("out_right", 14.0)] {
        let index = circuit.get_node_index(node).unwrap();
        close(voltages[index - 1], expected, 1e-7);
    }
}

#[test]
fn invalid_or_nonlinear_references_report_the_source_and_reason() {
    let cases = [
        ("V(absent)-V(absent)", "unknown node", "V(absent)"),
        ("0*I(Vabsent)", "unknown device", "I(Vabsent)"),
        ("I(RLOAD)", "supported DC branch current", "I(RLOAD)"),
        ("V(in)*V(in)", "affine", ""),
    ];
    for (expression, reason, reference) in cases {
        let circuit = parse_netlist(&format!(
            ".TITLE Invalid behavioral source\nV1 in 0 3\nBINVALID out 0 V={{{expression}}}\nRLOAD out 0 1k\n"
        ))
        .unwrap();
        let error = DCAnalysis::new().run(&circuit).unwrap_err().to_string();
        assert!(error.contains("BINVALID"), "{error}");
        assert!(error.contains(reason), "{error}");
        assert!(error.contains(reference), "{error}");
        assert!(MNAMatrix::stamp_dc(&circuit).solve_dc_sparse().is_err());
    }
}

#[test]
fn programmatic_nodes_with_ambiguous_case_are_rejected_by_behavioral_references() {
    let mut circuit = Circuit::new("Ambiguous node spelling");
    circuit.get_or_create_node("input");
    circuit.get_or_create_node("INPUT");
    let out = circuit.get_or_create_node("out");
    circuit.add_element(Box::new(BehavioralVoltageSource::new(
        "B1",
        out,
        0,
        Expr::VoltageAt("Input".into()),
    )));
    let error = DCAnalysis::new().run(&circuit).unwrap_err().to_string();

    assert!(error.contains("B1"), "{error}");
    assert!(
        error.contains("V(Input)") && error.contains("ambiguous"),
        "{error}"
    );
}

#[test]
fn pole_zero_rejects_time_varying_feedback_before_inspecting_the_matrix() {
    let circuit = parse_netlist("V1 in 0 2\nB1 out 0 V={TIME*V(in)}\nRLOAD out 0 1k\n").unwrap();
    let error = PoleZeroAnalysis::new()
        .run(&circuit)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("B1") && error.to_uppercase().contains("TIME"),
        "{error}"
    );
}

#[test]
fn constant_behavioral_voltage_preserves_existing_series_resistance() {
    let circuit = parse_netlist(
        ".TITLE Existing constant behavioral source loading\n\
         B1 out 0 V={2}\n\
         RLOAD out 0 1u\n",
    )
    .unwrap();
    let voltages = DCAnalysis::new().run(&circuit).unwrap();

    // The constant source's 1 µΩ series resistance and the 1 µΩ load halve its voltage.
    close(voltages[0], 1.0, 1e-10);
}

#[test]
fn dc_sweep_recomputes_behavioral_output_at_each_source_value() {
    let mut circuit = parse_netlist(
        ".TITLE Behavioral gain in a sweep\n\
         V1 input 0 6\n\
         B1 out 0 V={3*V(input)+1}\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap();
    let sweep = DCSweepAnalysis::new()
        .sweep_1d(&mut circuit, "V1", 1.0, 3.0, 3)
        .unwrap();

    for (voltages, expected) in sweep.node_voltages.iter().zip([4.0, 7.0, 10.0]) {
        close(voltages[out - 1], expected, 1e-10);
    }
    assert_eq!(circuit.elements()[0].get_value(), 6.0);
}

#[test]
fn failed_behavioral_solve_restores_source_after_dc_analysis() {
    let mut circuit = parse_netlist(
        ".TITLE Failed solve preserves source value\n\
         V1 in 0 6\n\
         B1 out 0 V={V(absent)}\n",
    )
    .unwrap();

    let sweep = DCSweepAnalysis::new().sweep_1d(&mut circuit, "V1", 1.0, 2.0, 2);
    assert!(sweep.unwrap_err().to_string().contains("V(absent)"));
    assert_eq!(circuit.elements()[0].get_value(), 6.0);

    let transfer = TransferFunctionAnalysis::new().run(&mut circuit, "V1", "out");
    assert!(transfer.unwrap_err().to_string().contains("V(absent)"));
    assert_eq!(circuit.elements()[0].get_value(), 6.0);
}

#[test]
fn source_step_restores_original_value_when_a_sample_overflows() {
    let mut circuit = parse_netlist(
        ".TITLE Source-step overflow\n\
         V1 in 0 0.5\n\
         B1 out 0 V={1e308*V(in)}\n\
         RLOAD out 0 1k\n",
    )
    .unwrap();

    let step = ParamSweepAnalysis::new().sweep_source(&mut circuit, "V1", 2.0, 3.0, 2);
    assert!(step
        .unwrap_err()
        .to_string()
        .contains("non-finite solution"));
    assert_eq!(circuit.elements()[0].get_value(), 0.5);
}

#[test]
fn wide_finite_coefficients_cannot_return_non_finite_dc_values() {
    let cases = [
        (
            "V1 in 0 2\nB1 out 0 V={1e308*V(in)}\nR1 out 0 1k",
            "non-finite solution",
        ),
        (
            "V1 in 0 1\nB1 out 0 I={1e308*V(in)}\nB2 out 0 I={1e308*V(in)}\nR1 out 0 1k",
            "matrix contains non-finite values",
        ),
    ];
    for (body, reason) in cases {
        let circuit = parse_netlist(&format!(".TITLE Overflow\n{body}\n")).unwrap();
        let error = DCAnalysis::new().run(&circuit).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
        let error = MNAMatrix::stamp_dc(&circuit)
            .solve_dc_sparse()
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn finite_dc_solution_must_satisfy_the_original_equations() {
    let circuit = parse_netlist(
        ".TITLE Finite coefficients that overflow during LU\n\
         B1 x 0 I={1e308*V(x)+1e308*V(y)-1e308}\n\
         B2 y 0 I={1e308*V(x)-1e308*V(y)}\n",
    )
    .unwrap();
    let x = circuit.get_node_index("x").unwrap() - 1;
    let y = circuit.get_node_index("y").unwrap() - 1;

    // The two equations reduce to x + y = 1 and x - y = 0.
    // A finite vector alone does not show that the factorization solved them.
    for result in [
        MNAMatrix::stamp_dc(&circuit).solve_dc(),
        MNAMatrix::stamp_dc(&circuit).solve_dc_sparse(),
        DCAnalysis::new().run(&circuit),
    ] {
        match result {
            Ok(solution) => {
                close(solution[x], 0.5, 1e-12);
                close(solution[y], 0.5, 1e-12);
            }
            Err(error) => assert!(error.to_string().contains("residual"), "{error}"),
        }
    }
}

#[test]
fn accepts_a_wide_live_dc_solution_when_its_residual_is_small() {
    let circuit = parse_netlist(
        ".TITLE Wide but verifiable behavioral source\n\
         B1 out 0 I={1e150*V(out)-1e300}\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for result in [
        MNAMatrix::stamp_dc(&circuit).solve_dc(),
        MNAMatrix::stamp_dc(&circuit).solve_dc_sparse(),
        DCAnalysis::new().run(&circuit),
    ] {
        close(result.unwrap()[out] / 1e150, 1.0, 1e-12);
    }
}

#[test]
fn affine_coefficient_underflow_does_not_silently_zero_the_output() {
    let circuit = parse_netlist(
        ".TITLE Underflow in a live coefficient\n\
         V1 in 0 1e300\n\
         BUNDERFLOW out 0 V={V(in)*1e-200*1e-200*1e100}\n",
    )
    .unwrap();
    // Applying the original scaling to 1e300 yields 1 V. Lowering only the
    // coefficient can lose it to underflow before the input voltage is known.
    for result in [
        MNAMatrix::stamp_dc(&circuit).solve_dc(),
        MNAMatrix::stamp_dc(&circuit).solve_dc_sparse(),
        DCAnalysis::new().run(&circuit),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("BUNDERFLOW") && error.contains("underflow"),
            "{error}"
        );
    }
}

#[test]
fn affine_subnormal_intermediate_is_refused_before_its_roundoff_is_amplified() {
    let circuit = parse_netlist(
        ".TITLE Underflow in a live coefficient\n\
         V1 in 0 1e24\n\
         BUNDERFLOW out 0 V={V(in)*1e-200*3e-124*1e300}\n",
    )
    .unwrap();
    // The input makes each step normal and yields 3 V. Lowering the coefficient
    // alone can instead round it to the smallest subnormal and yield about 4.94 V.
    for result in [
        MNAMatrix::stamp_dc(&circuit).solve_dc(),
        MNAMatrix::stamp_dc(&circuit).solve_dc_sparse(),
        DCAnalysis::new().run(&circuit),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("BUNDERFLOW") && error.contains("underflow"),
            "{error}"
        );
    }
}

#[test]
fn live_nonlinear_operating_point_refuses_exhausted_iterations() {
    let circuit = parse_netlist(
        ".TITLE Invalid feedback operating point\n\
         D1 d 0 DMOD\n\
         .MODEL DMOD D IS=1e-14 N=1\n\
         B1 d 0 I={10 - V(d)}\n",
    )
    .unwrap();
    let result = DCAnalysis::new().run(&circuit);
    assert!(
        matches!(result, Err(SpicError::ConvergenceFailed { .. })),
        "{result:?}"
    );
}

#[test]
fn sweeps_and_statistics_surface_invalid_references_before_mutating_elements() {
    let mut circuit =
        parse_netlist(".TITLE Invalid reference\nV1 in 0 6\nB1 out 0 V={V(absent)}\n").unwrap();
    let analyses = [
        MonteCarloAnalysis::new()
            .with_runs(1)
            .run(&mut circuit, "out", None)
            .map(|_| ()),
        WorstCaseAnalysis::new()
            .run(&mut circuit, "out")
            .map(|_| ()),
        ParamSweepAnalysis::new()
            .sweep_source(&mut circuit, "V1", 1.0, 2.0, 2)
            .map(|_| ()),
        ParamSweepAnalysis::new()
            .sweep_temp(&mut circuit, 20.0, 50.0, 2)
            .map(|_| ()),
    ];
    for result in analyses {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("B1") && error.contains("V(absent)"),
            "{error}"
        );
    }
    assert_eq!(circuit.elements()[0].get_value(), 6.0);
}

#[test]
fn failed_statistical_sample_surfaces_the_solve_error_and_restores_values() {
    let mut circuit = parse_netlist(
        ".TITLE Statistical overflow\n\
         V1 in 0 2\n\
         B1 out 0 V={1e308*V(in)}\n\
         RLOAD out 0 1k\n",
    )
    .unwrap();
    let monte_carlo = MonteCarloAnalysis::new()
        .with_runs(1)
        .with_tolerance(0.0)
        .run(&mut circuit, "out", None);
    let worst_case = WorstCaseAnalysis::new()
        .with_tolerance(0.0)
        .run(&mut circuit, "out");

    assert!(monte_carlo
        .unwrap_err()
        .to_string()
        .contains("non-finite solution"));
    assert!(worst_case
        .unwrap_err()
        .to_string()
        .contains("non-finite solution"));
    assert_eq!(circuit.elements()[0].get_value(), 2.0);
    assert_eq!(circuit.elements()[2].get_value(), 1000.0);
}

#[test]
fn parameter_sweep_refuses_stale_behavioral_parameter_snapshots() {
    let mut circuit = parse_netlist(
        ".TITLE Live parameter sweep\n\
         .PARAM GAIN=3\n\
         VIN in 0 2\n\
         B1 out 0 V={GAIN*V(in)}\n",
    )
    .unwrap();
    let mut params = HashMap::from([("GAIN".to_string(), 3.0)]);
    let error = ParamSweepAnalysis::new()
        .sweep_param(&mut circuit, "GAIN", 4.0, 6.0, 3, &mut params)
        .unwrap_err()
        .to_string();

    assert!(
        error.contains("B1") && error.contains("parameter sweep"),
        "{error}"
    );
    assert_eq!(params["GAIN"], 3.0);
}

#[test]
fn scalar_branches_keep_current_sign_and_series_resistance_at_dc() {
    for (source, sign) in [("out 0 V={2+TIME}", -1.), ("0 out V=-2", 1.)] {
        let circuit = parse_netlist(&format!(
            "Bprobe copy 0 V={{1u*I(Bsupply)}}\nBsupply {source}\nRload out 0 1u\n"
        ))
        .unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let copy = circuit.get_node_index("copy").unwrap() - 1;
        for sparse in [false, true] {
            let mut mna = MNAMatrix::stamp_dc(&circuit);
            let full = if sparse {
                mna.solve_dc_sparse()
            } else {
                mna.solve_dc()
            }
            .unwrap();
            close(full[out], 1., 1e-10);
            close(full[copy], sign, 1e-10);
            close(
                mna.branch_current_solution(&full)["bsupply"],
                sign * 1e6,
                1e-4,
            );
        }
    }
}

#[test]
fn scalar_voltage_keeps_finite_final_values_before_branch_extraction() {
    for (expr, expected) in [("IF(q,SQRT(q-1),2)", 2.), ("1+1e-250*1e-90", 1.)] {
        let circuit =
            parse_netlist(&format!(".param q=0\nB1 out 0 V={{{expr}}}\nR1 out 0 1k\n")).unwrap();
        let mut matrix = MNAMatrix::stamp_dc(&circuit);
        let solution = matrix.solve_dc().unwrap();
        let conductance = 1e-3 + 1e-12;
        let v = expected / (1. + 1e-6 * conductance);
        close(solution[0], v, 1e-12);
        close(
            matrix.branch_current_solution(&solution)["b1"],
            -v * conductance,
            1e-14,
        );
        let point = spice_core::analysis::ACAnalysis::new(1., 1., 1)
            .run(&circuit)
            .unwrap()
            .remove(0);
        assert_eq!(point.voltages[0].norm(), 0.);
        assert_eq!(point.branch_currents["b1"].norm(), 0.);
    }
}
