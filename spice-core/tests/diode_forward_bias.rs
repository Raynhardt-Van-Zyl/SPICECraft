use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis},
    circuit::elements::VT,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
};

const NVT: f64 = 1.5 * VT;

// Intersect the Shockley curve with the resistor load line by bisection,
// independently of the simulator's linearized diode and Newton iteration.
fn junction_voltage(supply: f64, resistance: f64, saturation: f64) -> f64 {
    let (mut lo, mut hi) = (0_f64, supply);
    for _ in 0..64 {
        let v = lo.midpoint(hi);
        if saturation * (v / NVT).exp_m1() > (supply - v) / resistance {
            hi = v;
        } else {
            lo = v;
        }
    }
    lo.midpoint(hi)
}

#[test]
fn floating_diode_sweep_satisfies_both_resistor_load_lines() {
    let mut session = SimulationSession::from_netlist(
        "Vin in 0 5\nR1 in a 100\nD1 a b D\nR2 b 0 100\n\
         .MODEL D D(IS=1e-14 N=1.5)\n.DC Vin 0 5 0.5\n",
    )
    .unwrap();
    let a = session.circuit().get_node_index("a").unwrap() - 1;
    let b = session.circuit().get_node_index("b").unwrap() - 1;
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep")
    };
    assert_eq!(result.node_voltages.len(), 11);
    for (index, row) in result.node_voltages.iter().enumerate() {
        let supply = index as f64 * 0.5;
        let vj = junction_voltage(supply, 200., 1e-14);
        let current = 1e-14 * ((row[a] - row[b]) / NVT).exp_m1();
        assert!((row[a] - row[b] - vj).abs() < 1e-7, "{supply} V");
        assert!(
            ((supply - row[a]) / 100. - current).abs() < 1e-9,
            "{supply} V at a"
        );
        assert!((row[b] / 100. - current).abs() < 1e-9, "{supply} V at b");
    }
}

fn low_saturation_deck(rs: f64, storage: &str) -> String {
    format!(
        "Vin in 0 DC 5 AC 1\nR1 in out 150\nD1 out 0 D\n\
         .MODEL D D(IS=1e-38 N=1.5 RS={rs} {storage})\n"
    )
}

#[test]
fn high_forward_bias_current_and_conductance_share_the_same_operating_point() {
    for rs in [0., 15.] {
        let circuit = parse_netlist(&low_saturation_deck(rs, "")).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let (voltages, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
        let diode = state.diode_state(2).unwrap();
        let vj = junction_voltage(5., 150. + rs, 1e-38);
        // The physical solution lies above the former exponential cutoff.
        assert!(vj > 80. * NVT);
        let current = 1e-38 * (vj / NVT).exp_m1();
        let resistance = rs + NVT / (current + 1e-38);
        let expected = vj + rs * current;
        assert!(
            (voltages[out] - expected).abs() < 1e-7,
            "RS={rs}, got {} V, expected {expected} V",
            voltages[out]
        );
        assert!((diode.current - (5. - voltages[out]) / 150.).abs() < 1e-9);
        assert!((diode.conductance * resistance - 1.).abs() < 1e-7);
    }
}

const STORAGE: &str = "CJO=250p M=0 TT=15n";

#[test]
fn high_forward_bias_ac_gain_uses_the_intrinsic_diffusion_slope() {
    for rs in [0., 15.] {
        let circuit = parse_netlist(&low_saturation_deck(rs, STORAGE)).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let vj = junction_voltage(5., 150. + rs, 1e-38);
        let gj = 1e-38 * (vj / NVT).exp() / NVT;
        let capacitance = 250e-12 + 15e-9 * gj;
        let points = ACAnalysis::new(1e4, 1e8, 5).run(&circuit).unwrap();
        assert_eq!(points.len(), 5);
        for point in points {
            let yj = Complex64::new(gj, point.omega * capacitance);
            let expected = (1. + rs * yj) / (1. + (150. + rs) * yj);
            assert!(
                (point.voltages[out] - expected).norm() < 1e-7 * expected.norm(),
                "RS={rs} at {} rad/s, got {}, expected {expected}",
                point.omega,
                point.voltages[out]
            );
        }
    }
}

#[test]
fn stored_charge_remains_in_equilibrium_above_the_former_exponential_limit() {
    for rs in [0., 15.] {
        let deck = format!("{}.TRAN 1n 100n 0 2n\n", low_saturation_deck(rs, STORAGE));
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let out = session.circuit().get_node_index("out").unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a transient")
        };
        let vj = junction_voltage(5., 150. + rs, 1e-38);
        let expected = vj + rs * (5. - vj) / (150. + rs);
        assert_eq!(result.time_points.first(), Some(&0.));
        assert_eq!(result.time_points.last(), Some(&100e-9));
        for (t, voltage) in result.node_voltage(out) {
            assert!(
                (voltage - expected).abs() < 1e-7,
                "RS={rs} at {t} s, got {voltage} V, expected {expected} V"
            );
        }
    }
}

#[test]
fn first_stamp_and_negligible_series_resistance_preserve_both_load_resistors() {
    for (n, rs) in [(0.3, 0.), (1.5, 1e-20)] {
        let circuit = parse_netlist(&format!(
            "Vin in 0 5\nR1 in a 100\nD1 a b D\nR2 b 0 100\n\
             .MODEL D D(IS=1e-14 N={n} RS={rs})\n"
        ))
        .unwrap();
        let v = DCAnalysis::new().run(&circuit).unwrap();
        let a = v[circuit.get_node_index("a").unwrap() - 1];
        let b = v[circuit.get_node_index("b").unwrap() - 1];
        let i = b / 100.;
        let junction = n * VT * (i / 1e-14).ln_1p();
        assert!((a - b - rs * i - junction).abs() < 1e-8);
        assert!((a + b - 5.).abs() < 1e-8);
    }
}

#[test]
fn subnormal_saturation_current_has_a_finite_voltage_behind_series_resistance() {
    let saturation = 1e-314_f64;
    for rs in [0., 10.] {
        let circuit = parse_netlist(&format!(
            "I1 0 b 1m\nD1 b 0 DD\n.model DD D(IS={saturation:e} RS={rs})\n"
        ))
        .unwrap();
        let voltage = DCAnalysis::new().run(&circuit).unwrap()[0];
        // The 1 pS shunt conducts part of the supplied current. Use the
        // difference of logs because the forward current ratio overflows.
        let i = 1e-3 - voltage * 1e-12;
        let expected = rs * i + VT * (i.ln() - saturation.ln());
        assert!((voltage - expected).abs() < 1e-8, "{rs} Ω, {voltage} V");
    }
}
