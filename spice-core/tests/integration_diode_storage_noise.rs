use num_complex::Complex64;
use spice_core::{
    analysis::{
        noise::{KB, Q, T},
        ACSweepMode, NoiseAnalysis, NoiseResult, NoiseType,
    },
    parser::parse_netlist,
};
use std::f64::consts::TAU;

fn contribution(result: &NoiseResult, name: &str, kind: NoiseType) -> f64 {
    result
        .contributions
        .iter()
        .find(|source| source.source_name == name && source.noise_type == kind)
        .unwrap()
        .value
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 1e-7,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn junction_storage_filters_shot_noise_but_not_open_circuit_series_noise() {
    for (rs, cjo, tt) in [
        (25., 1e-9, 0.),
        (25., 0., 20e-9),
        (25., 1e-9, 20e-9),
        (0., 1e-9, 20e-9),
        (25., 0., 0.),
    ] {
        let mut circuit = parse_netlist(&format!(
            "Ibias 0 out DC 1m AC 2\nD1 out 0 DM\n\
             .MODEL DM D(IS=1e-14 RS={rs} CJO={cjo:e} M=0 TT={tt:e} TNOM=60)\n"
        ))
        .unwrap();
        circuit.set_temperature(60.).unwrap();
        let points = NoiseAnalysis::new(0., 100e6, 5)
            .run_sweep_with_input(&circuit, "Ibias", ACSweepMode::Linear)
            .unwrap();
        assert_eq!(points.len(), 5);
        assert_eq!(points[0].output.frequency, 0.);
        let kelvin = 333.15;
        let gj = (1e-3 + 1e-14) * Q / (KB * kelvin);
        let thermal = (4. * KB * kelvin * rs).sqrt();
        for point in points {
            // M=0 fixes the depletion term. Diffusion adds TT * dI/dVj.
            let omega = TAU * point.output.frequency;
            let zj = 1. / Complex64::new(gj, omega * (cjo + tt * gj));
            let shot = (2. * Q * 1e-3).sqrt() * zj.norm();
            let total = shot.hypot(thermal);
            let impedance = zj + rs;
            assert!((point.transfer - impedance).norm() < 1e-7 * impedance.norm());
            close(point.input_noise.unwrap(), total / impedance.norm());
            close(point.output.total_noise, total);
            close(contribution(&point.output, "D1", NoiseType::Shot), shot);
            assert_eq!(
                point.output.contributions.len(),
                if rs > 0. { 2 } else { 1 }
            );
            if rs > 0. {
                close(
                    contribution(&point.output, "D1", NoiseType::Thermal),
                    thermal,
                );
            }
        }
    }
}

#[test]
fn reverse_bias_series_noise_flows_through_the_junction_capacitance() {
    // A 1 kΩ transresistance senses the current into the bias supply.
    // At -1 V the reverse current is effectively -Is and gj is negligible.
    let circuit = parse_netlist(
        "Vbias anode 0 -1\nD1 anode 0 DM\nHsense out 0 Vbias 1k\n\
         .MODEL DM D(IS=1e-12 RS=50 CJO=1n M=0)\n",
    )
    .unwrap();
    for point in NoiseAnalysis::new(1e5, 1e8, 4).run(&circuit).unwrap() {
        let b = TAU * point.frequency * 1e-9;
        let gain = 1000. / (50. * b).hypot(1.);
        let shot = (2. * Q * 1e-12).sqrt() * gain;
        let thermal = (4. * KB * T * 50.).sqrt() * b * gain;
        close(contribution(&point, "D1", NoiseType::Shot), shot);
        close(contribution(&point, "D1", NoiseType::Thermal), thermal);
        close(point.total_noise, shot.hypot(thermal));
    }
}

#[test]
fn loaded_diode_pair_matches_explicit_series_resistors() {
    let simulate = |devices: &str, ra, rb| {
        let circuit = parse_netlist(&format!(
            "Vbias supply 0 2\nRfeed supply out 470\nRret ret 0 47\nCload out 0 100p\n\
             {devices}\n.MODEL DA D(IS=1e-14 RS={ra} CJO=50p TT=20n)\n\
             .MODEL DB D(IS=2e-13 RS={rb} CJO=12p TT=5n)\n"
        ))
        .unwrap();
        NoiseAnalysis::new(1e3, 1e8, 6)
            .ref_node("ret")
            .run_with_input(&circuit, "Vbias")
            .unwrap()
    };
    let internal = simulate("D1 out mid DA\nD2 mid ret DB", 13, 37);
    let external = simulate("Ra out x 13\nD1 x mid DA\nRb mid y 37\nD2 y ret DB", 0, 0);
    for (actual, expected) in internal.iter().zip(&external) {
        close(actual.output.total_noise, expected.output.total_noise);
        close(actual.input_noise.unwrap(), expected.input_noise.unwrap());
        assert_eq!(actual.output.contributions.len(), 6);
        for (diode, resistor) in [("D1", "Ra"), ("D2", "Rb")] {
            close(
                contribution(&actual.output, diode, NoiseType::Shot),
                contribution(&expected.output, diode, NoiseType::Shot),
            );
            close(
                contribution(&actual.output, diode, NoiseType::Thermal),
                contribution(&expected.output, resistor, NoiseType::Thermal),
            );
        }
    }
}
