use num_complex::Complex64;
use spice_core::{
    analysis::{
        noise::{KB, Q, T},
        DistortionAnalysis, NoiseAnalysis, NoiseType,
    },
    circuit::Circuit,
    parser::parse_netlist,
};

const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];
const BIASES: [(f64, f64); 3] = [(0.16, -0.05), (-0.05, 0.16), (0., 0.)];
const AREAS: &str = "AD=40p AS=100p";

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-8 * expected.abs(),
        "got {actual:e}, expected {expected:e}"
    );
}

// The grounded gate keeps the channel off in either orientation. Ideal
// 1 kΩ current sensors read the drain, source and combined body currents.
fn clamped((kind, sign): (&str, f64), (bd, bs): (f64, f64), options: &str, areas: &str) -> Circuit {
    parse_netlist(&format!(
        "Vb b 0 DC 0 AC 1m\nVd d 0 DC {} AC .5m 90\nVs s 0 DC {} AC .3m 180\n\
         M1 d 0 s b ch M=2.5 {areas}\n.MODEL ch {kind}(LEVEL=1 {options})\n\
         Hd drain 0 Vd 1k\nHs source 0 Vs 1k\nHb out 0 Vb 1k\n",
        -sign * bd,
        -sign * bs
    ))
    .unwrap()
}

#[test]
fn body_shot_noise_uses_each_physical_junction_current_and_adds_in_power() {
    for polarity in POLARITIES {
        for (bd, bs) in BIASES {
            // JS=200 A/m² gives 8 nA and 20 nA before multiplication.
            // Missing either area falls back to IS for both junctions.
            for (params, areas, drain, source) in [
                ("IS=3n JS=200", AREAS, 20e-9, 50e-9),
                ("JS=200", AREAS, 20e-9, 50e-9),
                ("IS=3n", AREAS, 7.5e-9, 7.5e-9),
                ("IS=3n JS=200", "AS=100p", 7.5e-9, 7.5e-9),
                ("IS=3n JS=200", "AD=40p AS=0", 7.5e-9, 7.5e-9),
                ("JS=200", "AD=40p", 0., 0.),
                ("", AREAS, 0., 0.),
            ] {
                let circuit = clamped(polarity, (bd, bs), params, areas);
                let shot = |saturation: f64, bias: f64| {
                    1e3 * (2. * Q * saturation * (bias / VT).exp_m1().abs()).sqrt()
                };
                let d = shot(drain, bd);
                let s = shot(source, bs);
                for (node, expected, count) in
                    [("drain", d, 1), ("source", s, 1), ("out", d.hypot(s), 2)]
                {
                    let result = NoiseAnalysis::new(1e3, 1e3, 1)
                        .output_node(node)
                        .run(&circuit)
                        .unwrap();
                    let point = &result[0];
                    close(point.total_noise, expected);
                    assert_eq!(
                        point.contributions.len(),
                        if expected == 0. { 0 } else { count }
                    );
                    for entry in &point.contributions {
                        assert_eq!(entry.noise_type, NoiseType::Shot);
                        assert_eq!(entry.source_name, "M1");
                    }
                }
            }
        }
    }
}

#[test]
fn reverse_junction_shot_and_channel_thermal_noise_share_the_loaded_drain() {
    // Vov=1 V, gm=1 mS, saturated channel current=500 µA. The reverse
    // junction current reaches M*IS=4 µA to better than double precision.
    let dc = (5e-3 - 500e-6 - 4e-6) / (1e-3 + 1e-12);
    let cap = 200e-12 / (1. + dc / 0.8_f64).sqrt();
    let resistor = (4. * KB * T * 1e-3).sqrt();
    let channel = (4. * KB * T * (2. / 3.) * 1e-3).sqrt();
    let shot = (2. * Q * 4e-6).sqrt();
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "Vdd rail 0 {}\nVg g 0 DC {} AC 1\nRd rail out 1k\n\
             M1 out g 0 0 ch W=5u L=1u M=2\n\
             .MODEL ch {kind}(VTO={sign} KP=100u LAMBDA=0 IS=2u CBD=100p PB=.8 MJ=.5)\n",
            5. * sign,
            2. * sign
        ))
        .unwrap();
        let points = NoiseAnalysis::new(1e3, 1e8, 6).run(&circuit).unwrap();
        assert_eq!(points.len(), 6);
        for point in points {
            let omega = std::f64::consts::TAU * point.frequency;
            let z = (1e-3_f64 + 2e-12).hypot(omega * cap).recip();
            close(point.total_noise, z * resistor.hypot(channel).hypot(shot));
            assert_eq!(point.contributions.len(), 3);
            for entry in point.contributions {
                let current = match (entry.source_name.as_str(), entry.noise_type) {
                    ("Rd", NoiseType::Thermal) => resistor,
                    ("M1", NoiseType::Thermal) => channel,
                    ("M1", NoiseType::Shot) => shot,
                    other => panic!("unexpected contribution {other:?}"),
                };
                close(entry.value, z * current);
            }
        }
    }
}

#[test]
fn clamped_body_harmonics_sum_conduction_and_depletion_at_their_own_frequencies() {
    // All terminal harmonics are clamped, so only direct quadratic and
    // cubic forcing is present. The two complex drives differ in phase.
    let vbd = Complex64::new(1e-3, -0.5e-3);
    let vbs = Complex64::new(1.3e-3, 0.);
    for (kind, sign) in POLARITIES {
        for (bd, bs) in BIASES {
            for (params, drain, source, cd, cs) in [
                ("IS=3n", 7.5e-9, 7.5e-9, 0., 0.),
                ("IS=3n JS=200", 20e-9, 50e-9, 0., 0.),
                (
                    "IS=3n JS=200 CBD=40p CBS=10p PB=.8 MJ=.5",
                    20e-9,
                    50e-9,
                    100e-12,
                    25e-12,
                ),
            ] {
                let circuit = clamped((kind, sign), (bd, bs), params, AREAS);
                let points = DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap();
                assert_eq!(points.len(), 3);
                for point in points {
                    // Differentiate Is*expm1(v/VT) and C0/sqrt(1-v/PB)
                    // in forward-positive coordinates, then restore polarity.
                    let derivatives = |bias: f64, saturation: f64, c0: f64| {
                        let current = saturation * (bias / VT).exp();
                        let gap = 0.8 - bias;
                        let c = c0 * (0.8 / gap).sqrt();
                        let h2 =
                            Complex64::new(current / VT.powi(2), 2. * point.omega * c * 0.5 / gap);
                        let h3 = Complex64::new(
                            current / VT.powi(3),
                            3. * point.omega * c * 0.75 / gap.powi(2),
                        );
                        (sign * h2, h3)
                    };
                    let (d2, d3) = derivatives(bd, drain, cd);
                    let (s2, s3) = derivatives(bs, source, cs);
                    let i2 = (d2 * vbd.powu(2) + s2 * vbs.powu(2)) / 4.;
                    let i3 = (d3 * vbd.powu(3) + s3 * vbs.powu(3)) / 24.;
                    close(point.second_harmonic_amplitude, 1e3 * i2.norm());
                    close(point.third_harmonic_amplitude, 1e3 * i3.norm());
                }
            }
        }
    }
}

#[test]
fn complementary_body_currents_cancel_even_orders_but_add_odd_orders() {
    // The NMOS drain and PMOS source each see 120 mV of forward bias
    // with the same physical AC swing. Each has M*JS*area = 2 nA.
    let circuit = parse_netlist(
        "Vd d 0 DC -.12 AC 1m\nVs s 0 DC .12 AC 1m\nVb b 0 0\n\
         Mn d 0 0 b nch M=2 AD=10p AS=30p\nMp 0 0 s b pch M=1.25 AD=20p AS=8p\n\
         .MODEL nch NMOS(JS=100)\n.MODEL pch PMOS(JS=200)\nHb out 0 Vb 1k\n",
    )
    .unwrap();
    let point = &DistortionAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap()[0];
    let i3 = 2. * 2e-9 * (0.12 / VT).exp() * (1e-3 / VT).powi(3) / 24.;
    assert!(point.second_harmonic_amplitude < 1e-17);
    close(point.third_harmonic_amplitude, 1e3 * i3);
}
