use num_complex::Complex64 as C;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, PoleZeroAnalysis},
    parser::parse_netlist,
    solver::MNAMatrixComplex,
};
use std::f64::consts::TAU;

const GMIN: f64 = 1e-12;

fn near(actual: C, expected: C, relative: f64) {
    assert!(
        (actual - expected).norm() <= relative * expected.norm() + 1e-15,
        "expected {expected}, got {actual}",
    );
}

#[test]
fn series_junction_has_the_expected_ac_transfer_pole_and_zero() {
    let circuit = parse_netlist(
        "V1 in 0 DC 0 AC 1\nR1 in out 1k\nD1 out 0 DM\n.MODEL DM D(IS=1p VT=25m RS=250 CJO=1n M=0)\n",
    ).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let r = 1e3;
    let rs = 250.;
    let gj = 1e-12 / 0.025; // Zero junction bias.
    let cap = 1e-9;
    let k = 1. + r * GMIN;
    // Yj = gj + sC. Eliminating the internal anode gives
    // H = (1 + Rs Yj) / [k (1 + Rs Yj) + R Yj].
    for point in ACAnalysis::new(1e2, 1e8, 7).run(&circuit).unwrap() {
        let y = C::new(gj, point.omega * cap);
        let numerator = 1. + rs * y;
        near(
            point.voltages[out],
            numerator / (k * numerator + r * y),
            1e-11,
        );
        assert_eq!(point.voltages.len(), 2);
        assert_eq!(point.branch_currents.len(), 1);
        assert!(point.branch_currents.contains_key("v1"));
    }
    let roots = PoleZeroAnalysis::new().run(&circuit).unwrap();
    assert_eq!(roots.pole_real.len(), 1);
    assert_eq!(roots.zero_real.len(), 1);
    near(
        C::new(roots.pole_real[0], roots.pole_imag[0]),
        C::new(-(gj + k / (k * rs + r)) / cap, 0.),
        1e-7,
    );
    near(
        C::new(roots.zero_real[0], roots.zero_imag[0]),
        C::new(-(gj + 1. / rs) / cap, 0.),
        1e-7,
    );
}

#[test]
fn diffusion_and_depletion_use_the_internal_dc_bias_between_floating_terminals() {
    // The terminal bias is 0.3 V. Solve Vj + Rs Is (exp(Vj/VT)-1) = 0.3
    // independently by bisection. The drive difference is 0.75 V.
    let (mut lo, mut hi) = (0_f64, 0.3_f64);
    for _ in 0..80 {
        let v = lo.midpoint(hi);
        if v + 100. * 1e-7 * (v / 0.025).exp_m1() > 0.3 {
            hi = v;
        } else {
            lo = v;
        }
    }
    let gj = 1e-7 * (lo / 0.025).exp() / 0.025;
    for cjo in [0., 50e-12] {
        let circuit = parse_netlist(&format!(
            "Vp p 0 DC 0.4 AC 1\nVn n 0 DC 0.1 AC 0.25\nD1 p n DM\n\
             .MODEL DM D(IS=100n VT=25m RS=100 TT=7.5n CJO={cjo} VJ=0.9 M=0.5)\n"
        ))
        .unwrap();
        let cap = 7.5e-9 * gj + cjo / (1. - lo / 0.9).sqrt();
        for point in ACAnalysis::new(1e3, 1e9, 4).run(&circuit).unwrap() {
            let y = C::new(gj, point.omega * cap);
            let current = 0.75 * y / (1. + 100. * y);
            near(point.branch_currents["vp"], -current - GMIN, 1e-8);
            near(point.branch_currents["vn"], current - GMIN * 0.25, 1e-8);
            assert_eq!(point.voltages.len(), 2);
            assert_eq!(point.branch_currents.len(), 2);
        }
    }
}

#[test]
fn biased_diode_matches_an_explicit_series_resistor() {
    let build = |series, anode, rs| {
        parse_netlist(&format!(
            "V1 in 0 DC 0.9 AC 1 35\nR1 in out 1k\n{series}\nD1 {anode} 0 DM\n\
             .MODEL DM D(IS=1e-14 RS={rs} CJO=120p TT=20n VJ=0.8 M=0.3)\n"
        ))
        .unwrap()
    };
    let hidden = build("", "out", 330);
    let explicit = build("Rs out junction 330", "junction", 0);
    let ac = ACAnalysis::new(100., 1e8, 7);
    let out = hidden.get_node_index("out").unwrap() - 1;
    let public = explicit.get_node_index("out").unwrap() - 1;
    for (a, b) in ac
        .run(&hidden)
        .unwrap()
        .iter()
        .zip(ac.run(&explicit).unwrap())
    {
        // The explicit node alone has an additional 1 pS ground shunt.
        near(a.voltages[out], b.voltages[public], 1e-7);
        near(a.branch_currents["v1"], b.branch_currents["v1"], 1e-7);
    }
}

#[test]
fn hidden_anodes_are_private_and_frequency_independent_on_dense_and_sparse_paths() {
    let circuit = parse_netlist(
        "V1 in 0 DC 0 AC 1\nR1 in out 1k\n\
         D1 out 0 Dcap\nD2 0 out Ddiff\nD3 out 0 Dplain\nD4 out 0 Ddirect\n\
         .MODEL Dcap D(RS=100 CJO=10p)\n.MODEL Ddiff D(RS=150 TT=5n)\n\
         .MODEL Dplain D(RS=50)\n.MODEL Ddirect D(CJO=12p TT=1n)\n",
    )
    .unwrap();
    let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    for omega in [0., TAU * 1e6] {
        let mut mna = MNAMatrixComplex::stamp_ac_operating_point(&circuit, omega, &state);
        // Two public voltages, one voltage-source branch, two private anodes.
        assert_eq!(mna.eq.node_unknowns, 2);
        assert_eq!(mna.eq.num_nodes, 5);
        assert_eq!(mna.eq.branch_current_index("V1"), Some(2));
        assert_eq!(mna.eq.branch_current_index("D1"), None);
        assert_eq!(
            mna.eq.rhs.as_slice(),
            &[C::ZERO, C::ZERO, C::ONE, C::ZERO, C::ZERO]
        );
        let dense = mna.solve_ac().unwrap();
        let sparse = mna.solve_ac_sparse().unwrap();
        for (&a, &b) in dense.iter().zip(&sparse) {
            near(a, b, 1e-8);
        }
        assert_eq!(mna.node_solution(&dense).len(), 2);
        assert_eq!(mna.branch_current_solution(&dense).len(), 1);
    }
}
