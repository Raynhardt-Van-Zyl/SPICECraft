use num_complex::Complex64;
use spice_core::{
    analysis::{ACSweepMode, DistortionAnalysis},
    parser::parse_netlist,
    SpicError,
};
use std::f64::consts::TAU;

const NVT: f64 = 1.2 * 1.380649e-23 * 300.15 / 1.602176634e-19;

fn check(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-6 * expected.abs() + 1e-20,
        "got {actual:e}, expected {expected:e}"
    );
}

#[test]
fn loaded_diode_harmonics_follow_intrinsic_current_and_charge() {
    // Choose an intrinsic bias, then work backwards through RS and the
    // driver resistance to obtain the required DC source voltage.
    for (bias, is, cjo, tt) in [
        (-0.25_f64, 1e-15, 100e-12, 0.0),
        (0.30, 1e-9, 0.0, 50e-9),
        (0.30, 1e-9, 100e-12, 50e-9),
        (0.50, 1e-12, 100e-12, 0.0),
    ] {
        let current = is * (bias / NVT).exp_m1();
        let g = is * (bias / NVT).exp() / NVT;
        // C(V) = CJO (1 - V/VJ)^(-M) up to FC*VJ = 0.4 V.
        // Its linear continuation there contributes no cubic charge.
        let gap = 0.8 - bias.min(0.4);
        let c = cjo * (0.8 / gap).powf(0.45);
        let dc = 0.45 * c / gap;
        let ddc = if bias > 0.4 { 0.0 } else { 1.45 * dc / gap };
        let capacitance = c + dc * (bias - 0.4).max(0.0) + tt * g;
        for rs in [0.0, 220.0] {
            let out = bias + rs * current;
            let supply = out + 1e3 * (current + 1e-12 * out);
            let circuit = parse_netlist(&format!(
                "V1 in 0 DC {supply} DISTOF1 1m 37\nR1 in out 1k\nC1 out 0 30p\n\
                 D1 out 0 DM\n.MODEL DM D(IS={is:e} N=1.2 RS={rs} CJO={cjo:e} \
                 VJ=0.8 M=0.45 FC=0.5 TT={tt:e})\n"
            ))
            .unwrap();
            let points = DistortionAnalysis::new(1e5, 1e7, 1)
                .run_sweep(&circuit, ACSweepMode::Decade)
                .unwrap();
            assert_eq!(points.len(), 3);
            for point in points {
                // Eliminate the series current using Vo = Vj + RS*I,
                // Yload*Vo + I = Idrive and I = Yj*Vj + Inonlinear.
                let jw = Complex64::new(0.0, TAU * point.frequency);
                let load = |k: f64| (1e-3 + 1e-12) + k * jw * 30e-12;
                let junction = |k: f64| g + k * jw * capacitance;
                let denominator = |k| load(k) + (1.0 + rs * load(k)) * junction(k);
                let vj1 = Complex64::from_polar(1e-6, 37_f64.to_radians()) / denominator(1.0);
                let vo1 = vj1 * (1.0 + rs * junction(1.0));
                // Diffusion charge is TT times the intrinsic conduction
                // current. Differentiate the entire product at k*omega.
                let quadratic = |k: f64| (1.0 + k * jw * tt) * g / NVT + k * jw * dc;
                let cubic = (1.0 + 3.0 * jw * tt) * g / NVT.powi(2) + 3.0 * jw * ddc;
                let vo2 = -quadratic(2.0) * vj1.powu(2) / (4.0 * denominator(2.0));
                let vj2 = (1.0 + rs * load(2.0)) * vo2;
                let vo3 = -(quadratic(3.0) * vj1 * vj2 / 2.0 + cubic * vj1.powu(3) / 24.0)
                    / denominator(3.0);
                check(point.second_harmonic_amplitude, vo2.norm());
                check(point.third_harmonic_amplitude, vo3.norm());
                check(
                    point.total_distortion_percent,
                    100.0 * vo2.norm().hypot(vo3.norm()) / vo1.norm(),
                );
            }
        }
    }
}

#[test]
fn multiple_internal_anodes_match_explicit_resistors_after_named_branches() {
    let simulate = |devices: &str, ra, rb| {
        let circuit = parse_netlist(&format!(
            "V1 rail 0 DC 1.5 AC 1m 47\nB1 drive 0 V={{V(rail)}}\n\
             R1 drive out 470\nC1 out 0 50p\nR2 ret 0 47\n{devices}\n\
             .MODEL DA D(IS=1e-14 RS={ra} CJO=80p TT=20n)\n\
             .MODEL DB D(IS=1e-13 RS={rb} CJO=30p TT=5n)\n"
        ))
        .unwrap();
        DistortionAnalysis::new(1e4, 1e8, 5).run(&circuit).unwrap()
    };
    let internal = simulate("Da out mid DA\nDb mid ret DB", 13, 37);
    let external = simulate("Ra out a 13\nDa a mid DA\nRb mid b 37\nDb b ret DB", 0, 0);
    for (actual, expected) in internal.iter().zip(external) {
        check(
            actual.second_harmonic_amplitude,
            expected.second_harmonic_amplitude,
        );
        check(
            actual.third_harmonic_amplitude,
            expected.third_harmonic_amplitude,
        );
    }
}

#[test]
fn depletion_boundary_is_checked_at_the_junction_behind_rs() {
    let run = |voltage: f64| {
        let circuit = parse_netlist(&format!(
            "V1 out 0 DC {voltage} AC 1m\nDedge out 0 DM\n\
             .MODEL DM D(IS=1e-9 N=1.2 RS=50 CJO=100p VJ=0.8 M=0.45 FC=0.5)\n"
        ))
        .unwrap();
        DistortionAnalysis::new(1e6, 1e6, 1).run(&circuit)
    };
    // The terminal voltage alone can equal FC*VJ safely. At the actual
    // join, the series drop must be added to the junction voltage.
    run(0.4).unwrap();
    let terminal = 0.4 + 50.0 * 1e-9 * (0.4 / NVT).exp_m1();
    let error = run(terminal).unwrap_err();
    assert!(
        matches!(&error, SpicError::Analysis(s) if s.contains("Dedge") && s.contains("FC") && s.contains("VJ")),
        "{error}"
    );
}
