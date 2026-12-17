use super::{compare, measure_sweep, ngspice, AnalysisKind};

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
