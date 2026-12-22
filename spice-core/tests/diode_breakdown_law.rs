use spice_core::{
    analysis::DCAnalysis,
    circuit::{elements::Diode, Circuit},
    parser::parse_netlist,
    solver::{MNAMatrix, MNAMatrixComplex},
};

fn clamp(deck: &str, bv: f64, rs: f64, nbv: f64) -> Circuit {
    let mut circuit = parse_netlist(deck).unwrap();
    let out = circuit.get_node_index("out").unwrap();
    let mut diode = Diode::new("DZ", 0, out);
    diode.bv = Some(bv);
    diode.nbv = Some(nbv);
    diode.rs = rs;
    circuit.add_element(Box::new(diode));
    circuit
}

#[test]
fn reverse_current_drive_reaches_the_specified_knee() {
    for rs in [0., 4., 100.] {
        for nbv in [1., 1.2, 2.] {
            let c = clamp("I1 0 out 1m", 5., rs, nbv);
            let v = DCAnalysis::new().run(&c).unwrap()[0];
            assert!(
                (v - (5. + rs * 1e-3)).abs() < 2e-8,
                "rs={rs} nbv={nbv}: {v}"
            );
        }
    }
}

#[test]
fn voltage_driven_clamp_preserves_signed_branch_current() {
    let c = clamp("V1 in 0 10\nR1 in out 1k", 5.1, 0., 1.);
    let (nodes, state) = DCAnalysis::new().operating_point_state(&c).unwrap();
    assert!((nodes[1] - 5.1408886979).abs() < 5e-8, "{nodes:?}");
    assert!((state.branch_currents["v1"] + 4.8591113e-3).abs() < 1e-10);
}

#[test]
fn invalid_programmatic_knee_is_not_silently_dropped() {
    for bv in [f64::NAN, 0., 0.5] {
        let c = clamp("V1 in 0 10\nR1 in out 1k", bv, 0., 1.);
        for error in [
            DCAnalysis::new().run(&c).unwrap_err(),
            MNAMatrix::stamp_dc(&c).solve_dc().unwrap_err(),
            MNAMatrixComplex::stamp_ac(&c, 1e4).solve_ac().unwrap_err(),
        ] {
            let error = error.to_string();
            assert!(error.contains("DZ") && error.contains("BV"), "{error}");
        }
    }
}
