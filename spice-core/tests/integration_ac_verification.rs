use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, ACSweepMode},
    circuit::{
        elements::{Capacitor, Diode, Mosfet, Resistor, VoltageSource},
        Circuit,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::MNAMatrixComplex,
    SpicError,
};
use std::f64::consts::TAU;

#[test]
fn all_sweep_modes_match_the_complex_rc_response_and_endpoint_count() {
    let mut session = SimulationSession::from_netlist(
        "* Low pass\nV1 in 0 DC 0 AC 1\nR1 in out 1k\nC1 out 0 1u\n",
    )
    .unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    for sweep_mode in [
        ACSweepMode::Linear,
        ACSweepMode::Decade,
        ACSweepMode::Octave,
    ] {
        let output = session
            .run(AnalysisRequest::Ac {
                start: 12.34,
                stop: 43210.12,
                points: 11,
                sweep_mode,
            })
            .unwrap();
        let RunOutput::Ac { results, .. } = output else {
            panic!("expected AC results")
        };
        assert_eq!(results.len(), 11);
        assert_eq!(results[0].frequency, 12.34);
        assert_eq!(results[10].frequency, 43210.12);
        for sample in results {
            // H = 1 / (1 + jωRC). The 1 pS shunt changes H by at most 1e-9.
            let response = 1.0 / Complex64::new(1.0, TAU * sample.frequency * 1e-3);
            assert!((sample.voltages[out] - response).norm() < 2e-9);
        }
    }
}

#[test]
fn invalid_and_unrepresentable_grids_fail_before_solving() {
    let circuit = Circuit::new("empty");
    for (start, stop, count) in [
        (1.0, 2.0, 0),
        (1.0, 2.0, usize::MAX),
        (1.0, 2.0, 1_000_001),
        (1.0, 1.0, 2),
        (1.0, 1.0 + f64::EPSILON, 3),
        (0.0, 1.0, 2),
        (-1.0, 1.0, 2),
        (2.0, 1.0, 2),
        (f64::NAN, 1.0, 2),
        (1.0, f64::INFINITY, 2),
        (1.0, f64::MAX, 2),
    ] {
        assert!(matches!(
            ACAnalysis::new(start, stop, count).run(&circuit),
            Err(SpicError::Analysis(_))
        ));
    }
}

#[test]
fn later_frequency_failure_does_not_return_a_partial_sweep() {
    let mut circuit = Circuit::new("capacitor");
    let out = circuit.get_or_create_node("out");
    // A finite capacitance whose susceptance first overflows at the second point.
    circuit.add_element(Box::new(Capacitor::new("C1", out, 0, 1e306)));
    ACAnalysis::new(1.0, 1.0, 1).run(&circuit).unwrap();
    let error = ACAnalysis::new(1.0, 100.0, 2)
        .run(&circuit)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("100 Hz") && error.contains("non-finite"),
        "{error}"
    );
}

#[test]
fn singular_bias_only_blocks_circuits_requiring_an_operating_point() {
    // The parallel inductor imposes a redundant short at DC but has finite AC impedance.
    let mut circuit = parse_netlist("* Inductor\nV1 in 0 AC 1\nL1 in 0 1m\n").unwrap();
    let input = circuit.get_node_index("in").unwrap();
    let analysis = ACAnalysis::new(100.0, 100.0, 1);
    analysis.run(&circuit).unwrap();
    circuit.add_element(Box::new(Diode::new("D1", input, 0)));
    assert!(matches!(
        analysis.run(&circuit),
        Err(SpicError::SingularMatrix)
    ));
}

#[test]
fn diode_ac_conductance_uses_dc_bias() {
    let mut circuit = Circuit::new("diode bias");
    let input = circuit.get_or_create_node("in");
    let mut voltage = VoltageSource::ac("V1", input, 0, 1.0, 0.0);
    voltage.value = 0.5;
    circuit.add_element(Box::new(voltage));
    circuit.add_element(Box::new(Diode::with_params(
        "D1", input, 0, 1e-14, 0.025, 1.0, 0.0,
    )));
    let sample = ACAnalysis::new(10.0, 10.0, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    // dI/dV = IS * exp(V/VT) / VT, plus the 1 pS node shunt.
    let gd = 1e-14 * 20.0_f64.exp() / 0.025;
    assert!((sample.branch_currents["v1"] + gd + 1e-12).norm() < 1e-12);
}

#[test]
fn common_source_gain_uses_dc_transconductance() {
    let mut circuit = Circuit::new("common source");
    let gate = circuit.get_or_create_node("gate");
    let drain = circuit.get_or_create_node("drain");
    let supply = circuit.get_or_create_node("vdd");
    let mut input = VoltageSource::ac("V1", gate, 0, 1.0, 0.0);
    input.value = 1.7;
    circuit.add_element(Box::new(input));
    circuit.add_element(Box::new(VoltageSource::dc("Vdd", supply, 0, 5.0)));
    circuit.add_element(Box::new(Resistor::new("R1", drain, supply, 1e4)));
    circuit.add_element(Box::new(Mosfet::new("M1", drain, gate, 0, 0)));
    let sample = ACAnalysis::new(10.0, 10.0, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    // The default NMOS is saturated. gm = KP * (W/L) * (Vgs-Vt) = 200 uS.
    // -gm * R = -2, to within 4e-8 for the gds floor and node shunt.
    assert!((sample.voltages[drain - 1] + 2.0).norm() < 5e-8);
}

#[test]
fn dense_and_sparse_complex_solves_verify_results_and_reject_invalid_stamps() {
    for sparse in [false, true] {
        let solve = |matrix: &mut MNAMatrixComplex| {
            if sparse {
                matrix.solve_ac_sparse()
            } else {
                matrix.solve_ac()
            }
        };
        let mut m = MNAMatrixComplex::new(1);
        m.eq.add_matrix(0, 0, Complex64::new(1.0, 1.0));
        m.eq.add_rhs(0, Complex64::new(2.0, 0.0));
        assert!((solve(&mut m).unwrap()[0] - Complex64::new(1.0, -1.0)).norm() < 1e-12);
        m.eq.rhs[0].im = f64::NAN;
        assert!(solve(&mut m).is_err());
        m.eq.rhs[0].im = 0.0;
        m.eq.add_matrix(0, 0, Complex64::new(f64::INFINITY, 0.0));
        assert!(solve(&mut m).is_err());
        m.eq.matrix_entries.clear();
        m.eq.matrix_entries.insert((0, 1), Complex64::new(1.0, 0.0));
        assert!(solve(&mut m).is_err());
        m.eq.matrix_entries.clear();
        m.eq.add_matrix(0, 0, Complex64::new(0.25, 0.0));
        m.eq.rhs[0].re = f64::MAX;
        assert!(solve(&mut m).is_err());
    }
}

#[test]
fn grounded_ac_voltage_survives_cancellation_in_a_capacitive_divider() {
    // The source equation imposes V(d) directly, even though LU can
    // recover it by subtracting much larger terms in the capacitor KCL.
    // Check both the imposed voltage and the coupled nodes after recovery.
    let jw = Complex64::new(0.0, TAU * 500e3);
    let drive = Complex64::from_polar(0.1, 17_f64.to_radians());
    for magnitude in [0.0, 2e-16] {
        let circuit = parse_netlist(&format!(
            "Vd d 0 DC 0 AC {magnitude} 31\nC1 d out 15u\nC2 out 0 30u\n\
             Rg out 0 10g\nI1 0 out AC 100m 17\n"
        ))
        .unwrap();
        let d = circuit.get_node_index("d").unwrap() - 1;
        let out = circuit.get_node_index("out").unwrap() - 1;
        let vd = Complex64::from_polar(magnitude, 31_f64.to_radians());
        let vout = (drive + jw * 15e-6 * vd) / (1e-10 + 1e-12 + jw * 45e-6);
        let branch = jw * 15e-6 * (vout - vd) - 1e-12 * vd;
        let mut matrix = MNAMatrixComplex::stamp_ac(&circuit, jw.im);
        matrix.config.use_sparse = false;
        let source = matrix.eq.branch_current_index("vd").unwrap();
        for solution in [matrix.solve_ac(), matrix.solve_ac_sparse()] {
            let x = solution.unwrap();
            assert!((x[d] - vd).norm() <= 1e-12 * magnitude, "{}", x[d]);
            assert!((x[out] - vout).norm() < 1e-17, "{}", x[out]);
            assert!((x[source] - branch).norm() < 1e-15, "{}", x[source]);
        }
    }
}

#[test]
fn constant_behavioral_sources_keep_their_small_signal_impedance() {
    for (source, expected) in [
        // A voltage source has no AC drive and retains its 1 microohm series resistance.
        ("B1 out 0 V=2", 1e-6 / (1000.0 + 1e-6)),
        ("B1 0 out V=2", 1e-6 / (1000.0 + 1e-6)),
        // A floating source ties out to in through that same series resistance.
        ("B1 in out V=2", 1.0),
        // A constant current source is open in AC. Only the 1 pS node shunt remains.
        ("B1 out 0 I=2", 1.0 / (1.0 + 1e-9)),
    ] {
        let deck = format!("* Behavioral impedance\nV1 in 0 DC 5 AC 1\nR1 in out 1k\n{source}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let RunOutput::Ac { results, .. } = session
            .run(AnalysisRequest::Ac {
                start: 10.0,
                stop: 10.0,
                points: 1,
                sweep_mode: ACSweepMode::Linear,
            })
            .unwrap()
        else {
            panic!("expected AC results")
        };
        let actual = results[0].voltages[out];
        assert!(
            (actual - expected).norm() < expected * 1e-10,
            "{source}: {actual}"
        );
    }
}
