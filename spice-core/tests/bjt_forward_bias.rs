use spice_core::{
    analysis::ACAnalysis,
    circuit::elements::{BJTPolarity, BJT},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
};

const K_OVER_Q: f64 = 1.380_649e-23 / 1.602_176_634e-19;
const VT: f64 = K_OVER_Q * 300.15;
const IS: f64 = 1e-21;
const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];

fn close(actual: f64, expected: f64, relative: f64) {
    assert!(
        (actual - expected).abs() <= relative * expected.abs(),
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn small_saturation_current_sweeps_beyond_one_volt_on_either_junction() {
    // With B=C, the source supplies both base and collector currents.
    // With B=E, it supplies the reverse counterpart using BR instead.
    for (kind, sign) in POLARITIES {
        let drive = if sign > 0. { "0 b" } else { "b 0" };
        for (pins, beta) in [("b b 0", 100.), ("0 b b", 4.)] {
            // At IS=1e-39 the required bias also exceeds 80 thermal volts.
            for (celsius, nominal_is) in [(27., IS), (-55., IS), (27., 1e-39)] {
                let deck = format!(
                    "I1 {drive} 1m\nQ1 {pins} Qlow\n\
                     .model Qlow {kind}(IS={nominal_is:e} BF=100 BR=4)\n\
                     .temp {celsius}\n.dc I1 1m 5m 1m\n"
                );
                let mut session = SimulationSession::from_netlist(&deck).unwrap();
                let b = session.circuit().get_node_index("b").unwrap() - 1;
                let RunOutput::DcSweep { result, .. } = session
                    .run(AnalysisRequest::Infer)
                    .unwrap_or_else(|error| panic!("{deck}{error}"))
                else {
                    panic!("expected a DC sweep for {deck}");
                };
                let vt = K_OVER_Q * (273.15 + celsius);
                let is = nominal_is * (vt / VT).powi(3) * (1.11 / VT - 1.11 / vt).exp();
                let scale = is * (1. + 1. / beta);
                assert_eq!(result.node_voltages.len(), 5);
                for (index, row) in result.node_voltages.iter().enumerate() {
                    let current = (index + 1) as f64 * 1e-3;
                    let expected = vt * (current / scale).ln_1p();
                    close(sign * row[b], expected, 1e-8);
                    if index > 0 {
                        // At mA currents the saturation term is negligible,
                        // so each logarithmic current interval has slope VT.
                        let dv = sign * (row[b] - result.node_voltages[index - 1][b]);
                        let ratio = (index + 1) as f64 / index as f64;
                        close(dv / ratio.ln(), vt, 1e-7);
                    }
                }
            }
        }
    }
}

#[test]
fn terminal_currents_and_jacobian_follow_both_exponentials_above_one_volt() {
    let mut transistor = BJT::new("Q1", 1, 2, 3, 0);
    transistor.model.is = IS;
    transistor.model.bf = 100.;
    transistor.model.br = 4.;
    let (be, bc) = (1.1, 1.06);
    let forward = IS * (be / VT).exp_m1();
    let reverse = IS * (bc / VT).exp_m1();
    for (polarity, sign) in [(BJTPolarity::Npn, 1.), (BJTPolarity::Pnp, -1.)] {
        transistor.model.polarity = polarity;
        let (ic, ib, ie, gm, go) = transistor.ebers_moll(sign * be, sign * bc);
        close(ic, sign * (forward - 1.25 * reverse), 1e-12);
        close(ib, sign * (forward / 100. + reverse / 4.), 1e-12);
        close(ie, sign * (reverse - 1.01 * forward), 1e-12);
        close(gm, (forward + IS) / VT, 1e-12);
        close(go, 1.25 * (reverse + IS) / VT, 1e-12);
    }
}

#[test]
fn finite_current_survives_an_exponential_larger_than_f64() {
    // IS = 2^-1040 A and exp(VBE/VT) = 2^1030. Their product is
    // exactly 2^-10 A, although the second factor would overflow.
    let mut transistor = BJT::new("Q1", 1, 2, 3, 0);
    transistor.model.is = f64::MIN_POSITIVE / 2_f64.powi(18);
    let bias = 1030. * std::f64::consts::LN_2 * VT;
    let (ic, _, _, gm, _) = transistor.ebers_moll(bias, 0.);
    close(ic, 1. / 1024., 1e-12);
    close(gm, 1. / (1024. * VT), 1e-12);
}

#[test]
fn diffusion_charge_uses_the_full_high_bias_transport_slope() {
    for (kind, sign) in POLARITIES {
        for (pins, beta, transit) in [("b b 0", 100., 9e-9), ("0 b b", 4., 37e-9)] {
            let circuit = parse_netlist(&format!(
                "I1 0 b DC {} AC 1\nQ1 {pins} Qlow\n\
                 .model Qlow {kind}(IS=1e-21 BF=100 BR=4 TF=9n TR=37n)\n",
                sign * 3e-3
            ))
            .unwrap();
            let b = circuit.get_node_index("b").unwrap() - 1;
            let factor = 1. + 1. / beta;
            let transport_slope = (3e-3 / factor + IS) / VT;
            // The 1 A excitation gives the driving-point impedance directly.
            // Conductance includes the base current contribution. Diffusion
            // capacitance is d(T * I_transport)/dV.
            let points = ACAnalysis::new(1e6, 1e8, 3)
                .run(&circuit)
                .unwrap_or_else(|error| panic!("{kind} ({pins}): {error}"));
            assert_eq!(points.len(), 3);
            for point in points {
                let admittance = point.voltages[b].inv();
                close(admittance.re, factor * transport_slope, 1e-7);
                close(admittance.im / point.omega, transit * transport_slope, 1e-7);
            }
        }
    }
}
