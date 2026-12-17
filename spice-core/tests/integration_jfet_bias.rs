use spice_core::{
    analysis::{
        DCAnalysis, DCSweepAnalysis, ParamSweepAnalysis, SensitivityAnalysis, TransientAnalysis,
    },
    circuit::{
        elements::{Capacitor, JFETPolarity, Resistor, SourceWaveform, VoltageSource, JFET},
        Circuit,
    },
    solver::IntegrationMethod,
};

const R: f64 = 1000.;
const BETA: f64 = 200e-6;
const LAMBDA: f64 = 0.02;
const DEVICES: [(JFETPolarity, f64); 2] =
    [(JFETPolarity::NChannel, 1.), (JFETPolarity::PChannel, -1.)];

fn device(polarity: JFETPolarity, d: usize, g: usize, s: usize) -> JFET {
    let mut j = JFET::new("J1", d, g, s);
    j.model.polarity = polarity;
    j.model.beta = BETA;
    j.model.lambda = LAMBDA;
    j
}

fn close(actual: f64, expected: f64) {
    // Allow for the 1 pS shunt and reverse gate leakage.
    assert!(
        (actual - expected).abs() < 2e-8,
        "{actual:e} != {expected:e}"
    );
}

// Saturation with a resistive drain load, optionally including a capacitor
// under backward Euler. Voltages are relative to the source, reflected for P.
fn saturated_voltage(gate: f64, previous: f64, rc_over_dt: f64) -> f64 {
    let id0 = BETA * (gate + 2.).max(0.).powi(2);
    (5. - R * id0 + rc_over_dt * previous) / (1. + R * id0 * LAMBDA + rc_over_dt)
}

#[test]
fn source_sweeps_rebias_every_trial_and_restore_the_nominal_jfet() {
    for (polarity, sign) in DEVICES {
        for reverse in [false, true] {
            let mut circuit = Circuit::new("mirrored common source");
            let source = circuit.get_or_create_node("ref");
            let supply = circuit.get_or_create_node("rail");
            let gate = circuit.get_or_create_node("gate");
            let output = circuit.get_or_create_node("out");
            circuit.add_element(Box::new(VoltageSource::dc("Vref", source, 0, 0.7)));
            circuit.add_element(Box::new(VoltageSource::dc(
                "Vdd",
                supply,
                source,
                sign * 5.,
            )));
            circuit.add_element(Box::new(VoltageSource::dc("Vg", gate, source, -sign)));
            circuit.add_element(Box::new(Resistor::new("Rd", supply, output, R)));
            let (d, s) = if reverse {
                (source, output)
            } else {
                (output, source)
            };
            circuit.add_element(Box::new(device(polarity, d, gate, s)));

            let sweep = DCSweepAnalysis::new()
                .sweep_1d(&mut circuit, "Vg", -2.5 * sign, 0., 6)
                .unwrap();
            let back = ParamSweepAnalysis::new()
                .sweep_source(&mut circuit, "vg", 0., -2.5 * sign, 6)
                .unwrap();
            for ((vg, forward), backward) in sweep
                .source_values
                .iter()
                .zip(&sweep.node_voltages)
                .zip(back.node_voltages.iter().rev())
            {
                let expected = 0.7 + sign * saturated_voltage(sign * vg, 0., 0.);
                close(forward[output - 1], expected);
                close(backward[output - 1], expected);
            }

            let (dc, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
            let nominal = saturated_voltage(-1., 0., 0.);
            close(dc[output - 1], 0.7 + sign * nominal);
            close(dc[gate - 1], 0.7 - sign);
            assert_eq!(state.node_voltages.len(), circuit.node_count());
            assert_eq!(state.node_voltages[&0], 0.);
            for (i, &value) in dc.iter().enumerate() {
                assert_eq!(state.node_voltages[&(i + 1)], value);
            }
            // dVout/dVg = -gm / (1/Rd + gds), including reversed terminals.
            let sensitivities = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();
            let gain = sensitivities
                .sensitivities
                .iter()
                .find(|s| s.element_name == "Vg")
                .unwrap();
            let gm = 2. * BETA * (1. + LAMBDA * nominal);
            close(gain.sensitivity, -gm / (1. / R + BETA * LAMBDA));
        }
    }
}

#[test]
fn repeated_pwl_gate_bias_uses_the_current_step_and_accepted_capacitor_history() {
    let h = 1e-3;
    let gates = [-2., -2., -1., 0., -1., -2.];
    for (polarity, sign) in DEVICES {
        for capacitance in [0., 1e-7] {
            let mut circuit = Circuit::new("PWL gate");
            let supply = circuit.get_or_create_node("rail");
            let gate = circuit.get_or_create_node("gate");
            let out = circuit.get_or_create_node("out");
            let mut drive = VoltageSource::new("Vg", gate, 0, -2. * sign);
            drive.waveform = Some(SourceWaveform::Pwl {
                points: gates
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i as f64 * h, sign * v))
                    .collect(),
            });
            circuit.add_element(Box::new(drive));
            circuit.add_element(Box::new(VoltageSource::dc("Vdd", supply, 0, sign * 5.)));
            circuit.add_element(Box::new(Resistor::new("Rd", supply, out, R)));
            circuit.add_element(Box::new(device(polarity, out, gate, 0)));
            if capacitance > 0. {
                circuit.add_element(Box::new(Capacitor::new("C1", out, 0, capacitance)));
            }

            let mut analysis =
                TransientAnalysis::new(5. * h, h).with_method(IntegrationMethod::BackwardEuler);
            analysis.timestep_controller.min_timestep = h;
            analysis.timestep_controller.max_timestep = h;
            let trace = analysis.run(&circuit).unwrap();
            assert_eq!(trace.voltages.len(), gates.len());
            let mut previous = 0.;
            for (row, gate_bias) in trace.voltages.iter().zip(gates).skip(1) {
                previous = saturated_voltage(gate_bias, previous, R * capacitance / h);
                close(sign * row[out - 1], previous);
                close(sign * row[gate - 1], gate_bias);
            }
        }
    }
}

#[test]
fn repeated_drain_reversal_obeys_the_ohmic_region_kcl() {
    for (polarity, sign) in DEVICES {
        let mut circuit = Circuit::new("ohmic channel reversal");
        let supply = circuit.get_or_create_node("rail");
        let gate = circuit.get_or_create_node("gate");
        let out = circuit.get_or_create_node("out");
        let mut drive = VoltageSource::new("Vd", supply, 0, 0.);
        drive.waveform = Some(SourceWaveform::Pwl {
            points: vec![
                (0., 0.),
                (1., sign * 0.5),
                (3., -sign * 0.5),
                (5., sign * 0.5),
            ],
        });
        circuit.add_element(Box::new(drive));
        circuit.add_element(Box::new(VoltageSource::dc("Vg", gate, 0, -1.25 * sign)));
        circuit.add_element(Box::new(Resistor::new("Rd", supply, out, R)));
        circuit.add_element(Box::new(device(polarity, out, gate, 0)));

        let mut analysis = TransientAnalysis::new(5., 0.25);
        analysis.timestep_controller.min_timestep = 0.25;
        analysis.timestep_controller.max_timestep = 0.25;
        let trace = analysis.run(&circuit).unwrap();
        assert_eq!(trace.time_points.len(), 21);
        for row in trace.voltages.iter().skip(1) {
            let rail = sign * row[supply - 1];
            let vd = sign * row[out - 1];
            // In the reverse region Vgd = Vgs - Vds becomes the gate drive.
            // Both orientations reduce to this signed quadratic expression.
            let channel = BETA * vd * (2. * (2. - 1.25) - vd) * (1. + LAMBDA * vd.abs());
            close(rail - vd, R * channel);
        }
    }
}

#[test]
fn gate_injection_splits_between_both_junctions() {
    use spice_core::circuit::elements::{CurrentSource, VT};
    for (polarity, sign) in DEVICES {
        let mut circuit = Circuit::new("gate junctions");
        let gate = circuit.get_or_create_node("gate");
        let current = 1e-3;
        circuit.add_element(Box::new(CurrentSource::new("Ig", 0, gate, sign * current)));
        circuit.add_element(Box::new(device(polarity, 0, gate, 0)));

        let dc = DCAnalysis::new().run(&circuit).unwrap();
        let expected = VT * (current / (2. * 1e-14)).ln_1p();
        close(sign * dc[gate - 1], expected);
        let trace = TransientAnalysis::new(1., 1.).run(&circuit).unwrap();
        close(sign * trace.voltages[1][gate - 1], expected);
    }
}
