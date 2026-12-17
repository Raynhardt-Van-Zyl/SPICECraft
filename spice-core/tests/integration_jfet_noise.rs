use spice_core::{
    analysis::{
        noise::{KB, T},
        NoiseAnalysis, NoiseType,
    },
    circuit::elements::JFET,
    parser::parse_netlist,
};
use std::f64::consts::TAU;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 1e-7,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn channel_noise_uses_local_transconductance_for_both_polarities_and_lead_orders() {
    // A noiseless 1 kΩ current sensor measures just the channel noise.
    // In saturation gm=2β(Vgs−VTO)(1+λVds), in the ohmic region replace
    // the overdrive with Vds. Use the injecting terminal as the local source.
    for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
        for pins in ["d g 0", "0 g d"] {
            for (drain, gate, gm) in [(5., -0.5, 660e-6), (1., 0., 408e-6)] {
                let circuit = parse_netlist(&format!(
                    "Vd d 0 {}\nVg g 0 DC {} AC 12 45\nHprobe out 0 Vd 1k\n\
                     J1 {pins} M\n.MODEL M {model}(LEVEL=1 BETA=200u VTO=-2 LAMBDA=.02)\n",
                    sign * drain,
                    sign * gate
                ))
                .unwrap();
                let point = NoiseAnalysis::new(1e3, 1e3, 1)
                    .run_with_input(&circuit, "Vg")
                    .unwrap()
                    .remove(0);
                let current = (4. * KB * 300. * (2. / 3.) * gm).sqrt();
                close(point.transfer.re, -gm * 1000.);
                close(point.input_noise.unwrap(), current / gm);
                close(point.output.total_noise, current * 1000.);
                let contributions = &point.output.contributions;
                assert_eq!(contributions.len(), 1);
                assert_eq!(contributions[0].source_name, "J1");
                assert_eq!(contributions[0].noise_type, NoiseType::Thermal);
                close(contributions[0].value, point.output.total_noise);
            }
        }
    }
}

#[test]
fn biased_channel_and_drain_resistor_noise_share_the_complex_load() {
    let circuit = parse_netlist(
        "Vdd supply 0 10\nVg g 0 DC -0.5 AC 1\nRd supply out 1k\nC1 out 0 1u\n\
         J1 out g 0 M\n.MODEL M NJF(BETA=200u VTO=-2 LAMBDA=.02)\n",
    )
    .unwrap();
    // Solve the saturated channel's resistive bias before applying the
    // small-signal impedance to each independent current-noise density.
    let id0 = 200e-6 * 1.5 * 1.5;
    let gds = 0.02 * id0;
    let drain = (10. - 1000. * id0) / (1. + 1000. * gds);
    let gm = 2. * 200e-6 * 1.5 * (1. + 0.02 * drain);
    let channel = (4. * KB * T * (2. / 3.) * gm).sqrt();
    let resistor = (4. * KB * T / 1000.).sqrt();
    for point in NoiseAnalysis::new(1., 1e5, 6).run(&circuit).unwrap() {
        let z = (TAU * point.frequency * 1e-6).hypot(1e-3 + gds).recip();
        assert_eq!(point.contributions.len(), 2);
        assert_eq!(point.contributions[0].source_name, "Rd");
        assert_eq!(point.contributions[1].source_name, "J1");
        close(point.contributions[0].value, resistor * z);
        close(point.contributions[1].value, channel * z);
        close(point.total_noise, channel.hypot(resistor) * z);
    }
}

#[test]
fn zero_gm_and_gate_injection_do_not_add_spurious_sources() {
    for deck in [
        // Gate below pinch-off.
        "Vd d 0 5\nVg g 0 -3\nHprobe out 0 Vd 1k\nJ1 d g 0 M\n",
        // Vds=0 gives nonzero gds but zero gm.
        "Vd d 0 0\nVg g 0 -0.5\nHprobe out 0 Vd 1k\nJ1 d g 0 M\n",
        // Both gate junctions conduct. The level-1 noise model has no
        // separate gate shot term even with a forward current of 1 mA.
        "Ig 0 out 1m\nJ1 0 out 0 M\n",
    ] {
        let circuit = parse_netlist(&format!("{deck}.MODEL M NJF\n")).unwrap();
        let point = NoiseAnalysis::new(1e3, 1e3, 1)
            .run(&circuit)
            .unwrap()
            .remove(0);
        assert_eq!(point.total_noise, 0., "{deck}");
        assert!(point.contributions.is_empty(), "{deck}");
    }
}

#[test]
fn unsupported_typed_access_resistance_is_not_silently_ignored() {
    let mut circuit = parse_netlist("Vg gate 0 -1\nR1 out 0 1k\n").unwrap();
    let mut device = JFET::new(
        "Jbad",
        circuit.get_node_index("out").unwrap(),
        circuit.get_node_index("gate").unwrap(),
        0,
    );
    device.model.rd = 10.;
    circuit.add_element(Box::new(device));
    let error = NoiseAnalysis::new(1e3, 1e3, 1)
        .run(&circuit)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Jbad") && error.contains("unsupported"),
        "{error}"
    );
}

#[test]
fn gate_depletion_filters_resistor_noise_without_generating_extra_noise() {
    // Both junctions are reverse-biased by 1 V. At PB=1 their total
    // incremental capacitance is 3 nF / sqrt(2). The channel is shorted.
    let circuit = parse_netlist(
        "V1 in 0 -1\nR1 in out 10k\nJ1 0 out 0 JM\n.MODEL JM NJF(IS=0 CGS=2n CGD=1n)\n",
    )
    .unwrap();
    let c = 3e-9 / 2f64.sqrt();
    for point in NoiseAnalysis::new(100., 1e6, 5).run(&circuit).unwrap() {
        let expected =
            (4. * KB * T / 1e4).sqrt() / (1e-4 + 1e-12_f64).hypot(TAU * point.frequency * c);
        close(point.total_noise, expected);
        assert_eq!(point.contributions.len(), 1);
        assert_eq!(point.contributions[0].source_name, "R1");
    }
}
