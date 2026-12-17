use num_complex::Complex64;
use spice_core::{
    analysis::{ACSweepMode, DistortionAnalysis},
    parser::parse_netlist,
    SpicError,
};
use std::f64::consts::TAU;

const LOAD: f64 = 1e-3 + 1e-12; // 1 kΩ and the node shunt
const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;

fn check(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-7 * expected.abs() + 1e-20,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn prescribed_junction_voltages_match_fourier_projection_of_base_charge() {
    for (model, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        // Independent voltage sources suppress harmonic feedback. F1
        // copies the base current into a resistive readout. The two
        // reverse-biased junctions have distinct biases, phases and grades.
        let circuit = parse_netlist(&format!(
            "VB b 0 DC {} AC 10m\nVC c 0 DC {} AC 8m 90\nQ1 c b 0 QT\n\
             F1 out 0 VB 1\nR1 out 0 1k\n.MODEL QT {model}(IS=1e-30 TF=0 TR=0 \
             CJE=100p VJE=0.7 MJE=0.5 CJC=60p VJC=0.8 MJC=0.3 FC=0.5)\n",
            -0.2 * sign,
            0.1 * sign
        ))
        .unwrap();
        // Integrate C(V) in closed form and project Q(t) directly, without
        // using the device's Taylor coefficients. Extrapolation from half
        // drive cancels the leading higher-order contribution (order k+2).
        let charge = |v: f64, c: f64, vj: f64, m: f64| {
            sign * c * vj * (1.0 - (1.0 - sign * v / vj).powf(1.0 - m)) / (1.0 - m)
        };
        let harmonic_charge = |order: i32| {
            let project = |scale: f64| {
                let mut sum = Complex64::ZERO;
                for n in 0..128 {
                    let angle = TAU * f64::from(n) / 128.0;
                    let vb = -0.2 * sign + scale * 0.010 * angle.cos();
                    let vc = 0.1 * sign - scale * 0.008 * angle.sin();
                    let q = charge(vb, 100e-12, 0.7, 0.5) + charge(vb - vc, 60e-12, 0.8, 0.3);
                    sum += Complex64::from_polar(q, -f64::from(order) * angle);
                }
                sum * (2.0 / 128.0)
            };
            ((4.0 * 2f64.powi(order) * project(0.5) - project(1.0)) / 3.0).norm()
        };
        let q2 = harmonic_charge(2);
        let q3 = harmonic_charge(3);
        for point in DistortionAnalysis::new(1e3, 1e7, 3).run(&circuit).unwrap() {
            check(
                point.second_harmonic_amplitude,
                2.0 * point.omega * q2 / LOAD,
            );
            check(
                point.third_harmonic_amplitude,
                3.0 * point.omega * q3 / LOAD,
            );
        }
    }
}

#[test]
fn loaded_base_mixes_conduction_and_displacement_currents_at_each_harmonic() {
    for (model, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        let circuit = parse_netlist(&format!(
            "V1 in 0 DC 0 AC 1m 31\nR1 in out 1k\nQ1 0 out 0 QT\n\
             .MODEL QT {model}(IS=1e-7 BF=1 BR=1 CJE=100p CJC=0 VJE=0.75 MJE=0.5 TF=0 TR=0)\n"
        ))
        .unwrap();
        // At zero bias, both base diodes conduct in parallel. Only the
        // BE junction stores charge. Solve the scalar KCL at each order,
        // including the return of the H2 voltage into the H3 current.
        let g = 2e-7 / VT;
        let c = 100e-12;
        for point in DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap() {
            let y = |k: f64| Complex64::new(LOAD + g, k * point.omega * c);
            let second = |k: f64| sign * Complex64::new(g / VT, k * point.omega * c * 0.5 / 0.75);
            let third = Complex64::new(
                g / VT.powi(2),
                3.0 * point.omega * c * 0.5 * 1.5 / 0.75f64.powi(2),
            );
            let v1 = Complex64::from_polar(1e-6, 31.0_f64.to_radians()) / y(1.0);
            let v2 = -second(2.0) * v1.powu(2) / (4.0 * y(2.0));
            let v3 = -(second(3.0) * v1 * v2 / 2.0 + third * v1.powu(3) / 24.0) / y(3.0);
            check(point.second_harmonic_amplitude, v2.norm());
            check(point.third_harmonic_amplitude, v3.norm());
        }
    }
}

#[test]
fn forward_continuation_is_quadratic_in_charge_and_rejects_the_join() {
    for (model, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        for (junction, caps) in [("BE", "CJE=100p CJC=0"), ("BC", "CJE=0 CJC=100p")] {
            let run = |bias: f64| {
                let circuit = parse_netlist(&format!(
                    "VB b 0 DC {} DISTOF1 1m\nQ1 0 b 0 QT\nF1 out 0 VB 1\nR1 out 0 1k\n\
                     .MODEL QT {model}(IS=1e-30 {caps} VJE=0.75 VJC=0.75 MJE=0.5 MJC=0.5 FC=0.5 TF=0 TR=0)\n",
                    sign * bias
                ))
                .unwrap();
                DistortionAnalysis::new(1e6, 2e6, 1).run_sweep(&circuit, ACSweepMode::Linear)
            };
            // Above FC*VJ, C(V) follows its tangent at FC*VJ. A prescribed
            // sinusoidal voltage then gives no third harmonic of charge.
            let slope = 100e-12 * 0.5 / 0.75 / 0.5f64.powf(1.5);
            for point in run(0.5).unwrap() {
                let expected = 2.0 * point.omega * slope * 1e-6 / (4.0 * LOAD);
                check(point.second_harmonic_amplitude, expected);
                check(point.third_harmonic_amplitude, 0.0);
            }
            let error = run(0.375).unwrap_err();
            assert!(
                matches!(&error, SpicError::Analysis(s) if s.contains("Q1") && s.contains(junction) && s.contains("FC")),
                "{error}"
            );
        }
    }
}
