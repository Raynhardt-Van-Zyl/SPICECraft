use super::{compare, compare_measures, measure_sweep, ngspice, AnalysisKind};

const RLC: &str = "* AC branch probes\nV1 in 0 DC 0 AC 1 30\nR1 in x 1k\n\
    Vsense x y 0\nL1 y out 10m\nC1 out 0 1u\n.AC LIN 5 100 500\n";

#[test]
#[ignore = "requires ngspice"]
fn current_projections_from_branch_phasors() {
    for branch in ["Vsense", "L1", "V1"] {
        let queries = ["I", "IM", "IR", "II", "IP", "IDB"]
            .map(|probe| format!("FIND {probe}({branch}) AT=300"));
        let actual = measure_sweep(
            RLC,
            AnalysisKind::Ac,
            queries.each_ref().map(String::as_str),
        );
        // ngspice 44.2's plain AC measurement I() reads the real part.
        // Use explicit functions on the complex branch-current vector.
        let probes = ["mag", "mag", "real", "imag", "ph", "db"]
            .map(|function| format!("{function}(i({branch})[2])"));
        let reference = ngspice(RLC, "run", probes);
        for ((query, value), sample) in queries.iter().zip(actual).zip(reference) {
            compare(query, value, sample, 0., 1e-7);
        }
        let [plain, magnitude, real, imag, phase, db] = actual;
        assert_eq!(plain, magnitude);
        assert!((magnitude - real.hypot(imag)).abs() < 1e-15);
        assert!((db - 20. * magnitude.log10()).abs() < 1e-12);
        // Current enters the positive sensor and inductor pins and leaves
        // the positive pin of the supply, reversing the signed components.
        let sign = if branch == "V1" { -1. } else { 1. };
        assert!(sign * real > 0. && sign * imag > 0. && sign * phase > 0.);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn current_interpolation_extrema_and_mixed_voltage_crossings() {
    // Project each phasor before interpolating the scalar trace. ngspice
    // accepts these real-valued vectors in its meas control commands.
    let projections = [
        ("IM(L1)", "cmag", "mag(i(l1))"),
        ("IR(Vsense)", "realpart", "real(i(vsense))"),
        ("II(Vsense)", "imagpart", "imag(i(vsense))"),
        ("IP(Vsense)", "phase", "ph(i(vsense))"),
        ("IDB(Vsense)", "decibels", "db(i(vsense))"),
        ("VM(out)", "volts", "mag(v(out))"),
    ];
    const QUERIES: [&str; 14] = [
        "FIND IM(L1) AT=250",
        "FIND IP(Vsense) AT=250",
        "FIND IDB(Vsense) AT=250",
        "FIND IR(Vsense) AT=250",
        "FIND II(Vsense) AT=250",
        "MAX IM(L1) FROM=200 TO=400",
        "MIN_AT II(Vsense) FROM=200 TO=500",
        "WHEN IM(L1)=.85m RISE=1",
        "FIND IP(Vsense) WHEN IM(L1)=.85m RISE=1",
        "FIND IM(L1) WHEN VM(out)=.45 FALL=1",
        "FIND VM(out) WHEN IM(L1)=.85m RISE=1",
        "MAX_AT II(Vsense) FROM=200 TO=500",
        "AVG IR(Vsense) FROM=200 TO=500",
        "WHEN IDB(Vsense)=-61.5 RISE=1",
    ];
    let actual = measure_sweep(RLC, AnalysisKind::Ac, QUERIES);
    let mut commands = "run".to_owned();
    for (_, name, expression) in projections {
        commands.push_str(&format!("\nlet {name} = {expression}"));
    }
    let names: [String; QUERIES.len()] = std::array::from_fn(|i| {
        let mut query = QUERIES[i].to_owned();
        for (probe, name, _) in projections {
            query = query.replace(probe, name);
        }
        commands.push_str(&format!("\nmeas ac m{i} {query}"));
        format!("m{i}")
    });
    let reference = ngspice(RLC, &commands, names);
    for ((query, value), sample) in QUERIES.iter().zip(actual).zip(reference) {
        compare(query, value, sample, 0., 2e-6);
    }
    let [magnitude, _, _, real, imag, ..] = actual;
    assert!((magnitude - real.hypot(imag)).abs() > 1e-6);
}

const RL: &str = "R1 in x 1k\nVsense x y 0\nL1 y out 1\nR2 out 0 1k\n";

#[test]
#[ignore = "requires ngspice"]
fn signed_dc_sensor_and_inductor_currents() {
    let deck = format!("* DC branch currents\nVin in 0 0\n{RL}.DC Vin -4 4 .015625\n");
    let values = compare_measures(
        &deck,
        AnalysisKind::Dc,
        [
            "FIND I(Vin) AT=1.678",
            "FIND I(Vsense) AT=-1.678",
            "FIND I(L1) AT=2.678",
            "WHEN I(Vin)=-.68m FALL=1",
            "WHEN I(Vsense)=.68m RISE=1",
            "FIND V(out) WHEN I(L1)=.2m RISE=1",
            "FIND I(L1) WHEN V(out)=1.123 RISE=1",
            "MAX I(Vin) FROM=-2 TO=3",
            "MIN I(L1) FROM=-2 TO=3",
            "AVG I(Vsense) FROM=-2 TO=3",
            "PP I(Vsense) FROM=-2 TO=3",
            "RMS I(Vsense) FROM=-2 TO=3",
            "INTEG I(Vsense) FROM=-2 TO=3",
        ],
    );
    // Both the sensor and inductor short their terminals. For Vin = 1.36 V
    // the supply current falls through -0.68 mA and the sensor rises through
    // +0.68 mA. The window average is the current at Vin = 0.5 V.
    let [_, _, _, falling, rising, _, _, _, _, mean, ..] = values;
    assert!((falling - 1.36).abs() < 1e-8 && (rising - 1.36).abs() < 1e-8);
    assert!((mean - 0.25e-3).abs() < 1e-11);
}

#[test]
#[ignore = "requires ngspice"]
fn descending_dc_controlled_source_currents() {
    // Ecopy drives 3*Vin into 1 kΩ. Its sensor controls the 500 Ω
    // transresistance Hcopy, which supplies one fourth the sensor current.
    let deck = "* Controlled branch currents\nVin in 0 0\nEcopy n1 0 in 0 3\n\
        R1 n1 n2 1k\nVsense n2 0 0\nHcopy n3 0 Vsense 500\nR2 n3 0 2k\n\
        .DC Vin 4 -4 -.015625\n";
    compare_measures(
        deck,
        AnalysisKind::Dc,
        [
            "FIND I(Vsense) AT=-1.157",
            "FIND I(Ecopy) AT=1.157",
            "FIND I(Hcopy) AT=1.157",
            "FIND I(Hcopy) WHEN I(Ecopy)=-2.85m RISE=1",
            "FIND V(n3) WHEN I(Hcopy)=.88m RISE=1",
            "WHEN I(Vsense)=2.97m FALL=1",
            "WHEN I(Hcopy)=-.9m RISE=1",
        ],
    );
}

#[test]
#[ignore = "requires ngspice"]
fn transient_inductor_current_and_signed_delays() {
    let deck =
        format!("* RL current delays\nVin in 0 PWL(0 0 1m 4 2m -2 3m 2)\n{RL}.TRAN 1u 3m 0 .2u\n");
    let [supply, _, reversed, _, _, _, _, lag, lead, _] = compare_measures(
        &deck,
        AnalysisKind::Tran,
        [
            "FIND I(Vin) AT=.5m",
            "FIND I(Vsense) AT=1m",
            "FIND I(L1) AT=2.25m",
            "WHEN I(Vsense)=.6m RISE=1",
            "WHEN I(L1)=.6m FALL=1",
            "FIND V(in) WHEN I(L1)=.6m RISE=1",
            "FIND I(L1) WHEN V(in)=.8 FALL=1",
            "TRIG V(in) VAL=2 RISE=1 TARG I(L1) VAL=.6m RISE=1",
            "TRIG I(Vin) VAL=-.6m FALL=1 TARG V(in) VAL=2 RISE=1",
            "TRIG I(Vin) VAL=-.6m FALL=1 TARG I(Vsense) VAL=.6m FALL=1",
        ],
    );
    // On the first ramp I = (dV/dt)/R * (t - τ + τ exp(-t/τ)).
    // At τ = 0.5 ms the current entering the supply is -1/e mA.
    assert!((supply + 1e-3 / std::f64::consts::E).abs() < 1e-10);
    assert!(reversed < 0. && lag > 0. && lead < 0.);
}
