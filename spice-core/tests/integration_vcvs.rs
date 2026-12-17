use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, NoiseAnalysis, PoleZeroAnalysis, TransientAnalysis},
    parser::parse_netlist,
    solver::{MNAMatrix, MNAMatrixComplex},
    SpicError,
};
use std::f64::consts::TAU;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9 * expected.abs().max(1.),
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn non_ground_reference_and_microohm_load_preserve_gain_and_signed_current() {
    let circuit = parse_netlist(
        "Vref ref 0 DC 1 AC 0.5\n\
         Bprobe monitor 0 V={1u*I(E1)}\n\
         E1 e ref p ref 2\n\
         Vsense p ref DC 2 AC 1 90 PWL(0 0 1m 3 2m -1)\n\
         Rin p ref 1k\nRe e ref 1u\n",
    )
    .unwrap();
    let index = |name| circuit.get_node_index(name).unwrap() - 1;
    let (e, reference, monitor) = (index("e"), index("ref"), index("monitor"));
    let source = circuit
        .elements()
        .iter()
        .find(|d| d.get_name() == "E1")
        .unwrap();
    assert!(source.capabilities().requires_branch_current);
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    close(dc[reference], 1.);
    close(dc[e] - dc[reference], 4.);
    // The source supplies 4 MA to its positive terminal, so I(E1) = -4 MA.
    close(dc[monitor], -4.);
    let ac = ACAnalysis::new(1000., 1000., 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    assert!((ac.voltages[e] - ac.voltages[reference] - 2. * Complex64::I).norm() < 1e-9);
    assert!((ac.voltages[monitor] + 2. * Complex64::I).norm() < 1e-9);
    assert!((ac.branch_currents["e1"] + 2e6 * Complex64::I).norm() < 1e-7);

    let mut analysis = TransientAnalysis::new(2e-3, 0.25e-3);
    analysis.timestep_controller.min_timestep = analysis.time_step;
    analysis.timestep_controller.max_timestep = analysis.time_step;
    let trace = analysis.run(&circuit).unwrap();
    for (&t, row) in trace.time_points.iter().zip(&trace.voltages).skip(1) {
        let drive = if t <= 1e-3 {
            3e3 * t
        } else {
            3. - 4e3 * (t - 1e-3)
        };
        close(row[reference], 1.);
        close(row[e] - row[reference], 2. * drive);
        close(row[monitor], -2. * drive);
    }
}

#[test]
fn feedback_and_control_polarity_work_in_the_sparse_solver() {
    // Vout = 3 * (Vin - Vout). The input draws only its node shunt current.
    let circuit = parse_netlist("V1 in 0 DC 4 AC 4\nEfb out 0 in out 3\nR1 out 0 1u\n").unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let mut matrix = MNAMatrix::stamp_dc(&circuit);
    let dc = matrix.solve_dc_sparse().unwrap();
    close(dc[out], 3.);
    let currents = matrix.branch_current_solution(&dc);
    close(currents["efb"], -3e6);
    assert!(currents["v1"].abs() < 1e-10);
    let mut matrix = MNAMatrixComplex::stamp_ac(&circuit, 1000.);
    let ac = matrix.solve_ac_sparse().unwrap();
    close(ac[out].re, 3.);
    close(matrix.branch_current_solution(&ac)["efb"].re, -3e6);
}

#[test]
fn reversed_ports_and_forward_current_controls_use_the_same_branch_orientation() {
    let circuit = parse_netlist(
        "V1 in 0 DC 1 AC 1\nF1 f 0 erev 3\nH1 h 0 EREV 5\n\
         Erev 0 out 0 in -2\nR1 out 0 2\nRf f 0 1\nRh h 0 1\n",
    )
    .unwrap();
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    let ac = ACAnalysis::new(1000., 1000., 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    close(ac.branch_currents["erev"].re, -1.);
    for (name, expected) in [("out", -2.), ("f", 3.), ("h", -5.)] {
        let index = circuit.get_node_index(name).unwrap() - 1;
        close(dc[index], expected);
        close(ac.voltages[index].re, expected);
    }
}

#[test]
fn ideal_output_clamps_load_noise_and_adds_no_pole() {
    let circuit = parse_netlist(
        "V1 in 0 AC 1\nR1 in x 1k\nC1 x 0 1u\nE1 out 0 x 0 3\nRload out 0 1u\nCload out 0 1u\n",
    )
    .unwrap();
    // H(s) = 3 / (1 + s*1ms). A capacitor directly across the ideal
    // voltage source draws current but adds no pole to the node voltage.
    let response = PoleZeroAnalysis::new().run(&circuit).unwrap();
    assert!(response.zero_real.is_empty());
    assert_eq!(response.pole_real.len(), 1);
    assert!((response.pole_real[0] + 1000.).abs() < 1e-4);
    assert!(response.pole_imag[0].abs() < 1e-6);

    let noise = NoiseAnalysis::new(1000. / TAU, 1000. / TAU, 1)
        .run_with_input(&circuit, "V1")
        .unwrap()
        .remove(0);
    assert!((noise.transfer - Complex64::new(1.5, -1.5)).norm() < 1e-8);
    let thermal = (4.0_f64 * 1.380649e-23 * 300. * 1000.).sqrt();
    assert!((noise.input_noise.unwrap() / thermal - 1.).abs() < 1e-8);
    assert!(noise
        .output
        .contributions
        .iter()
        .all(|c| c.source_name == "R1"));
}

#[test]
fn case_folded_branch_aliases_are_rejected_before_solution() {
    for duplicate in [
        "Ea out 0 in 0 2\nea out 0 in 0 3",
        "Va out 0 2\nva out 0 3",
        "La out 0 1\nla out 0 2",
        "Ha out 0 V1 1\nha out 0 V1 2",
    ] {
        let circuit = parse_netlist(&format!("V1 in 0 1\n{duplicate}\nR1 out 0 1\n")).unwrap();
        for error in [
            DCAnalysis::new().run(&circuit).unwrap_err(),
            ACAnalysis::new(1., 1., 1).run(&circuit).unwrap_err(),
            TransientAnalysis::new(1., 1.).run(&circuit).unwrap_err(),
        ] {
            assert!(
                matches!(&error, SpicError::Analysis(message) if message.contains("ambiguous branch")),
                "{duplicate} {error}"
            );
        }
    }
}

#[test]
fn contradictory_ideal_voltage_constraints_are_not_smoothed_by_a_series_resistor() {
    let circuit = parse_netlist("V1 in 0 1\nE1 out 0 in 0 2\nV2 out 0 1\n").unwrap();
    assert!(DCAnalysis::new().run(&circuit).is_err());
}
