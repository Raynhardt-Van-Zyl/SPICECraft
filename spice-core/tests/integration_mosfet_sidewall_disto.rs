use num_complex::Complex64;
use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist};

const GEOMETRY: &str = "AD=120p AS=50p PD=30u PS=90u M=2.5";
const G: f64 = 1e-3 + 1e-12; // 1 kΩ resistor and numerical shunt.

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-8 * expected.abs() + 1e-20,
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn loaded_body_combines_independently_graded_area_and_perimeter_charge() {
    // M*CJ*(AD+AS) = 42.5 pF. M*CJSW*(PD+PS) = 60 pF.
    // With both diffusions at ground, only the body capacitance loads R1.
    for (kind, sign) in [("NMOS", 1.), ("PMOS", -1.)] {
        for (params, bottom, mj, mjsw) in [
            ("", 42.5e-12, 0., 0.5),
            ("", 42.5e-12, 0.25, 0.75),
            ("CBD=0 CBS=6p", 15e-12, 0.25, 0.75),
        ] {
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {} AC 10m\nR1 in out 1k\nM1 0 0 0 out ch {GEOMETRY}\n\
                 .MODEL ch {kind}(LEVEL=1 PB=.8 CJ=.1 MJ={mj} CJSW=200n MJSW={mjsw} {params})",
                -sign * 0.8
            ))
            .unwrap();
            // C, dC/dV and d²C/dV² at the actual reverse bias.
            let gap = 0.8 + 0.8e-3 / G;
            let derivatives = |c0: f64, m: f64| {
                let c = c0 * (0.8 / gap).powf(m);
                (c, sign * m * c / gap, m * (1. + m) * c / gap.powi(2))
            };
            let (cb, b2, b3) = derivatives(bottom, mj);
            let (cs, s2, s3) = derivatives(60e-12, mjsw);
            let results = DistortionAnalysis::new(1e5, 1e7, 3).run(&circuit).unwrap();
            assert_eq!(results.len(), 3);
            for point in results {
                // The total second harmonic mixes with the fundamental
                // through both nonlinearities to contribute to the third.
                let jw = Complex64::new(0., point.omega);
                let y = |n: f64| G + n * jw * (cb + cs);
                let v1 = 10e-6 / y(1.);
                let q2 = (b2 + s2) * v1.powu(2) / 4.;
                let v2 = -2. * jw * q2 / y(2.);
                let q3 = (b2 + s2) * v1 * v2 / 2. + (b3 + s3) * v1.powu(3) / 24.;
                let v3 = -3. * jw * q3 / y(3.);
                assert!(v2.norm() > 1e-9 && v3.norm() > 1e-13);
                close(point.second_harmonic_amplitude, v2.norm());
                close(point.third_harmonic_amplitude, v3.norm());
            }
        }
    }
}

#[test]
fn complementary_sidewalls_cancel_even_order_charge_and_add_odd_order_charge() {
    // The two driven physical pins have equal M*perimeter = 40 µm.
    // Unused perimeters differ so swapping pins with the channel fails.
    for (n, p) in [
        (
            "pos 0 0 b chn PD=20u PS=120u",
            "0 0 neg b chp PS=32u PD=70u",
        ),
        (
            "0 0 pos b chn PS=20u PD=120u",
            "neg 0 0 b chp PD=32u PS=70u",
        ),
    ] {
        let circuit = parse_netlist(&format!(
            "Vpos pos 0 DC .8 AC 10m\nVneg neg 0 DC -.8 AC 10m\nVb b 0 0\n\
             Mn {n} M=2\nMp {p} M=1.25\n\
             .MODEL chn NMOS(CJSW=200n MJSW=.5 PB=.8)\n\
             .MODEL chp PMOS(CJSW=200n MJSW=.5 PB=.8)\n\
             F1 out 0 Vb 1\nR1 out 0 1k\n"
        ))
        .unwrap();
        // The clamped voltages preclude mixing. At one PB of reverse bias
        // C=C0/√2, and the third charge derivative is 3C/(4*(2 PB)^2).
        let c = 8e-12 / 2_f64.sqrt();
        let q3 = 2. * 0.75 * c / 1.6_f64.powi(2) * 0.01_f64.powi(3) / 24.;
        let result = &DistortionAnalysis::new(1e6, 1e6, 1).run(&circuit).unwrap()[0];
        assert!(result.second_harmonic_amplitude < 1e-16);
        close(result.third_harmonic_amplitude, 3. * result.omega * q3 / G);
    }
}

#[test]
fn sidewall_alone_has_a_depletion_boundary_and_a_quadratic_charge_above_it() {
    let run = |bias: f64| {
        let circuit = parse_netlist(&format!(
            "Vb b 0 DC {bias} AC 10m\nM1 0 0 0 b ch {GEOMETRY}\n\
             .MODEL ch NMOS(CJ=.1 MJ=0 CJSW=200n MJSW=.5 PB=1 FC=.25)\n\
             F1 out 0 Vb 1\nR1 out 0 1k\n"
        ))
        .unwrap();
        DistortionAnalysis::new(1e6, 1e6, 1).run(&circuit)
    };
    // The bottom term is constant. At FC*PB the sidewall's third charge
    // derivative is undefined. Above it only a constant dC/dV remains.
    let error = run(0.25).unwrap_err().to_string();
    assert!(error.contains("M1") && error.contains("FC"), "{error}");
    let point = &run(0.5).unwrap()[0];
    let slope = 60e-12 * 0.5 / 0.75_f64.powf(1.5);
    close(
        point.second_harmonic_amplitude,
        2. * point.omega * slope * 1e-4 / (4. * G),
    );
    assert_eq!(point.third_harmonic_amplitude, 0.);
}

#[test]
fn omitted_coefficients_or_dimensions_add_no_nonlinear_charge() {
    for (instance, model) in [
        (GEOMETRY, ""),
        ("", "CJ=.1 CJSW=200n"),
        ("AD=120p AS=50p", "CJ=.1 MJ=0 CJSW=200n"),
        (GEOMETRY, "CJ=.1 MJ=0 CJSW=200n MJSW=0"),
    ] {
        let circuit = parse_netlist(&format!(
            "V1 in 0 AC 10m\nR1 in out 1k\nM1 0 0 0 out ch {instance}\n\
             .MODEL ch NMOS(LEVEL=1 {model})"
        ))
        .unwrap();
        let point = &DistortionAnalysis::new(1e6, 1e6, 1).run(&circuit).unwrap()[0];
        assert_eq!(point.second_harmonic_amplitude, 0.);
        assert_eq!(point.third_harmonic_amplitude, 0.);
    }
}
