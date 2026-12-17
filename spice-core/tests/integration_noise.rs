use spice_core::circuit::elements::VT;
use spice_core::{
    analysis::{
        noise::{total_integrated_noise, KB, Q, T},
        NoiseAnalysis, NoiseType,
    },
    parser::parse_netlist,
};
use std::f64::consts::TAU;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < expected.abs() * 1e-7,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn resistor_noise_is_filtered_at_the_requested_output() {
    let circuit = parse_netlist("* RC\nV1 in 0 DC 3 AC 100\nR1 in out 1k\nC1 out 0 1u\n").unwrap();
    let result = NoiseAnalysis::new(1., 1e5, 6).run(&circuit).unwrap();
    assert_eq!(result.len(), 6);
    assert_eq!(result.last().unwrap().frequency, 1e5);
    for point in result {
        let expected =
            (4. * KB * T * 1000.).sqrt() / (1. + (TAU * point.frequency * 1e-3).powi(2)).sqrt();
        close(point.noise_spectral_density, expected);
        assert_eq!(point.contributions.len(), 1);
        assert_eq!(point.contributions[0].source_name, "R1");
        assert_eq!(point.contributions[0].noise_type, NoiseType::Thermal);
        close(point.contributions[0].value, expected);
    }
}

#[test]
fn resistor_noise_defaults_to_300_kelvin_and_tracks_selected_celsius() {
    let mut circuit = parse_netlist("R1 out 0 1k\n").unwrap();
    let noise = NoiseAnalysis::new(1., 1., 1);
    let expected = |kelvin: f64| (4. * KB * kelvin * 1000.).sqrt();
    close(noise.run(&circuit).unwrap()[0].total_noise, expected(300.));
    for celsius in [-40., 27., 85.] {
        circuit.set_temperature(celsius).unwrap();
        close(
            noise.run(&circuit).unwrap()[0].total_noise,
            expected(celsius + 273.15),
        );
    }
    assert!(circuit.set_temperature(-273.15).is_err());
    close(
        noise.run(&circuit).unwrap()[0].total_noise,
        expected(358.15),
    );
}

#[test]
fn diode_series_noise_tracks_temperature_and_shot_noise_follows_junction_current() {
    let mut circuit =
        parse_netlist("I1 0 out 1m\nD1 out 0 DM\n.MODEL DM D(IS=1e-14 N=1 RS=10 EG=0 XTI=0)\n")
            .unwrap();
    for celsius in [10., 80.] {
        circuit.set_temperature(celsius).unwrap();
        let point = NoiseAnalysis::new(1., 1., 1)
            .run(&circuit)
            .unwrap()
            .remove(0);
        // EG=XTI=0 fixes Is. The junction resistance converts the 2qI
        // current spectrum to voltage. The series resistor contributes 4kTR.
        let kelvin = celsius + 273.15;
        let junction_resistance = (KB * kelvin / Q) / (1e-3 + 1e-14);
        let shot = (2. * Q * 1e-3).sqrt() * junction_resistance;
        let thermal = (4. * KB * kelvin * 10.).sqrt();
        assert_eq!(point.contributions.len(), 2);
        assert_eq!(point.contributions[0].noise_type, NoiseType::Shot);
        assert_eq!(point.contributions[1].noise_type, NoiseType::Thermal);
        close(point.contributions[0].value, shot);
        close(point.contributions[1].value, thermal);
        close(point.total_noise, shot.hypot(thermal));
    }
}

#[test]
fn mosfet_channel_and_drain_resistor_use_the_same_noise_temperature() {
    let mut circuit = parse_netlist(
        "Vdd supply 0 5\nVg gate 0 2\nRd supply out 1k\n\
         M1 out gate 0 0 NM W=10u L=1u\n.MODEL NM NMOS(VTO=1 KP=100u LAMBDA=0 TNOM=85)\n",
    )
    .unwrap();
    circuit.set_temperature(85.).unwrap();
    let point = NoiseAnalysis::new(1., 1., 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    // At TNOM the saturated channel has gm = KP (W/L) (Vgs - VTO) = 1 mS.
    let thermal = 4. * KB * 358.15;
    let load = (thermal * 1000.).sqrt();
    let channel = (thermal * (2. / 3.) * 1e-3).sqrt() * 1000.;
    assert_eq!(point.contributions.len(), 2);
    assert_eq!(point.contributions[0].source_name, "Rd");
    assert_eq!(point.contributions[1].source_name, "M1");
    close(point.contributions[0].value, load);
    close(point.contributions[1].value, channel);
    close(point.total_noise, load.hypot(channel));
}

#[test]
fn independent_sources_add_in_power_and_integrate_over_bandwidth() {
    let circuit =
        parse_netlist("* Independent nodes\nR1 out 0 100\nR2 ref 0 200\nR3 unused 0 3k\n").unwrap();
    let result = NoiseAnalysis::new(10., 110., 2)
        .ref_node("ref")
        .run(&circuit)
        .unwrap();
    let expected = (4. * KB * T * 300.).sqrt();
    assert_eq!(result[0].contributions.len(), 2);
    close(result[0].total_noise, expected);
    close(total_integrated_noise(&result), 10. * expected);
    let common = NoiseAnalysis::new(1., 1., 1)
        .ref_node("out")
        .run(&circuit)
        .unwrap();
    assert_eq!(common[0].total_noise, 0.);
}

#[test]
fn controlled_source_transfers_input_noise_through_a_nonreciprocal_network() {
    let circuit = parse_netlist("* Amplifier\nR1 x 0 1k\nG1 out 0 x 0 2m\nR2 out 0 1k\n").unwrap();
    let result = NoiseAnalysis::new(10., 10., 1).run(&circuit).unwrap();
    // Gain is -2, so the two equal resistors contribute in a 4:1 power ratio.
    close(result[0].total_noise, (4. * KB * T * 1000. * 5.).sqrt());
}

#[test]
fn behavioral_feedback_preserves_correlated_paths_to_a_differential_output() {
    let circuit = parse_netlist(
        "Rin in 0 1k\n\
         Bamp out 0 V={3*V(in)+1k*I(Bamp)+7}\n\
         Rload out 0 1k\nCload out 0 1u\n",
    )
    .unwrap();
    let results = NoiseAnalysis::new(1., 1e5, 6)
        .ref_node("in")
        .run(&circuit)
        .unwrap();
    let thermal = (4. * KB * T * 1000.).sqrt();
    for point in results {
        // I(Bamp) flows out of the load. For Rin's noise, Vout/Vin = 3/(2+jwRC).
        // The same Vin also appears at the reference, so subtract before taking
        // the magnitude. Rload has a separate transfer factor 1/(2+jwRC).
        let wrc = TAU * point.frequency * 1e-3;
        let load = thermal / wrc.hypot(2.);
        let input = load * wrc.hypot(1.);
        assert_eq!(point.contributions.len(), 2);
        assert_eq!(point.contributions[0].source_name, "Rin");
        assert_eq!(point.contributions[1].source_name, "Rload");
        close(point.contributions[0].value, input);
        close(point.contributions[1].value, load);
        close(point.total_noise, input.hypot(load));
    }
}

#[test]
fn behavioral_dc_offset_biases_diode_and_live_gain_transfers_shot_noise() {
    let circuit = parse_netlist(
        "V1 in 0 DC 1 AC 100\nBbias 0 x I={0.5m+0.5m*V(in)}\n\
         D1 x 0 DM\n.MODEL DM D IS=1e-14 N=1\nBout out 0 V={-2*V(x)+3}\n",
    )
    .unwrap();
    let point = NoiseAnalysis::new(1., 1., 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    let expected = 2. * (2. * Q * 1e-3).sqrt() * VT / (1e-3 + 1e-14);
    assert_eq!(point.contributions.len(), 1);
    assert_eq!(point.contributions[0].source_name, "D1");
    assert_eq!(point.contributions[0].noise_type, NoiseType::Shot);
    assert!((point.total_noise / expected - 1.).abs() < 5e-5);
}

#[test]
fn diode_noise_uses_dc_bias_and_differential_resistance() {
    let circuit =
        parse_netlist("* Diode\nI1 0 out 1m\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1\n").unwrap();
    let point = NoiseAnalysis::new(1., 1., 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    let expected = (2. * Q * 1e-3).sqrt() * VT / (1e-3 + 1e-14);
    assert_eq!(point.contributions[0].noise_type, NoiseType::Shot);
    assert!((point.total_noise / expected - 1.).abs() < 5e-5);
}

#[test]
fn invalid_noise_sweeps_and_singular_circuits_fail() {
    let circuit = parse_netlist("* Singular\nV1 out 0 0\nV2 out 0 1\nR1 out 0 1k\n").unwrap();
    for noise in [
        NoiseAnalysis::new(1., 1., 1),
        NoiseAnalysis::new(0., 10., 2),
        NoiseAnalysis::new(1., 10., usize::MAX),
    ] {
        assert!(noise.run(&circuit).is_err());
    }
}

#[test]
fn vccs_gain_does_not_include_a_fictitious_output_shunt() {
    let circuit =
        parse_netlist("* Ideal VCCS\nV1 x 0 DC 1 AC 1\nG1 out 0 x 0 2m\nR2 out 0 1k\n").unwrap();
    let response = spice_core::analysis::ACAnalysis::new(10., 10., 1)
        .run(&circuit)
        .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    close(response[0].voltages[out].re, -2.);
}
