use num_complex::Complex64;
use spice_core::{
    analysis::{
        noise::{KB, T},
        DistortionAnalysis, NoiseAnalysis, NoiseType,
    },
    circuit::Circuit,
    parser::parse_netlist,
};
use std::f64::consts::TAU;

const RG: f64 = 5000.;
const RD: f64 = 2000.;
const BETA: f64 = 600e-6; // 3 × KP × W / Leff, with Leff = 3 µm − 2 × 0.5 µm.
const GM: f64 = BETA; // 1 V overdrive in saturation.

fn amplifiers(kind: &str, sign: f64) -> [(usize, Circuit); 2] {
    // Compare the scaled instance with three ordinary channels specified
    // directly at their effective length, without either LD or M.
    [
        (
            3,
            "",
            "M1 out g 0 0 ch W=8u L=2u\nM2 out g 0 0 ch W=8u L=2u\nM3 out g 0 0 ch W=8u L=2u",
        ),
        (1, "LD=.5u", "M1 out g 0 0 ch W=8u L=3u M=3"),
    ]
    .map(|(count, ld, devices)| {
        let circuit = parse_netlist(&format!(
            "Vin in 0 DC {} AC 20m\nRg in g 5k\nVdd rail 0 {}\nRd rail out 2k\n\
             {devices}\n.MODEL ch {kind}(LEVEL=1 VTO={sign} KP=50u LAMBDA=0 {ld} \
             CGSO=2n CGDO=5n CGBO=7n)\n",
            sign * 2.,
            sign * 6.
        ))
        .unwrap();
        (count, circuit)
    })
}

// Invert the gate/drain admittance matrix for independent current injections.
// Three channels give Cgs = 48 fF, Cgb = 42 fF, and Cgd = 120 fF.
fn response(omega: f64, ig: Complex64, id: Complex64) -> (Complex64, Complex64) {
    let feedback = Complex64::new(0., omega * 120e-15);
    let gate = Complex64::new(1. / RG, omega * 90e-15) + feedback;
    let drain = 1. / RD + feedback;
    let determinant = gate * drain + feedback * (GM - feedback);
    (
        (drain * ig + feedback * id) / determinant,
        ((feedback - GM) * ig + gate * id) / determinant,
    )
}

fn close(actual: f64, expected: f64) {
    // Ignore the 1 pS numerical shunts, including the gds floor per device.
    assert!(
        (actual - expected).abs() < 1e-7 * expected.abs(),
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn parallel_channels_add_in_noise_power_under_gate_feedback() {
    for (kind, sign) in [("NMOS", 1.), ("PMOS", -1.)] {
        for (count, circuit) in amplifiers(kind, sign) {
            let results = NoiseAnalysis::new(1e7, 1e9, 3)
                .run_with_input(&circuit, "Vin")
                .unwrap();
            assert_eq!(results.len(), 3);
            for (result, frequency) in results.into_iter().zip([1e7, 1e8, 1e9]) {
                close(result.output.frequency, frequency);
                let omega = TAU * frequency;
                let zg = response(omega, Complex64::ONE, Complex64::ZERO).1;
                let zd = response(omega, Complex64::ZERO, Complex64::ONE).1;
                let gain = zg / RG;
                assert!((result.transfer - gain).norm() < 1e-7 * gain.norm());

                let thermal = 4. * KB * T;
                let gate = (thermal / RG).sqrt() * zg.norm();
                let drain = (thermal / RD).sqrt() * zd.norm();
                let channel = (thermal * (2. / 3.) * GM).sqrt() * zd.norm();
                let total = gate.hypot(drain).hypot(channel);
                close(result.output.total_noise, total);
                close(result.input_noise.unwrap(), total / gain.norm());
                assert_eq!(result.output.contributions.len(), 2 + count);
                for source in result.output.contributions {
                    assert_eq!(source.noise_type, NoiseType::Thermal);
                    match source.source_name.as_str() {
                        "Rg" => close(source.value, gate),
                        "Rd" => close(source.value, drain),
                        "M1" | "M2" | "M3" => close(source.value, channel / (count as f64).sqrt()),
                        other => panic!("unexpected noise source {other}"),
                    }
                }
            }
        }
    }
}

#[test]
fn square_law_currents_add_coherently_and_gate_feedback_mixes_the_third_harmonic() {
    for (kind, sign) in [("NMOS", 1.), ("PMOS", -1.)] {
        for (_, circuit) in amplifiers(kind, sign) {
            let results = DistortionAnalysis::new(1e7, 1e9, 3).run(&circuit).unwrap();
            assert_eq!(results.len(), 3);
            for (point, frequency) in results.into_iter().zip([1e7, 1e8, 1e9]) {
                close(point.frequency, frequency);
                // The second harmonic of β v²/2 returns to the gate through
                // Cgd and mixes with the fundamental to drive the drain at 3ω.
                let w = TAU * frequency;
                let (g1, d1) = response(w, (0.02 / RG).into(), Complex64::ZERO);
                let i2 = sign * BETA * g1 * g1 / 4.;
                let (g2, d2) = response(2. * w, Complex64::ZERO, -i2);
                let i3 = sign * BETA * g1 * g2 / 2.;
                let (_, d3) = response(3. * w, Complex64::ZERO, -i3);
                close(point.second_harmonic_amplitude, d2.norm());
                close(point.third_harmonic_amplitude, d3.norm());
                close(
                    point.total_distortion_percent,
                    100. * d2.norm().hypot(d3.norm()) / d1.norm(),
                );
            }
        }
    }
}
