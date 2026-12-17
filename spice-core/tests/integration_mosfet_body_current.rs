use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, DCSweepAnalysis, TransientAnalysis, TransientStartup},
    circuit::elements::VT,
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];
const GMIN: f64 = 1e-12;

#[track_caller]
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-14 + 1e-7 * expected.abs(),
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn dc_pin_currents_and_ac_bulk_conductances_select_one_saturation_current_rule() {
    // For JS=100 A/m² and both areas present, D and S get 5 and 9 nA
    // before multiplying by M. A missing or zero area restores IS on both.
    for (kind, sign) in POLARITIES {
        for (model, geometry, drain, source) in [
            ("", "AD=50p AS=90p", 0., 0.),
            ("IS=3n", "", 3e-9, 3e-9),
            ("IS=3n JS=0", "AD=50p AS=90p", 3e-9, 3e-9),
            ("IS=3n JS=100", "AS=90p", 3e-9, 3e-9),
            ("IS=3n JS=100", "AD=50p AS=0", 3e-9, 3e-9),
            ("JS=100", "AD=50p AS=90p", 5e-9, 9e-9),
            ("IS=3n JS=100", "AD=50p AS=90p", 5e-9, 9e-9),
        ] {
            for (bd, bs) in [(0.22, -0.19), (-0.19, 0.22), (0., 0.)] {
                let vb = sign * 0.15;
                let vd = vb - sign * bd;
                let vs = vb - sign * bs;
                let circuit = parse_netlist(&format!(
                    "Vb b 0 DC {vb} AC 1\nVd d 0 {vd}\nVs s 0 {vs}\n\
                     M1 d 0 s b ch M=1.5 {geometry}\n.MODEL ch {kind}(LEVEL=1 VTO={} {model})",
                    2.5 * sign
                ))
                .unwrap();
                let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
                let ac = ACAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap();
                let current = |is, u: f64| sign * 1.5 * is * (u / VT).exp_m1();
                let slope = |is, u: f64| 1.5 * is * (u / VT).exp() / VT;
                let (id, is) = (current(drain, bd), current(source, bs));
                let (gd, gs) = (slope(drain, bd), slope(source, bs));
                // The gate is off. A unit AC bulk drive perturbs each
                // junction equally. Remove the shunts on the ideal drives.
                for (branch, voltage, bias, gain) in [
                    ("vd", vd, id, gd),
                    ("vs", vs, is, gs),
                    ("vb", vb, -id - is, -gd - gs - GMIN),
                ] {
                    close(state.branch_currents[branch] + GMIN * voltage, bias);
                    close(ac[0].branch_currents[branch].re, gain);
                    close(ac[0].branch_currents[branch].im, 0.);
                }
            }
        }
    }
}

#[test]
fn unequal_current_driven_junctions_follow_the_silicon_bandgap_with_temperature() {
    let vt = |t: f64| VT * t / 300.15;
    let gap = |t: f64| 1.16 - 7.02e-4 * t * t / (t + 1108.);
    let nominal = 293.15;
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "Id d 0 {}\nIs s 0 {}\nM1 d 0 s 0 ch AD=100p AS=300p M=2\n\
             .MODEL ch {kind}(LEVEL=1 TNOM=20 JS=.1 IS=1p VTO={})",
            sign * 100e-6,
            sign * 2e-3,
            sign * 2.5
        ))
        .unwrap();
        for celsius in [20., 100., -20., 27., 20.] {
            circuit.set_temperature(celsius).unwrap();
            let t = celsius + 273.15;
            let factor = (gap(nominal) / vt(nominal) - gap(t) / vt(t)).exp();
            let dc = DCAnalysis::new()
                .run(&circuit)
                .unwrap_or_else(|error| panic!("{kind} at {celsius} °C: {error}"));
            for (pin, saturation, drive) in [("d", 20e-12, 100e-6), ("s", 60e-12, 2e-3)] {
                let u = -sign * dc[circuit.get_node_index(pin).unwrap() - 1];
                let expected = vt(t) * ((drive - GMIN * u) / (saturation * factor)).ln_1p();
                close(u, expected);
            }
        }
    }
}

#[test]
fn large_reverse_to_forward_step_converges_above_one_volt_on_either_pin() {
    // The bulk sees both junctions in parallel. Separate devices exercise
    // one junction at a time with the other shorted to bulk. The high VTO
    // keeps the channel off even in an unbounded resistor-only trial.
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "V1 rail 0 0\nE1 inv 0 rail 0 -1\nRb rail b 1k\nRd inv d 1k\nRs inv s 1k\n\
             Mb 0 0 0 b ch M=2\nMd d 0 0 0 ch M=2\nMs 0 0 s 0 ch M=2\n\
             .MODEL ch {kind}(LEVEL=1 VTO={} IS=1e-21)",
            50. * sign
        ))
        .unwrap();
        let sweep = DCSweepAnalysis::new()
            .sweep_1d(&mut circuit, "V1", -8. * sign, 24. * sign, 2)
            .unwrap();
        for (pin, polarity, saturation) in
            [("b", sign, 4e-21), ("d", -sign, 2e-21), ("s", -sign, 2e-21)]
        {
            let node = circuit.get_node_index(pin).unwrap() - 1;
            close(
                polarity * sweep.node_voltages[0][node],
                -8. / (1. + 1e3 * GMIN),
            );
            let u = polarity * sweep.node_voltages[1][node];
            assert!((1.0..1.5).contains(&u), "{kind} {pin}: {u}");
            let current = (24. - u) / 1e3 - GMIN * u;
            close(u, VT * (current / saturation).ln_1p());
        }
    }
}

#[test]
fn sine_current_turns_on_one_junction_from_zero_with_the_other_tied_to_bulk() {
    // No storage or resistive path other than the numerical shunt.
    // Even the first small current step needs a large junction excursion.
    for (kind, sign) in POLARITIES {
        for pins in ["x 0 0 0", "0 0 x 0"] {
            let circuit = parse_netlist(&format!(
                "I1 x 0 SIN(0 {} 1Meg)\nM1 {pins} ch\n\
                 .MODEL ch {kind}(LEVEL=1 VTO={} IS=1e-21)",
                sign * 1e-3,
                sign * 2.
            ))
            .unwrap();
            let node = circuit.get_node_index("x").unwrap();
            let mut analysis = TransientAnalysis::new(250e-9, 10e-9);
            analysis.timestep_controller.min_timestep = 10e-9;
            let trace = analysis
                .run_window_with_startup(
                    &circuit,
                    0.,
                    Some(10e-9),
                    TransientStartup::OperatingPoint,
                )
                .unwrap();
            assert_eq!(trace.voltages[0][node - 1], 0.);
            assert!(-sign * trace.voltages.last().unwrap()[node - 1] > 1.);
            for (time, voltage) in trace.node_voltage(node) {
                let u = -sign * voltage;
                let drive = 1e-3 * (std::f64::consts::TAU * 1e6 * time).sin();
                close(u, VT * ((drive - GMIN * u) / 1e-21).ln_1p());
            }
        }
    }
}

#[test]
fn nominal_body_conduction_and_storage_match_two_discrete_diodes() {
    // JS times AD/AS and M gives 15 pA and 45 pA. The matching diodes
    // also include the two scaled depletion charges, with no transit time.
    for (kind, sign) in POLARITIES {
        let (drain, source) = if sign > 0. {
            ("b dx", "b sx")
        } else {
            ("dx b", "sx b")
        };
        let circuit = parse_netlist(&format!(
            "Vdrive u 0 PWL(0 0.7 153n 0.7 753n -1.1 1.4u -1.1 2.05u 1.2 2.8u 1.2)
             Ereverse v 0 u 0 -1
             Vb b 0 PWL(0 0 1.3u 0.15 2.8u 0)
             Rd u d 470
             Rs v s 820
             M1 d 0 s b ch M=1.5 AD=100p AS=300p
             .MODEL ch {kind}(LEVEL=1 VTO={} JS=.1 CBD=200p CBS=100p PB=.8 MJ=.5 FC=.5)
             Rdx u dx 470
             Rsx v sx 820
             Dd {drain} dm
             Ds {source} sm
             .MODEL dm D(IS=15p CJO=300p VJ=.8 M=.5 FC=.5)
             .MODEL sm D(IS=45p CJO=150p VJ=.8 M=.5 FC=.5)",
            2.5 * sign
        ))
        .unwrap();
        let col = |name| circuit.get_node_index(name).unwrap() - 1;
        let b = col("b");
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            let mut analysis = TransientAnalysis::new(2.8e-6, 20e-9).with_method(method);
            analysis.timestep_controller.min_timestep = 20e-9;
            let trace = analysis
                .run_window_with_startup(
                    &circuit,
                    0.,
                    Some(20e-9),
                    TransientStartup::OperatingPoint,
                )
                .unwrap();
            for (pin, reference) in [("d", "dx"), ("s", "sx")] {
                let (node, external) = (col(pin), col(reference));
                let biases = || trace.voltages.iter().map(|row| sign * (row[b] - row[node]));
                assert!(biases().any(|u| u < -0.2));
                assert!(biases().any(|u| u > 0.4));
                for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
                    assert!(
                        (row[node] - row[external]).abs() < 1e-7,
                        "{kind} {method:?} {pin} at {time} s: {} vs {} V",
                        row[node],
                        row[external]
                    );
                }
            }
        }
    }
}
