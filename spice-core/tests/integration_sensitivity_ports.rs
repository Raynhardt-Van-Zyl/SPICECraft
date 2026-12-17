use spice_core::{
    analysis::{sens::SensValue, DCAnalysis, SensitivityAnalysis},
    parser::parse_netlist,
};

const GMIN: f64 = 1e-12;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-16 + 2e-8 * expected.abs(),
        "got {actual:e}, expected {expected:e}"
    );
}

fn check(values: &[SensValue], output: f64, name: &str, nominal: f64, derivative: f64) {
    let entry = values.iter().find(|v| v.element_name == name).unwrap();
    assert_eq!(entry.parameter, "VALUE");
    close(entry.sensitivity, derivative);
    let normalized = if output == 0. {
        0.
    } else {
        nominal * derivative / output
    };
    close(entry.normalized_sensitivity, normalized);
}

#[test]
fn loaded_bridge_reverses_absolute_slopes_and_preserves_normalized_slopes() {
    let mut circuit = parse_netlist(
        "Vin in 0 5\nR1 in a 1k\nR2 a 0 3k\nR3 in b 3k\nR4 b 0 1k\n\
         Rlink a b 1.5k\nItrim a b 200u\n",
    )
    .unwrap();
    // The two bridge arms have the same total conductance. Add and
    // subtract their KCL equations to obtain Va + Vb and Va - Vb.
    let high = 1. / 1000.;
    let low = 1. / 3000.;
    let link = 1. / 1500.;
    let z = 1. / (high + low + GMIN + 2. * link);
    let sum = 5. * (high + low) / (high + low + GMIN);
    let difference = (5. * (high - low) - 2. * 200e-6) * z;
    let a = (sum + difference) / 2.;
    let b = (sum - difference) / 2.;
    for (p, n, sign) in [("a", "b", 1.), ("b", "a", -1.)] {
        let result = SensitivityAnalysis::new()
            .run_differential(&mut circuit, p, n)
            .unwrap();
        assert_eq!(result.output_node, format!("V({p},{n})"));
        let output = sign * difference;
        close(result.output_voltage, output);
        assert_eq!(result.sensitivities.len(), 7);
        for (name, nominal, derivative) in [
            ("Vin", 5., z * (high - low)),
            ("Itrim", 200e-6, -2. * z),
            ("R1", 1000., z * (a - 5.) * high * high),
            ("R2", 3000., z * a * low * low),
            ("R3", 3000., z * (5. - b) * low * low),
            ("R4", 1000., -z * b * high * high),
            ("Rlink", 1500., 2. * z * difference * link * link),
        ] {
            check(
                &result.sensitivities,
                output,
                name,
                nominal,
                sign * derivative,
            );
        }
    }
}

#[test]
fn floating_voltage_source_senses_signed_current_and_its_own_voltage_derivative() {
    let top = 1e-3 + GMIN;
    let bottom = 0.5e-3 + GMIN;
    let sum = top + bottom;
    // The physical difference Va - Vb is 0.5 V in both orientations.
    let b = (3e-3 - 0.5 * top) / sum;
    let a = b + 0.5;
    for (terminals, sign) in [("a b", 1.), ("b a", -1.)] {
        let mut circuit = parse_netlist(&format!(
            "Vin in 0 3\nL1 in feed 2m\nRtop feed a 1k\nRbottom b 0 2k\n\
             Iload b a 400u\nC1 a b 10p\nVsense {terminals} {}\n",
            0.5 * sign
        ))
        .unwrap();
        let result = SensitivityAnalysis::new()
            .run_current(&mut circuit, "vSENSE")
            .unwrap();
        assert_eq!(result.output_source, "Vsense");
        let output = sign * (bottom * b + 400e-6);
        close(result.output_current, output);
        assert_eq!(result.sensitivities.len(), 7);
        // Reversing Vsense flips both the current and the direction of
        // its own voltage perturbation. The self-derivative stays negative.
        for (name, nominal, derivative) in [
            ("Vin", 3., sign * bottom * 1e-3 / sum),
            ("Iload", 400e-6, sign),
            ("Vsense", sign * 0.5, -top * bottom / sum),
            ("Rtop", 1000., sign * bottom * (a - 3.) / (1e6 * sum)),
            ("Rbottom", 2000., -sign * top * b / (4e6 * sum)),
            ("L1", 2e-3, 0.),
            ("C1", 10e-12, 0.),
        ] {
            check(&result.sensitivities, output, name, nominal, derivative);
        }
    }
}

#[test]
fn balanced_outputs_keep_absolute_sensitivities_but_coincident_probes_cancel() {
    let mut circuit =
        parse_netlist("Va a 0 1\nVb b 0 1\nIup 0 x 1m\nIdown x 0 1m\nVsense x 0 0\nR1 x 0 1k\n")
            .unwrap();
    let analysis = SensitivityAnalysis::new();
    let bridge = analysis.run_differential(&mut circuit, "a", "b").unwrap();
    assert_eq!(bridge.output_voltage, 0.);
    check(&bridge.sensitivities, 0., "Va", 1., 1.);
    check(&bridge.sensitivities, 0., "Vb", 1., -1.);
    let balanced = analysis.run_current(&mut circuit, "Vsense").unwrap();
    assert_eq!(balanced.output_current, 0.);
    check(&balanced.sensitivities, 0., "Iup", 1e-3, 1.);
    check(&balanced.sensitivities, 0., "Idown", 1e-3, -1.);
    check(&balanced.sensitivities, 0., "Vsense", 0., -1e-3 - GMIN);
    let same = analysis.run_differential(&mut circuit, "a", "a").unwrap();
    assert_eq!(same.output_node, "V(a,a)");
    assert_eq!(same.output_voltage, 0.);
    assert_eq!(same.sensitivities.len(), 6);
    for value in same.sensitivities {
        assert_eq!(value.sensitivity, 0.);
        assert_eq!(value.normalized_sensitivity, 0.);
    }
    for (p, n, sign) in [("a", "0", 1.), ("0", "a", -1.)] {
        let result = analysis.run_differential(&mut circuit, p, n).unwrap();
        close(result.output_voltage, sign);
        check(&result.sensitivities, sign, "Va", 1., sign);
    }
}

#[test]
fn diode_voltage_and_sense_current_use_the_same_nonlinear_operating_point() {
    let mut circuit = parse_netlist(
        "Vin in 0 1\nR1 in d 1k\nItrim 0 d 50u\nD1 d k dm\nVsense k 0 .1\n\
         .MODEL dm D(IS=1e-14 N=1)\n",
    )
    .unwrap();
    let before = DCAnalysis::new().run(&circuit).unwrap();
    // Independently solve (Vin - Vd)/R + Itrim = Id(Vd - Vk) + Gmin*Vd.
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let current = |v: f64| 1e-14 * ((v - 0.1) / vt).exp_m1();
    let (mut lo, mut hi) = (0.1_f64, 1.);
    for _ in 0..60 {
        let v = lo.midpoint(hi);
        if current(v) + GMIN * v < (1. - v) / 1000. + 50e-6 {
            lo = v;
        } else {
            hi = v;
        }
    }
    let junction = lo - 0.1;
    let sensor = current(lo) - GMIN * 0.1;
    let gd = (current(lo) + 1e-14) / vt;
    let z = 1. / (gd + 1e-3 + GMIN);
    let analysis = SensitivityAnalysis::new();
    let voltage = analysis.run_differential(&mut circuit, "d", "k").unwrap();
    let branch = analysis.run_current(&mut circuit, "Vsense").unwrap();
    close(voltage.output_voltage, junction);
    close(branch.output_current, sensor);
    for (name, nominal, dv, dk) in [
        ("Vin", 1., z / 1000., 0.),
        ("Itrim", 50e-6, z, 0.),
        ("R1", 1000., (lo - 1.) * z / 1e6, 0.),
        ("Vsense", 0.1, gd * z - 1., 1.),
    ] {
        check(&voltage.sensitivities, junction, name, nominal, dv);
        check(
            &branch.sensitivities,
            sensor,
            name,
            nominal,
            gd * dv - GMIN * dk,
        );
    }
    assert_eq!(DCAnalysis::new().run(&circuit).unwrap(), before);
}

#[test]
fn sparse_controlled_source_feedback_propagates_both_adjoint_probes() {
    // The VCCS chain is unidirectional. Its adjoint propagates backward
    // from a controlled voltage drive and current feedback at the last stage.
    let mut deck = String::from("Vin x0 0 1.25\n");
    for i in 1..=110 {
        deck.push_str(&format!("G{i} 0 x{i} x{} 0 1m\nR{i} x{i} 0 1k\n", i - 1));
    }
    deck.push_str(
        "Ecopy e 0 x110 0 2\nRfeed e y 1k\nVsense y 0 .2\n\
         Ffeedback y 0 Vsense .5\nHread h 0 Vsense 1k\n",
    );
    let mut circuit = parse_netlist(&deck).unwrap();
    let stage = 1. / (1. + 1000. * GMIN);
    let gain = stage.powi(110);
    let last = 1.25 * gain;
    // Rfeed supplies the sensor, the feedback current and the y shunt.
    let sensor = ((2. * last - 0.2) / 1000. - 0.2 * GMIN) / 1.5;
    let difference = 1000. * sensor - last;
    let analysis = SensitivityAnalysis::new();
    let branch = analysis.run_current(&mut circuit, "Vsense").unwrap();
    let voltage = analysis
        .run_differential(&mut circuit, "h", "x110")
        .unwrap();
    close(branch.output_current, sensor);
    close(voltage.output_voltage, difference);
    for (name, nominal, dx, extra) in [
        ("Vin", 1.25, gain, 0.),
        ("R55", 1000., last * stage / 1000., 0.),
        ("Rfeed", 1000., 0., (0.2 - 2. * last) / 1e6),
        ("Vsense", 0.2, 0., -1e-3 - GMIN),
    ] {
        let di = (2e-3 * dx + extra) / 1.5;
        check(&branch.sensitivities, sensor, name, nominal, di);
        check(
            &voltage.sensitivities,
            difference,
            name,
            nominal,
            1000. * di - dx,
        );
    }
}
