use spice_core::{
    analysis::{DCAnalysis, DistortionAnalysis, ParamSweepAnalysis},
    circuit::{
        elements::{Mosfet, MosfetPolarity, MosfetState},
        Element, ElementState,
    },
    netlist::assemble_document_with_source_fallback,
    parser::{parse_netlist, parse_netlist_document},
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};

#[test]
fn tied_body_retains_vto_and_reverse_bias_raises_threshold() {
    let mut mos = Mosfet::new("M1", 1, 2, 0, 3);
    mos.model.phi = 0.49;
    mos.model.gamma = 0.4;
    for (polarity, sign) in [(MosfetPolarity::Nmos, 1.), (MosfetPolarity::Pmos, -1.)] {
        mos.model.polarity = polarity;
        mos.model.vt0 = sign * 0.7;
        // At 0.32 V reverse bias, sqrt(phi + Vsb) rises from 0.7 to 0.9.
        for (body, threshold) in [(0., 0.7), (-0.32, 0.78)] {
            let (ids, gm, _) = mos.ids(sign * 1.7, sign * 2.0, sign * body);
            let overdrive: f64 = 1.7 - threshold;
            assert!((gm - 2e-4 * overdrive).abs() < 1e-16);
            assert!((ids - sign * 1e-4 * overdrive.powi(2)).abs() < 1e-16);
        }
    }
}

const PAIR: &str = "* Diode-connected NMOS and reversed PMOS
    M1 n n 0 0 NMOD W=10u L=1u
    M2 0 p p 0 PMOD W=10u L=1u
    I1 0 n 10u
    I2 p 0 10u
    .MODEL NMOD NMOS(LEVEL=1 VTO=0.7 KP=40u PHI=0.6 GAMMA=0.4 TNOM=20)
    .MODEL PMOD PMOS(LEVEL=1 VTO=-0.7 KP=40u PHI=0.6 GAMMA=0.4 TNOM=20)";

#[test]
fn sweep_matches_constant_current_gate_voltages_for_both_polarities() {
    let mut circuit = parse_netlist(PAIR).unwrap();
    let n = circuit.get_node_index("n").unwrap() - 1;
    let p = circuit.get_node_index("p").unwrap() - 1;
    let result = ParamSweepAnalysis::new()
        .sweep_temp(&mut circuit, 100., -20., 4)
        .unwrap();

    // Infer the substrate doping from nominal surface potential. The
    // unknown proportionality factor in intrinsic density cancels.
    let vt = |t: f64| 1.380_649e-23 * t / 1.602_176_634e-19;
    let eg = |t: f64| 1.16 - 7.02e-4 * t.powi(2) / (1108. + t);
    let ni = |t: f64| t.powf(1.5) * (-eg(t) / (2. * vt(t))).exp();
    let nominal = 293.15;
    let doping = ni(nominal) * (0.6 / (2. * vt(nominal))).exp();
    for (temp, volts) in result.step_values.iter().zip(&result.node_voltages) {
        let t = temp + 273.15;
        let phi = 2. * vt(t) * (doping / ni(t)).ln();
        let shift = 0.5 * (phi - 0.6) + 0.4 * (phi.sqrt() - 0.6_f64.sqrt());
        // Saturation gives Vov = sqrt(2I/beta). The work-function
        // shift changes the signed gate voltages by the same amount.
        let beta = 4e-4 * (nominal / t).powf(1.5);
        let magnitude = 0.7 + shift + (2e-5 / beta).sqrt();
        let work_function = (eg(nominal) - eg(t)) / 2.;
        for (node, expected) in [
            (n, work_function + magnitude),
            (p, work_function - magnitude),
        ] {
            assert!(
                (volts[node] - expected).abs() < 1e-7,
                "{temp} °C: {} vs {expected}",
                volts[node]
            );
        }
    }
}

#[test]
fn dc_and_ac_stamps_match_all_four_terminal_derivatives() {
    let mut mos = Mosfet::new("M1", 1, 2, 3, 4);
    mos.model.gamma = 0.5;
    mos.model.lambda = 0.03;
    mos.set_temperature(85.);
    for polarity in [MosfetPolarity::Nmos, MosfetPolarity::Pmos] {
        mos.model.polarity = polarity;
        let sign = if polarity == MosfetPolarity::Nmos {
            1.
        } else {
            -1.
        };
        mos.model.vt0 = 0.7 * sign;
        for (d, s) in [(0.2, 0.), (3., 0.), (0., 0.2), (0., 3.)] {
            let voltages = [d * sign, 1.8 * sign, s * sign, -0.4 * sign];
            let [vd, vg, vs, vb] = voltages;
            let (vgs, vds, vbs) = (vg - vs, vd - vs, vb - vs);
            let (ids, gm, gds) = mos.ids(vgs, vds, vbs);
            let mut state = ElementState::new();
            state.set_mosfet_state(
                0,
                MosfetState {
                    vgs,
                    vds,
                    vbs,
                    ids,
                    gm,
                    gds,
                },
            );
            let mut dc = EquationSystem::new(4);
            let mut ac = ComplexEquationSystem::new(4);
            mos.stamp_operating_point(&mut dc, &state, 0);
            mos.stamp_ac_operating_point(&mut ac, 1e3, &state, 0);
            let mut current = -dc.rhs[0];
            for col in 0..4 {
                let shifted = |delta: f64| {
                    let mut v = voltages;
                    v[col] += delta;
                    mos.ids(v[1] - v[2], v[0] - v[2], v[3] - v[2]).0
                };
                let slope = (shifted(1e-6) - shifted(-1e-6)) / 2e-6;
                let gain = dc.matrix_entries[&(0, col)];
                assert!((gain - slope).abs() < 1e-12, "pin {col}: {slope} vs {gain}");
                assert_eq!(gain, ac.matrix_entries[&(0, col)].re);
                assert_eq!(-gain, ac.matrix_entries[&(2, col)].re);
                current += gain * voltages[col];
            }
            assert!((current - ids).abs() < 1e-16);
        }
    }
}

#[test]
fn distortion_uses_local_channel_orientation_and_scaled_mobility() {
    for pins in ["out g 0 0", "0 g out 0"] {
        let mut circuit = parse_netlist(&format!(
            "VDD rail 0 5\nVG g 0 DC 1.5 AC 10m\nR1 rail out 1k\nM1 {pins} NM W=10u L=1u\n\
             .MODEL NM NMOS(VTO=0.7 KP=20u TNOM=20 GAMMA=0.4)\n"
        ))
        .unwrap();
        circuit.elements_mut()[3].set_temperature(80.);
        let result = &DistortionAnalysis::new(100., 100., 1)
            .run(&circuit)
            .unwrap()[0];
        let beta = 2e-4 * (293.15_f64 / 353.15).powf(1.5);
        // Peak second harmonic of beta/2 * (Vov + A cos wt)^2.
        let expected = beta * 0.01_f64.powi(2) / (4. * (1e-3 + 2e-12));
        assert!((result.second_harmonic_amplitude - expected).abs() < 1e-13);
    }
}

#[test]
fn independent_temperatures_and_nominal_parameters_survive_sweep_errors() {
    let mut circuit = parse_netlist(PAIR).unwrap();
    circuit.elements_mut()[0].set_temperature(41.);
    circuit.elements_mut()[1].set_temperature(7.);
    let before = DCAnalysis::new().run(&circuit).unwrap();
    let mut sweep = ParamSweepAnalysis::new();
    sweep.sweep_temp(&mut circuit, 20., 80., 3).unwrap();
    assert_eq!(before, DCAnalysis::new().run(&circuit).unwrap());
    // At high temperature the calculated surface potential becomes negative.
    let error = sweep.sweep_temp(&mut circuit, 20., 500., 2).unwrap_err();
    assert!(error.to_string().contains("M1"), "{error}");
    assert_eq!(before, DCAnalysis::new().run(&circuit).unwrap());
    sweep.inner.max_iterations = 1;
    assert!(matches!(
        sweep.sweep_temp(&mut circuit, 27., 85., 2),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    for (i, temp) in [(0, 41.), (1, 7.)] {
        let mos = circuit.elements()[i]
            .as_any()
            .downcast_ref::<Mosfet>()
            .unwrap();
        assert!(mos.capabilities().supports_temperature);
        assert_eq!(mos.get_temperature(), temp);
        assert_eq!(mos.model.tnom, 20.);
        assert_eq!(mos.model.phi, 0.6);
        assert_eq!(mos.model.kp, 40e-6);
    }
    assert_eq!(before, DCAnalysis::new().run(&circuit).unwrap());
}

#[test]
fn invalid_mosfet_models_never_silently_use_defaults() {
    for bad in [
        "TNOM=-273.15",
        "KP=0",
        "GAMMA=-1",
        "PHI=0",
        "LAMBDA=-1",
        "LEVEL=2",
    ] {
        for body in [
            "M1 x x 0 0 MBAD",
            ".SUBCKT CELL x\nM1 x x 0 0 MBAD\n.ENDS\nX1 x CELL",
            "D1 z 0\nM1 x x 0 0 MBAD",
        ] {
            let deck = format!("* Invalid MOSFET\n{body}\n.MODEL MBAD PMOS({bad})\n");
            let document = parse_netlist_document(&deck).unwrap();
            let Err(error) = assemble_document_with_source_fallback(&document) else {
                panic!("accepted {deck}");
            };
            assert!(error.to_string().contains("MBAD"), "{deck} -> {error}");
        }
    }
    for bad in ["W=-1u", "L=0"] {
        assert!(parse_netlist(&format!("M1 n n 0 0 NM {bad}\n.MODEL NM NMOS\n")).is_err());
    }
}
