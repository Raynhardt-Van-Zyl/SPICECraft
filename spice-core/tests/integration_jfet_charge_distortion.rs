use num_complex::Complex64;
use spice_core::{
    analysis::{ACSweepMode, DistortionAnalysis},
    parser::parse_netlist,
    SpicError,
};
use std::f64::consts::TAU;

fn check(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-7 * expected.abs() + 1e-20,
        "{actual:e} vs {expected:e}"
    );
}

#[test]
fn loaded_gate_harmonics_include_both_depletion_charges_and_feedback() {
    // Clamped channel terminals, VTO=1 and IS=0 leave only the gate
    // capacitances. A complementary pair cancels the signed even order.
    let n = "Jn dn out sn MN";
    let p = "Jp dp out sp MP";
    for (devices, count, signed) in [
        (n.to_owned(), 1.0, 1.0),
        (p.to_owned(), 1.0, -1.0),
        (format!("{n}\n{p}"), 2.0, 0.0),
    ] {
        let circuit = parse_netlist(&format!(
            "Ig 0 out DC 0 DISTOF1 2u 37\nR1 out 0 1k\n\
             Vsn sn 0 0.2\nVdn dn 0 0.5\nVsp sp 0 -0.2\nVdp dp 0 -0.5\n{devices}\n\
             .MODEL MN NJF(VTO=1 IS=0 CGS=100p CGD=40p PB=0.8 FC=0.25)\n\
             .MODEL MP PJF(VTO=1 IS=0 CGS=100p CGD=40p PB=0.8 FC=0.25)\n"
        ))
        .unwrap();
        // At zero gate bias the normalized junction voltages are -0.2
        // and -0.5 V. For C = C0 sqrt(PB / gap), gap = PB - Vjunction,
        // the first two derivatives of C give Q'' and Q'''.
        let gs: f64 = 0.8 + 0.2;
        let gd: f64 = 0.8 + 0.5;
        let cs = 100e-12 * (0.8 / gs).sqrt();
        let cd = 40e-12 * (0.8 / gd).sqrt();
        let q2 = signed * 0.5 * (cs / gs + cd / gd);
        let q3 = count * 0.75 * (cs / gs.powi(2) + cd / gd.powi(2));
        let points = DistortionAnalysis::new(1e5, 1e7, 1)
            .run_sweep(&circuit, ACSweepMode::Decade)
            .unwrap();
        assert_eq!(points.len(), 3);
        for point in points {
            let jw = Complex64::new(0.0, TAU * point.frequency);
            let y = |k: f64| (1e-3 + 1e-12) + k * jw * count * (cs + cd);
            let v1 = Complex64::from_polar(2e-6, 37_f64.to_radians()) / y(1.0);
            let v2 = -2.0 * jw * q2 * v1.powu(2) / (4.0 * y(2.0));
            let v3 = -3.0 * jw * (q2 * v1 * v2 / 2.0 + q3 * v1.powu(3) / 24.0) / y(3.0);
            check(point.second_harmonic_amplitude, v2.norm());
            check(point.third_harmonic_amplitude, v3.norm());
        }
    }
}

#[test]
fn only_an_active_gate_capacitance_rejects_bias_at_fc_times_pb() {
    for (model, sign) in [("NJF", 1.0), ("PJF", -1.0)] {
        // The grounded terminal is at the join. The other junction stays
        // reverse biased, with a nonzero capacitance in both runs.
        for (pins, cap, other) in [("d out 0", "CGS", "CGD"), ("0 out d", "CGD", "CGS")] {
            let run = |value: &str| {
                let circuit = parse_netlist(&format!(
                    "Vg out 0 DC {} DISTOF1 1m\nVd d 0 {}\nJedge {pins} JM\n\
                     .MODEL JM {model}(VTO=1 IS=0 {cap}={value} {other}=5p PB=0.8 FC=0.25)\n",
                    sign * 0.2,
                    sign * 0.6
                ))
                .unwrap();
                DistortionAnalysis::new(1e5, 1e5, 1).run_sweep(&circuit, ACSweepMode::Decade)
            };
            run("0").unwrap();
            let error = run("10p").unwrap_err();
            assert!(
                matches!(&error, SpicError::Analysis(s) if s.contains("Jedge") && s.contains("FC") && s.contains("PB")),
                "{error}"
            );
        }
    }
}
