use num_complex::Complex64;
use spice_core::{
    analysis::ACAnalysis,
    circuit::elements::Diode,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::MNAMatrixComplex,
    SpicError,
};
use std::f64::consts::{FRAC_PI_4, TAU};

const SHUNT: f64 = 1e-12;

fn check(actual: Complex64, expected: Complex64) {
    let error = (actual - expected).norm();
    assert!(
        error < 1e-12 + 1e-9 * expected.norm(),
        "{actual} vs {expected}"
    );
}

#[test]
fn netlist_sweep_includes_signed_feedback_phase_and_omits_dc_offsets() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE RC feedback\n\
         .PARAM GAIN=2\n\
         Vin in 0 DC 0 AC 1 45\n\
         Bdrive out 0 V={GAIN*V(in)+1k*I(Vsense)+7}\n\
         Vsense load out 0\n\
         Rload load 0 1k\nCload load 0 1u\n\
         .AC DEC 2 100 1k\n",
    )
    .unwrap();
    let RunOutput::Ac { nodes, results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected AC results");
    };
    let out = nodes.iter().position(|node| node == "out").unwrap();
    let vin = Complex64::from_polar(1.0, FRAC_PI_4);
    assert_eq!(results.len(), 3);
    for point in results {
        // The sense branch points out of the load node. Isense = -Yload * Vout.
        // Substitution in Vout = 2 * Vin + 1000 * Isense gives the closed-loop gain.
        let y = Complex64::new(1e-3 + SHUNT, point.omega * 1e-6);
        let expected = 2.0 * vin / (1.0 + 1000.0 * y);
        check(point.voltages[out], expected);
        check(point.branch_currents["vsense"], -y * expected);
        check(point.branch_currents["bdrive"], -(y + SHUNT) * expected);
    }
}

#[test]
fn floating_current_source_preserves_both_terminal_signs_and_differential_input() {
    let circuit = parse_netlist(
        "Vin time 0 DC 2 AC 2 90\nVref reference 0 DC 1 AC 1\n\
         Bdiff pos neg I={5 + 2*V(time,reference)}\nR1 pos 0 1\nR2 neg 0 2\n",
    )
    .unwrap();
    let point = ACAnalysis::new(1.0, 1.0, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    // The node named 'time' is a circuit reference. The constant 5 A has zero derivative.
    let current = 2.0 * Complex64::new(-1.0, 2.0);
    check(
        point.voltages[circuit.get_node_index("pos").unwrap() - 1],
        -current,
    );
    check(
        point.voltages[circuit.get_node_index("neg").unwrap() - 1],
        2.0 * current,
    );
}

#[test]
fn self_and_forward_behavioral_branch_currents_match_on_dense_and_sparse_solvers() {
    let circuit = parse_netlist(
        "Bcopy 0 copy I={-I(Bfeedback)}\n\
         Bfeedback out 0 V={3+2*V(in)+I(Bfeedback)}\n\
         Vin in 0 AC 1 90\nRload out 0 1\nRcopy copy 0 4\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let copy = circuit.get_node_index("copy").unwrap() - 1;
    for sparse in [false, true] {
        let mut mna = MNAMatrixComplex::stamp_ac(&circuit, TAU);
        let solution = if sparse {
            mna.solve_ac_sparse()
        } else {
            mna.solve_ac()
        }
        .unwrap();
        // I(Bfeedback) = -Vout / 1 ohm, so Vout = 2 * Vin - Vout.
        check(solution[out], Complex64::I);
        check(solution[copy], 4.0 * Complex64::I);
        check(
            mna.branch_current_solution(&solution)["bfeedback"],
            -Complex64::I,
        );
    }
}

#[test]
fn linear_network_uses_complex_inductor_current_even_when_dc_is_singular() {
    let circuit =
        parse_netlist("Vin in 0 AC 1\nL1 in 0 1\nBprobe out 0 V={I(L1)-I(Vin)}\n").unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for point in ACAnalysis::new(1.0, 100.0, 3).run(&circuit).unwrap() {
        // I(L1) = 1/(jωL), with an equal and opposite supply current plus shunt.
        check(
            point.voltages[out],
            Complex64::new(SHUNT, -2.0 / point.omega),
        );
    }
}

#[test]
fn independent_subcircuit_instances_use_local_voltage_and_branch_names() {
    let circuit = parse_netlist(
        ".SUBCKT gain input output\n\
         Vsense input local 0\nR1 local 0 1\nBout output 0 V={V(local)+I(Vsense)}\n.ENDS\n\
         .SUBCKT wrap input output\nXgain input output gain\n.ENDS\n\
         Va a 0 AC 1\nVb b 0 AC 2 90\nXleft a x wrap\nXright b y wrap\n",
    )
    .unwrap();
    let point = ACAnalysis::new(1.0, 1.0, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    check(
        point.voltages[circuit.get_node_index("x").unwrap() - 1],
        2.0 * Complex64::ONE,
    );
    check(
        point.voltages[circuit.get_node_index("y").unwrap() - 1],
        4.0 * Complex64::I,
    );
}

#[test]
fn behavioral_offset_sets_diode_bias_and_gain_drives_its_ac_current() {
    let mut circuit = parse_netlist("Vin in 0 DC 0 AC 1\nBdrive out 0 V={0.5+2*V(in)}\n").unwrap();
    let out = circuit.get_node_index("out").unwrap();
    circuit.add_element(Box::new(Diode::with_params(
        "D1", out, 0, 1e-14, 0.025, 1.0, 0.0,
    )));
    let point = ACAnalysis::new(1.0, 1.0, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    // The DC bias is 0.5 V. dId/dV = Is exp(0.5 / Vt) / Vt.
    let conductance = 1e-14 * 20.0_f64.exp() / 0.025;
    check(point.voltages[out - 1], 2.0 * Complex64::ONE);
    check(
        point.branch_currents["bdrive"],
        -2.0 * (conductance + SHUNT) * Complex64::ONE,
    );
}

#[test]
fn ac_refuses_invalid_references_and_time_varying_or_nonlinear_gain() {
    for (expression, reason) in [
        ("V(absent)-V(absent)", "unknown node"),
        ("I(R1)", "supported AC branch current"),
        ("I(Btime)", "supported AC branch current"),
        ("I(missing)", "unknown device"),
        ("V(in)*V(in)", "non-affine"),
        ("V(in)*TIME", "TIME"),
        ("V(in)+SIN(TIME(1))", "TIME"),
        ("1e308*V(in)*1e308", "non-finite"),
    ] {
        let circuit = parse_netlist(&format!(
            "Vin in 0 AC 1\nBtime bias 0 V={{TIME}}\nBbad out 0 V={{{expression}}}\nR1 out 0 1\n",
        ))
        .unwrap();
        for error in [
            ACAnalysis::new(1.0, 2.0, 2).run(&circuit).unwrap_err(),
            MNAMatrixComplex::stamp_ac(&circuit, TAU)
                .solve_ac()
                .unwrap_err(),
            MNAMatrixComplex::stamp_ac(&circuit, TAU)
                .solve_ac_sparse()
                .unwrap_err(),
        ] {
            assert!(
                matches!(&error,SpicError::Analysis(message) if message.contains("Bbad") && message.contains(reason)),
                "{expression}: {error}"
            );
        }
    }
}

#[test]
fn scalar_branch_accepts_forward_references_and_preserves_complex_current_sign() {
    let circuit = parse_netlist(
        "Bcopy probe 0 V={1u*I(BCONSTANT)}\nVin in 0 AC 1 90\nRin in out 1u\nBconstant out 0 V=7\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let copy = circuit.get_node_index("probe").unwrap() - 1;
    // The offset supplies no excitation. The 1 µΩ source and 1 µΩ feed
    // resistor divide the phasor in half, with current into the source.
    for sparse in [false, true] {
        let mut mna = MNAMatrixComplex::stamp_ac(&circuit, TAU);
        let solution = if sparse {
            mna.solve_ac_sparse()
        } else {
            mna.solve_ac()
        }
        .unwrap();
        check(solution[out], 0.5 * Complex64::I);
        check(solution[copy], 0.5 * Complex64::I);
        check(
            mna.branch_current_solution(&solution)["bconstant"],
            5e5 * Complex64::I,
        );
    }
}
