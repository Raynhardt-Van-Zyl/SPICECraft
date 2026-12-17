use num_complex::Complex64;
use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist};

const LOAD: f64 = 1e-3 + 1e-12; // 1 kΩ plus the solver shunt
const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];

fn check(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-8 * expected + 1e-20,
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn physical_body_junctions_keep_their_bias_and_polarity_when_the_channel_reverses() {
    // Prescribed voltages prevent harmonic feedback. The grounded gate keeps
    // the channel off. A fixed NMOS adds a known even-order current to the
    // body readout so that reversing the PMOS charge sign changes its magnitude.
    let vb = Complex64::new(2e-3, 0.);
    let vbd = vb - Complex64::new(0., 1e-3);
    let vbs = vb - Complex64::new(-0.5e-3, 0.);
    for (kind, sign) in POLARITIES {
        for (d, s) in [(0.1, 0.7), (0.7, 0.1)] {
            let circuit = parse_netlist(&format!(
                "VB b 0 DC 0 AC 2m\nVD d 0 DC {} AC 1m 90\nVS s 0 DC {} AC .5m 180\n\
                 M1 d 0 s b ch M=2.5\nMref 0 0 0 b ref\nF1 out 0 VB 1\nR1 out 0 1k\n\
                 .model ch {kind}(CBD=80p CBS=24p)\n.model ref NMOS(CBS=53p)\n",
                sign * d,
                sign * s
            ))
            .unwrap();
            // Differentiate C(v) = C0 / sqrt(1 - polarity*v/0.8).
            let derivatives = |c0: f64, reverse_bias: f64, polarity: f64| {
                let gap = 0.8 + reverse_bias;
                let c = c0 * (0.8 / gap).sqrt();
                (polarity * c / (2. * gap), 0.75 * c / gap.powi(2))
            };
            let (d2, d3) = derivatives(2.5 * 80e-12, d, sign);
            let (s2, s3) = derivatives(2.5 * 24e-12, s, sign);
            let (r2, r3) = derivatives(53e-12, 0., 1.);
            let q2 = (d2 * vbd.powu(2) + s2 * vbs.powu(2) + r2 * vb.powu(2)) / 4.;
            let q3 = (d3 * vbd.powu(3) + s3 * vbs.powu(3) + r3 * vb.powu(3)) / 24.;
            for point in DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap() {
                check(
                    point.second_harmonic_amplitude,
                    2. * point.omega * q2.norm() / LOAD,
                );
                check(
                    point.third_harmonic_amplitude,
                    3. * point.omega * q3.norm() / LOAD,
                );
            }
        }
    }
}

#[test]
fn loaded_body_mixes_the_second_harmonic_back_into_the_third() {
    // With both diffusions grounded the body sees a single nonlinear
    // capacitance. Solve KCL at each harmonic, including H1 × H2 at 3ω.
    let c = 60e-12;
    let q3 = 0.25 * 1.25 * c / 0.9_f64.powi(2);
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "V1 in 0 DC 0 AC 1m\nR1 in out 1k\nM1 0 0 0 out ch\n\
             .model ch {kind}(CBS=50p CBD=10p PB=.9 MJ=.25)\n"
        ))
        .unwrap();
        let q2 = sign * 0.25 * c / 0.9;
        for point in DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap() {
            let jw = Complex64::new(0., point.omega);
            let y = |n: f64| LOAD + n * jw * c;
            let v1 = 1e-6 / y(1.);
            let v2 = -2. * jw * q2 * v1.powu(2) / (4. * y(2.));
            let v3 = -3. * jw * (q2 * v1 * v2 / 2. + q3 * v1.powu(3) / 24.) / y(3.);
            check(point.second_harmonic_amplitude, v2.norm());
            check(point.third_harmonic_amplitude, v3.norm());
        }
    }
}

#[test]
fn graded_junctions_reject_the_join_but_constant_capacitors_remain_linear() {
    for (kind, sign) in POLARITIES {
        for (name, pins, cap) in [("BS", "0 0 x 0", "CBS"), ("BD", "x 0 0 0", "CBD")] {
            let run = |bias: f64, grading: f64| {
                let circuit = parse_netlist(&format!(
                    "Vx x 0 DC {} AC 1m\nM1 {pins} ch\nF1 out 0 Vx 1\nR1 out 0 1k\n\
                     .model ch {kind}({cap}=100p MJ={grading})\n",
                    -sign * bias
                ))
                .unwrap();
                DistortionAnalysis::new(1e6, 1e6, 1).run(&circuit)
            };
            let error = run(0.4, 0.5).unwrap_err().to_string();
            assert!(
                error.contains("M1") && error.contains(name) && error.contains("FC"),
                "{error}"
            );
            let linear = &run(0.4, 0.).unwrap()[0];
            check(linear.second_harmonic_amplitude, 0.);
            check(linear.third_harmonic_amplitude, 0.);

            // Above FC*PB, capacitance follows its tangent at the join.
            // With the terminal voltage prescribed, charge is only quadratic.
            let tangent = &run(0.5, 0.5).unwrap()[0];
            let slope = 100e-12 * 0.5 / (0.8 * 0.5_f64.powf(1.5));
            check(
                tangent.second_harmonic_amplitude,
                2. * tangent.omega * slope * 1e-6 / (4. * LOAD),
            );
            check(tangent.third_harmonic_amplitude, 0.);
        }
    }
}
