//! Optional comparisons against the ngspice executable. See NGSPICE.md.
#[path = "ngspice_reference/bjt_base_charge.rs"]
mod bjt_base_charge;
#[path = "ngspice_reference/dc_recovery.rs"]
mod dc_recovery;
#[path = "ngspice_reference/grouped_nodes.rs"]
mod grouped_nodes;
#[path = "ngspice_reference/jfet_forward.rs"]
mod jfet_forward;
#[path = "ngspice_reference/meas_current.rs"]
mod meas_current;
#[path = "ngspice_reference/mos_body.rs"]
mod mos_body;
#[path = "ngspice_reference/polynomial.rs"]
mod polynomial;
#[path = "ngspice_reference/raw_files.rs"]
mod raw_files;
#[path = "ngspice_reference/sens_outputs.rs"]
mod sens_outputs;
#[path = "ngspice_reference/several_analyses.rs"]
mod several_analyses;
#[path = "ngspice_reference/source_corners.rs"]
mod source_corners;
#[path = "ngspice_reference/subcircuit_parameters.rs"]
mod subcircuit_parameters;
#[path = "ngspice_reference/switches.rs"]
mod switches;
#[path = "ngspice_reference/tf_current.rs"]
mod tf_current;

use spice_core::analysis::measure::AnalysisKind;
use spice_core::analysis::{
    ACAnalysis, ACSweepMode, DCAnalysis, NoiseAnalysis, NoiseInputKind, NoiseType, PZResult,
    SensResult, TransientAnalysis, TransientResult,
};
use spice_core::engine::{
    real_node_value, AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession,
};
use std::{
    env,
    io::Write,
    process::{Command, Stdio},
};

const DIVIDER: &str = "* Divider\nV1 in 0 DC 9\nR1 in out 1k\nR2 out 0 2k\n";
const RC: &str = "* RC filter\nV1 in 0 DC 5 AC 1\nR1 in out 1k\nC1 out 0 1u\n";
const DIODE: &str = "* Diode\nV1 in 0 DC 5\nR1 in out 1k\nD1 out 0 DM\n\
    .model DM D(IS=1e-14 N=1 TNOM=27 EG=1.11 XTI=3)\n";
// Thermal voltage at 27 °C from the SI values of k and q.
const VT_27C: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const NGSPICE_OPTIONS: &str = ".options reltol=1e-9 abstol=1e-14 vntol=1e-10";

// Run fixed test decks with no personal startup file. Printing named scalars
// avoids temporary files and dependence on ngspice's tabular output layout.
fn ngspice<const N: usize>(deck: &str, analysis: &str, probes: [impl AsRef<str>; N]) -> [f64; N] {
    let mut input = format!("{deck}{NGSPICE_OPTIONS}\n.control\nset numdgt=16\n{analysis}\n");
    for (i, probe) in probes.iter().enumerate() {
        let probe = probe.as_ref();
        input.push_str(&format!("let ref{i} = {probe}\nprint ref{i}\n"));
    }
    input.push_str("quit\n.endc\n.end\n");
    let output = ngspice_output(&input, analysis);
    let stdout = String::from_utf8_lossy(&output.stdout);
    std::array::from_fn(|i| {
        let name = format!("ref{i}");
        stdout
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim() == name)
            .and_then(|(_, value)| value.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| {
                panic!(
                    "missing or invalid {} for {analysis}\n{stdout}\n{}",
                    probes[i].as_ref(),
                    String::from_utf8_lossy(&output.stderr)
                )
            })
    })
}

fn ngspice_output(input: &str, analysis: &str) -> std::process::Output {
    let mut child = Command::new(env::var_os("NGSPICE").unwrap_or_else(|| "ngspice".into()))
        .args(["-n", "-b"])
        .env("LC_ALL", "C")
        // Relative names of result files start here.
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("install ngspice or set NGSPICE to the executable path");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // A failed transient may still return status zero and let linearize
    // pad a partial trace, so never use samples after an aborted analysis.
    let diagnostics = stderr.to_ascii_lowercase();
    assert!(
        output.status.success()
            && !diagnostics.contains("error:")
            && !diagnostics.contains("simulation(s) aborted"),
        "ngspice failed for {analysis}\n{stdout}\n{stderr}"
    );
    output
}

fn compare(label: &str, actual: f64, reference: f64, abs: f64, rel: f64) {
    let limit = abs.max(rel * reference.abs());
    let delta = (actual - reference).abs();
    eprintln!(
        "{label}: SPICECraft {actual:.10e}, ngspice {reference:.10e}, difference {delta:.3e}"
    );
    assert!(
        delta <= limit,
        "{label}: difference {delta:e} exceeds {limit:e}"
    );
}

#[test]
#[ignore = "requires ngspice"]
fn mixed_case_divider_has_a_single_input_net() {
    let deck = "* One input\nV1 input 0 1\nR1 INPUT Out 1k\nR2 out 0 1k\n";
    let [input, output] = ngspice(deck, "op", ["v(input)", "v(out)"]);
    let session = SimulationSession::from_netlist(deck).unwrap();
    let circuit = session.circuit();
    let voltages = DCAnalysis::new().run(circuit).unwrap();
    assert_eq!(voltages.len(), 2);
    for (node, expected) in [("iNpUt", input), ("OUT", output)] {
        compare(
            &format!("mixed-case {node} V"),
            real_node_value(circuit, &voltages, node).unwrap(),
            expected,
            1e-9,
            0.,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn divider_operating_point_and_transfer() {
    let mut session = SimulationSession::from_netlist(DIVIDER).unwrap();
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected DC output")
    };
    let [dc] = ngspice(DIVIDER, "op", ["v(out)"]);
    compare(
        "divider V",
        real_node_value(session.circuit(), &voltages, "out").unwrap(),
        dc,
        0.0,
        1e-8,
    );

    let RunOutput::TransferFunction { result } = session
        .run(AnalysisRequest::TransferFunction {
            input_source: "V1".into(),
            output_node: "out".into(),
        })
        .unwrap()
    else {
        panic!("expected transfer function")
    };
    let [gain, rin, rout] = ngspice(
        DIVIDER,
        "tf v(out) V1",
        [
            "transfer_function",
            "v1#input_impedance",
            "output_impedance_at_v(out)",
        ],
    );
    compare("gain", result.gain, gain, 0.0, 1e-8);
    compare("input Ω", result.input_impedance, rin, 0.0, 1e-8);
    compare("output Ω", result.output_impedance, rout, 0.0, 1e-8);
}

fn inferred_sensitivity(deck: &str) -> SensResult {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Sensitivity { result } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected sensitivity output from {deck}")
    };
    assert_eq!(result.output_node, "out");
    result
}

fn compare_sensitivity(
    result: &SensResult,
    bias: f64,
    name: &str,
    parameter: f64,
    derivative: f64,
    relative: f64,
) {
    let entry = result
        .sensitivities
        .iter()
        .find(|s| s.element_name == name)
        .unwrap();
    assert_eq!(entry.parameter, "VALUE");
    compare(
        &format!("dV(out)/d{name}"),
        entry.sensitivity,
        derivative,
        0.0,
        relative,
    );
    if bias == 0.0 {
        // Normalization is undefined at zero output. Check SPICECraft's convention locally.
        assert_eq!(entry.normalized_sensitivity, 0.0);
    } else {
        compare(
            &format!("normalized sensitivity to {name}"),
            entry.normalized_sensitivity,
            parameter * derivative / bias,
            0.0,
            relative,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn sensitivity_of_loaded_and_unpowered_dividers() {
    for (voltage, current) in [(9.0, 1.5e-3), (0.0, 0.0)] {
        // Izero injects into the output while I1 draws from it.
        let deck = format!(
            "* DC sensitivities\nV1 in 0 DC {voltage}\nI1 out 0 DC {current}\n\
             Vzero ref 0 DC 0\nIzero 0 out DC 0\nR1 in out 1k\nR2 out ref 2k\n.SENS V(out)\n"
        );
        let result = inferred_sensitivity(&deck);
        let [bias, dv, di, dv0, di0, dr1, dr2] = ngspice(
            &deck,
            "op\nrun",
            ["op1.out", "v1", "i1", "vzero", "izero", "r1", "r2"],
        );
        assert_eq!(result.sensitivities.len(), 6);
        compare("divider bias V", result.output_voltage, bias, 0.0, 1e-8);
        for (name, parameter, derivative, tolerance) in [
            ("V1", voltage, dv, 1e-8),
            ("I1", current, di, 1e-8),
            ("Vzero", 0.0, dv0, 1e-8),
            ("Izero", 0.0, di0, 1e-8),
            ("R1", 1000.0, dr1, 2e-6),
            ("R2", 2000.0, dr2, 2e-6),
        ] {
            compare_sensitivity(&result, bias, name, parameter, derivative, tolerance);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn biased_diode_sensitivity_against_centered_dc_sweeps() {
    let deck = "* Loaded diode\nV1 in 0 DC 0.9\nI1 out 0 DC 20u\nR1 in out 1k\n\
        D1 out 0 DM\n.MODEL DM D(IS=1e-14 N=1 TNOM=27 EG=1.11 XTI=3)\n";
    let result = inferred_sensitivity(&format!("{deck}.SENS V(out)\n"));
    // Obtain each slope by perturbing one value around the nominal bias.
    let [bias, dv, di, dr] = ngspice(
        deck,
        "op\ndc V1 0.89999 0.90001 0.00001\ndc I1 19.99u 20.01u 10n\ndc R1 999.99 1000.01 0.01",
        [
            "op1.out",
            "(dc1.out[2]-dc1.out[0])/20u",
            "(dc2.out[2]-dc2.out[0])/20n",
            "(dc3.out[2]-dc3.out[0])/0.02",
        ],
    );
    assert_eq!(result.sensitivities.len(), 3);
    compare("diode bias V", result.output_voltage, bias, 2e-6, 0.0);
    for (name, parameter, derivative) in [("V1", 0.9, dv), ("I1", 20e-6, di), ("R1", 1000.0, dr)] {
        compare_sensitivity(&result, bias, name, parameter, derivative, 5e-6);
    }
}

const MEAS_DIVIDER: &str = "* Signed divider\nV1 in 0 0\nR1 in out 1k\nR2 out 0 1k\n";

#[test]
#[ignore = "requires ngspice"]
fn meas_dc_signed_coordinates_and_sweep_direction() {
    for (range, edge, last) in [
        (
            "-4 4 .5",
            "WHEN V(out)=-.625 RISE=1",
            "FIND V(in) WHEN V(out)=.625 RISE=LAST",
        ),
        (
            "4 -4 -.5",
            "WHEN V(out)=-.625 FALL=1",
            "FIND V(in) WHEN V(out)=.625 FALL=LAST",
        ),
    ] {
        let deck = format!("{MEAS_DIVIDER}.DC V1 {range}\n");
        let values = compare_measures(
            &deck,
            AnalysisKind::Dc,
            [
                "FIND V(out) AT=-1.25",
                edge,
                "FIND V(out) WHEN V(in)=-1.25 CROSS=1",
                last,
                "AVG V(out) FROM=-2 TO=3",
                "MAX V(out) FROM=-2 TO=3",
                "MIN V(out) FROM=-2 TO=3",
                "PP V(out) FROM=-2 TO=3",
            ],
        );
        for (actual, exact) in values
            .into_iter()
            .zip([-0.625, -1.25, -0.625, 1.25, 0.25, 1.5, -1., 2.5])
        {
            assert!((actual - exact).abs() < 1e-8);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn meas_dc_statistics_and_signed_integral() {
    // The same line segment is traversed twice. Its mean square is
    // (a² + ab + b²)/3 for a = -1 V and b = 1.5 V.
    let up = compare_measures(
        &format!("{MEAS_DIVIDER}.DC V1 -4 4 .015625\n"),
        AnalysisKind::Dc,
        [
            "AVG V(out) FROM=-2 TO=3",
            "MAX V(out) FROM=-2 TO=3",
            "MIN V(out) FROM=-2 TO=3",
            "PP V(out) FROM=-2 TO=3",
            "RMS V(out) FROM=-2 TO=3",
            "INTEG V(out) FROM=-2 TO=3",
        ],
    );
    let down = compare_measures(
        &format!("{MEAS_DIVIDER}.DC V1 3 -2 -.015625\n"),
        AnalysisKind::Dc,
        [
            "AVG V(out)",
            "MAX V(out)",
            "MIN V(out)",
            "PP V(out)",
            "RMS V(out)",
            "INTEG V(out)",
        ],
    );
    let rms = (1.75_f64 / 3.).sqrt();
    for (samples, integral) in [(up, 1.25), (down, -1.25)] {
        for (actual, exact) in samples
            .into_iter()
            .zip([0.25, 1.5, -1., 2.5, rms, integral])
        {
            assert!((actual - exact).abs() < 1e-8);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn meas_ac_logarithmic_sweep_interpolates_projected_values_in_hz() {
    let deck = format!("{RC}.AC DEC 2 10 10k\n");
    let values = compare_measures(
        &deck,
        AnalysisKind::Ac,
        [
            "FIND V(out) AT=150",
            "FIND VM(out) AT=150",
            "FIND VR(out) AT=150",
            "FIND VI(out) AT=150",
            "FIND VP(out) AT=150",
            "FIND VDB(out) AT=150",
            "WHEN VM(out)=.75 FALL=1",
            "FIND VP(out) WHEN VM(out)=.75 FALL=1",
            "FIND VR(out) WHEN VM(out)=.75 CROSS=1",
            "WHEN VDB(out)=-3 FALL=1",
            "WHEN VI(out)=-.3 FALL=1",
            "WHEN VI(out)=-.3 RISE=1",
            "FIND VM(out) WHEN VI(out)=-.3 CROSS=2",
        ],
    );
    assert_eq!(values[0], values[1]);
    // Magnitude interpolation differs from taking the magnitude after
    // interpolating the two complex components.
    assert!((values[1] - values[2].hypot(values[3])).abs() > 0.01);
}

#[test]
#[ignore = "requires ngspice"]
fn meas_ac_linear_sweep_statistics_and_windows() {
    compare_measures(
        &format!("{RC}.AC LIN 1001 100 1100\n"),
        AnalysisKind::Ac,
        [
            "AVG VM(out)",
            "MAX VM(out)",
            "MIN VM(out)",
            "PP VM(out)",
            "RMS VM(out)",
            "INTEG VM(out)",
            "AVG VM(out) FROM=200 TO=1k",
            "MAX VM(out) FROM=200 TO=1k",
            "MIN VM(out) FROM=200 TO=1k",
            "PP VM(out) FROM=200 TO=1k",
            "RMS VM(out) FROM=200 TO=1k",
            "INTEG VM(out) FROM=200 TO=1k",
        ],
    );
}

#[test]
#[ignore = "requires ngspice"]
fn meas_ac_first_interval_against_raw_samples() {
    let deck = format!("{RC}.AC DEC 2 10 10k\n");
    let actual = measure_sweep(
        &deck,
        AnalysisKind::Ac,
        [
            "WHEN VM(out)=.99 FALL=1",
            "FIND VP(out) WHEN VM(out)=.99 FALL=1",
        ],
    );
    // ngspice 44.2's WHEN can misplace a crossing in the first AC interval.
    // Interpolate the raw voltages in that interval in ngspice instead.
    let reference = ngspice(
        &deck,
        "run\nlet a = mag(v(out)[0])\nlet f = (.99 - a) / (mag(v(out)[1]) - a)",
        [
            "real(frequency[0] + f * (frequency[1] - frequency[0]))",
            "ph(v(out)[0]) + f * (ph(v(out)[1]) - ph(v(out)[0]))",
        ],
    );
    compare("first crossing Hz", actual[0], reference[0], 0., 1e-7);
    compare(
        "first crossing phase rad",
        actual[1],
        reference[1],
        0.,
        1e-7,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn meas_dc_extrema_coordinates_and_exact_ties() {
    for (range, last) in [("-4 4 .5", 3.0), ("4 -4 -.5", -2.0)] {
        // The divider extrema are unique. Both extrema of the constant
        // reference occur at the last sample traversed inside the window.
        let deck = format!("{MEAS_DIVIDER}Vref ref 0 2\n.DC V1 {range}\n");
        let values = compare_measures(
            &deck,
            AnalysisKind::Dc,
            [
                "MAX_AT V(out)",
                "MIN_AT V(out)",
                "MAX_AT V(out) FROM=-2 TO=3",
                "MIN_AT V(out) FROM=-2 TO=3",
                "MAX_AT V(ref) FROM=-2 TO=3",
                "MIN_AT V(ref) FROM=-2 TO=3",
            ],
        );
        assert_eq!(values, [4.0, -4.0, 3.0, -2.0, last, last]);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn meas_ac_extrema_frequencies() {
    let values = compare_measures(
        &format!("{RC}.AC LIN 1001 100 1100\n"),
        AnalysisKind::Ac,
        [
            "MAX_AT V(out)",
            "MIN_AT V(out)",
            "MAX_AT VM(out) FROM=200 TO=1k",
            "MIN_AT VM(out) FROM=200 TO=1k",
            "MAX_AT VI(out)",
            "MIN_AT VI(out)",
        ],
    );
    // Im(1 / (1 + jωRC)) has its minimum at 1/(2πRC) ≈ 159.155 Hz.
    // The sampled minimum occurs at 159 Hz on the 1 Hz grid.
    assert_eq!(values, [100.0, 1100.0, 200.0, 1000.0, 1100.0, 159.0]);
}

#[test]
#[ignore = "requires ngspice"]
fn meas_tran_extrema_times_at_waveform_breakpoints() {
    let deck = "* PWL extrema\nV1 in 0 PWL(0 0 1m 2 2m -1 3m 3 4m -2 5m 0)\n\
                R1 in out 1k\nR2 out 0 1k\n.TRAN 10u 5m 0 10u\n";
    let values = compare_measures(
        deck,
        AnalysisKind::Tran,
        [
            "MAX_AT V(out)",
            "MIN_AT V(out)",
            "MAX_AT V(out) FROM=.5m TO=2.3m",
            "MIN_AT V(out) FROM=.5m TO=2.3m",
        ],
    );
    for (actual, exact) in values.into_iter().zip([3e-3, 4e-3, 1e-3, 2e-3]) {
        assert!((actual - exact).abs() < 1e-15);
    }
}

fn measure_keyword(kind: AnalysisKind) -> &'static str {
    match kind {
        AnalysisKind::Ac => "AC",
        AnalysisKind::Dc => "DC",
        AnalysisKind::Tran => "TRAN",
    }
}

fn measure_sweep<const N: usize>(deck: &str, kind: AnalysisKind, queries: [&str; N]) -> [f64; N] {
    let mut input = deck.to_owned();
    for (i, query) in queries.iter().enumerate() {
        input.push_str(&format!(".MEAS {} m{i} {query}\n", measure_keyword(kind)));
    }
    let mut session = SimulationSession::from_netlist(&input).unwrap();
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected measurements for {input}")
    };
    assert_eq!(analysis, kind);
    assert_eq!(results.len(), N);
    std::array::from_fn(|i| {
        assert_eq!(results[i].name, format!("m{i}"));
        results[i].value
    })
}

fn compare_measures<const N: usize>(
    deck: &str,
    kind: AnalysisKind,
    queries: [&str; N],
) -> [f64; N] {
    compare_measures_within(deck, kind, queries, 2e-6)
}

fn compare_measures_within<const N: usize>(
    deck: &str,
    kind: AnalysisKind,
    queries: [&str; N],
    limit: f64,
) -> [f64; N] {
    let actual = measure_sweep(deck, kind, queries);
    // Control commands retain named scalar vectors for inspection. In AC
    // ngspice uses VM for the magnitude that SPICECraft also accepts as V.
    let mut commands = String::from("run");
    for (i, query) in queries.iter().enumerate() {
        let command = format!("\nmeas {} m{i} {query}", measure_keyword(kind));
        if kind == AnalysisKind::Ac {
            commands.push_str(&command.replace("V(", "VM("));
        } else {
            commands.push_str(&command);
        }
    }
    let probes: [String; N] = std::array::from_fn(|i| format!("m{i}"));
    let reference = ngspice(deck, &commands, probes);
    for (i, query) in queries.iter().enumerate() {
        compare(query, actual[i], reference[i], 0., limit);
    }
    actual
}

// ngspice's control-language meas command does not expose PARAM results
// as vectors. Send both engines the same cards and read the batch report.
fn compare_param_report<const N: usize>(
    deck: &str,
    kind: AnalysisKind,
    names: [&str; N],
) -> [f64; N] {
    let input = format!("{deck}{NGSPICE_OPTIONS}\n.control\nrun\nquit\n.endc\n.end\n");
    let output = ngspice_output(&input, deck);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a measurement report for {deck}")
    };
    assert_eq!(analysis, kind);
    assert_eq!(results.len(), N);
    std::array::from_fn(|i| {
        let name = names[i];
        assert_eq!(results[i].name, name);
        let reference = stdout
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim() == name)
            // TRIG/TARG also prints the two endpoint times after the delay.
            .and_then(|(_, value)| value.split_whitespace().next())
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| panic!("missing or invalid {name} for {deck}\n{stdout}"));
        compare(name, results[i].value, reference, 0., 5e-6);
        results[i].value
    })
}

#[test]
#[ignore = "requires ngspice"]
fn meas_param_dc_gain_and_full_scale_output() {
    let deck = "* Divider gain and full-scale output\n.PARAM fullscale=5 lower=2k\n\
        V1 in 0 0\nR1 in out 1k\nR2 out 0 {lower}\n.DC V1 -3 5 .25\n\
        .MEAS DC leftv FIND V(out) AT=-2\n\
        .MEAS DC rightv FIND V(out) AT=4\n\
        .MEAS DC delta PARAM='rightv - leftv'\n\
        .MEAS DC gain PARAM='delta / 6'\n\
        .MEAS DC swing PARAM='gain * fullscale'\n";
    let [_, _, delta, gain, swing] = compare_param_report(
        deck,
        AnalysisKind::Dc,
        ["leftv", "rightv", "delta", "gain", "swing"],
    );
    assert!((delta - 4.).abs() < 1e-8);
    assert!((gain - 2. / 3.).abs() < 1e-8);
    assert!((swing - 10. / 3.).abs() < 1e-8);
}

#[test]
#[ignore = "requires ngspice"]
fn meas_param_ac_half_power_bandwidth_and_quality_factor() {
    let deck = "* Series RLC bandwidth\n.PARAM nominal=10k\n\
        V1 in 0 DC 0 AC 1\nL1 in x 1m\nC1 x out 250n\nR1 out 0 50\n\
        .AC LIN 3001 1000 31000\n\
        .MEAS AC lowerhz WHEN VM(out)=0.707106781186548 RISE=1\n\
        .MEAS AC upperhz WHEN VM(out)=0.707106781186548 FALL=1\n\
        .MEAS AC bandwidth PARAM='upperhz - lowerhz'\n\
        .MEAS AC centerhz PARAM='sqrt(lowerhz * upperhz)'\n\
        .MEAS AC qfactor PARAM='centerhz / bandwidth'\n\
        .MEAS AC scaled PARAM='centerhz / nominal'\n";
    let [_, _, width, center, quality, scaled] = compare_param_report(
        deck,
        AnalysisKind::Ac,
        [
            "lowerhz",
            "upperhz",
            "bandwidth",
            "centerhz",
            "qfactor",
            "scaled",
        ],
    );
    // The 10 Hz grid interpolates the two crossings of |H| = 1/√2.
    let exact_width = 50. / (std::f64::consts::TAU * 1e-3);
    let exact_center = 1. / (std::f64::consts::TAU * (1e-3_f64 * 250e-9).sqrt());
    assert!((width - exact_width).abs() < 0.01);
    assert!((center - exact_center).abs() < 0.01);
    assert!((quality - exact_center / exact_width).abs() < 2e-6);
    assert!((scaled - exact_center / 1e4).abs() < 1e-6);
}

#[test]
#[ignore = "requires ngspice"]
fn meas_param_tran_mean_propagation_delay() {
    let deck = "* RC delay\n.PARAM tau=1u\n\
        V1 in 0 PULSE(0 1 1u 100n 100n 10u 30u)\nR1 in out 1k\nC1 out 0 1n\n\
        .TRAN 20n 16u 0 2n\n\
        .MEAS TRAN tin WHEN V(in)=.5 RISE=1\n\
        .MEAS TRAN tout WHEN V(out)=.5 RISE=1\n\
        .MEAS TRAN tdhigh PARAM='tout - tin'\n\
        .MEAS TRAN tdlow TRIG V(in) VAL=.5 FALL=1 TARG V(out) VAL=.5 FALL=1\n\
        .MEAS TRAN avgdelay PARAM='(tdhigh + tdlow) / 2'\n\
        .MEAS TRAN reltime PARAM='avgdelay / tau'\n";
    let [_, _, high, low, average, normalized] = compare_param_report(
        deck,
        AnalysisKind::Tran,
        ["tin", "tout", "tdhigh", "tdlow", "avgdelay", "reltime"],
    );
    // A 100 ns ramp spans 0.1τ. The falling edge follows the rising
    // edge by 10.1τ, so the output has not quite reached its final value.
    let rise = (2. * 0.05_f64.sinh() / 0.05).ln();
    let fall = rise + (-(-10.1_f64).exp()).ln_1p();
    assert!((high - rise * 1e-6).abs() < 2e-12);
    assert!((low - fall * 1e-6).abs() < 2e-12);
    assert!((average - (rise + fall) * 0.5e-6).abs() < 2e-12);
    assert!((normalized - (rise + fall) * 0.5).abs() < 2e-6);
}

#[test]
#[ignore = "requires ngspice"]
fn step_param_indirect_drive_and_controlled_gains() {
    // Only slope refers to the stepped parameter. Both levels of derived
    // parameters affect the DC sources and gains, including their signs.
    let circuit = ".PARAM slope={trim - .5}\n.PARAM gain={2 * slope}\n\
        Vref ref 0 1\nVdrive pin ref DC {gain + offset}\n\
        Iload ref load DC {slope * 1m}\nRload load ref 1k\n\
        E1 e ref pin ref {gain + 1}\nG1 g ref pin ref {gain * 1m}\n\
        F1 f ref Vsense {slope - offset}\nH1 h ref Vsense {gain * 1k}\n\
        Vsense pin tap 0\nRin tap ref 1k\n\
        Re e ref 1k\nRg g ref 1k\nRf f ref 1k\nRh h ref 1k\n";
    compare_step_biases(
        circuit,
        ".25",
        "-1 1 .5",
        &[-1., -0.5, 0., 0.5, 1.],
        ["pin", "load", "e", "g", "f", "h"],
        2e-8,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn step_param_overrides_derived_trim_and_updates_temperature() {
    let circuit = ".PARAM shifted={trim + 1}\n.PARAM ambient={25 * shifted - 15}\n\
        .PARAM linear={shifted * 1m}\n.PARAM quadratic={(2 - shifted) * 1u}\n\
        .TEMP {ambient}\nV1 in 0 9\n\
        R1 in out {1k + shifted * 100} TC1={linear} TC2={quadratic}\nR2 out 0 2k\n";
    // The nominal expression gives trim=0.5. The step overrides that
    // expression before resolving temperature, resistance and coefficients.
    compare_step_biases(
        circuit,
        "{offset + .25}",
        "2 -1 -1",
        &[2., 1., 0., -1.],
        ["out"],
        2e-8,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn step_param_diode_model_and_bias_current() {
    // D2 sees the same stepped model as D1 but a fixed drive. This isolates
    // the model change from the independent current-source expression.
    let circuit = ".PARAM leakage={1e-14 * (4 - trim)}\n\
        I1 0 a DC {(trim + 3) * .4m}\nI2 0 b 1m\nD1 a 0 DM\nD2 b 0 DM\n\
        .MODEL DM D(IS={leakage} RS={20 + trim * 10} N=1.2)\n";
    compare_step_biases(
        circuit,
        ".25",
        "-2 2 1",
        &[-2., -1., 0., 1., 2.],
        ["a", "b"],
        1e-6,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn step_param_bjt_gain_and_early_voltage() {
    // Only the model depends on trim. A fixed base current makes the
    // collector load sensitive to both forward gain and Early voltage.
    let circuit = ".PARAM gain={40 + 10 * trim}\nVsup rail 0 5\nIb 0 b 10u\n\
        Rc rail c 1k\nQ1 c b 0 Qgain\n\
        .MODEL Qgain NPN(IS=2e-14 BF={gain} VAF={75 + trim * 20})\n";
    compare_step_biases(
        circuit,
        ".25",
        "-2 2 1",
        &[-2., -1., 0., 1., 2.],
        ["b", "c"],
        1e-6,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn step_param_resistor_model_with_instance_override() {
    // Both dividers use the same model. R3 suppresses its linear term,
    // leaving the quadratic coefficient free to change in every trial.
    let circuit = ".PARAM alpha={trim * 1m}\nV1 in 0 9\n\
        R1 in out 1k RREF\nR2 out 0 2k\nR3 in tap 1k RREF TC1=0\nR4 tap 0 2k\n\
        .MODEL RREF RES(TC1={alpha} TC2={2u + trim * 1u} TNOM=20)\n.TEMP 85\n";
    compare_step_biases(
        circuit,
        ".25",
        "2 -2 -1",
        &[2., 1., 0., -1., -2.],
        ["out", "tap"],
        2e-8,
    );
}

fn compare_step_biases<const N: usize>(
    circuit: &str,
    nominal: &str,
    range: &str,
    grid: &[f64],
    nodes: [&str; N],
    tolerance: f64,
) {
    let deck = |trim: &str, step: &str| {
        format!("* Parameter trials\n.PARAM offset=.25\n.PARAM trim={trim}\n{circuit}{step}.OP\n")
    };
    let input = deck(nominal, &format!(".STEP PARAM trim {range}\n"));
    let prepared = spice_core::parser::parse_prepared_netlist(&input)
        .unwrap()
        .without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let bias = DCAnalysis::new().run(session.circuit()).unwrap();
    let temperature = session.circuit().ambient_temperature_c();
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep for {input}")
    };
    assert_eq!(result.step_values, grid);
    assert_eq!(result.node_voltages.len(), grid.len());
    assert_eq!(session.circuit().ambient_temperature_c(), temperature);
    assert_eq!(DCAnalysis::new().run(session.circuit()).unwrap(), bias);

    // ngspice 44.2 has no .STEP. Start a new process per value, replacing
    // only the trim declaration and omitting .STEP. Both engines evaluate
    // the same downstream expressions independently.
    for (row, trim) in result.node_voltages.iter().zip(grid) {
        let fixed = deck(&trim.to_string(), "");
        let reference = ngspice(&fixed, "run", nodes.map(|node| format!("v({node})")));
        for (node, voltage) in nodes.into_iter().zip(reference) {
            let actual = real_node_value(session.circuit(), row, node).unwrap();
            compare(
                &format!("V({node}) at trim={trim}"),
                actual,
                voltage,
                tolerance,
                0.,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn fractional_dc_sweep() {
    let mut session =
        SimulationSession::from_netlist(&format!("{DIVIDER}.DC V1 0 1 0.3\n")).unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected source sweep")
    };
    let reference = ngspice(
        DIVIDER,
        "dc V1 0 1 0.3",
        ["v(out)[0]", "v(out)[1]", "v(out)[2]", "v(out)[3]"],
    );
    assert_eq!(result.source_values, [0.0, 0.3, 0.6, 0.9]);
    assert_eq!(result.node_voltages.len(), reference.len());
    for (i, (row, value)) in result.node_voltages.iter().zip(reference).enumerate() {
        compare(
            &format!("output V at V1 = {} V", result.source_values[i]),
            real_node_value(session.circuit(), row, "out").unwrap(),
            value,
            1e-12,
            1e-8,
        );
    }
}

// Both simulators read exactly the same .DC card. Compare the actual
// abscissas as well as the solution, including the last point before a bound.
fn dc_trace(deck: &str, scale: &str, grid: [f64; 4]) -> ([f64; 4], [f64; 4]) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let operating_point = |session: &mut SimulationSession| {
        let RunOutput::OperatingPoint { voltages, .. } =
            session.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected an operating point")
        };
        real_node_value(session.circuit(), &voltages, "out").unwrap()
    };
    let nominal = operating_point(&mut session);
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep for {deck}")
    };
    assert_eq!(result.source_values, grid);
    assert_eq!(result.node_voltages.len(), grid.len());
    assert_eq!(operating_point(&mut session), nominal);

    let [count, x0, x1, x2, x3, y0, y1, y2, y3] = ngspice(
        deck,
        &format!("run\nlet axis = \"{scale}\""),
        [
            "length(axis)",
            "axis[0]",
            "axis[1]",
            "axis[2]",
            "axis[3]",
            "v(out)[0]",
            "v(out)[1]",
            "v(out)[2]",
            "v(out)[3]",
        ],
    );
    assert_eq!(count, grid.len() as f64);
    for (value, expected) in result.source_values.iter().zip([x0, x1, x2, x3]) {
        compare(scale, *value, expected, 0.0, 0.0);
    }
    let actual = std::array::from_fn(|i| {
        real_node_value(session.circuit(), &result.node_voltages[i], "out").unwrap()
    });
    (actual, [y0, y1, y2, y3])
}

#[test]
#[ignore = "requires ngspice"]
fn dc_resistor_sweep_in_both_directions() {
    for (range, grid) in [
        ("250 3.25k 1k", [250., 1250., 2250., 3250.]),
        ("3k 100 -800", [3000., 2200., 1400., 600.]),
    ] {
        let deck = format!("{DIVIDER}.DC R1 {range}\n");
        let (actual, reference) = dc_trace(&deck, "res-sweep", grid);
        for (i, resistance) in grid.into_iter().enumerate() {
            compare(
                &format!("divider V at R1={resistance} Ω"),
                actual[i],
                reference[i],
                0.,
                1e-8,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn dc_temperature_sweep_in_both_directions() {
    for (range, grid) in [
        ("-40 80 40", [-40., 0., 40., 80.]),
        ("100 -20 -35", [100., 65., 30., -5.]),
    ] {
        let deck = format!(
            "* Diode temperature sweep\nI1 0 out 1m\nD1 out 0 DM\n\
             .model DM D(IS=1e-14 N=1 TNOM=20 EG=1.11 XTI=3)\n.TEMP 37\n.DC TEMP {range}\n"
        );
        let (actual, reference) = dc_trace(&deck, "temp-sweep", grid);
        for (i, celsius) in grid.into_iter().enumerate() {
            compare(
                &format!("diode V at {celsius} °C"),
                actual[i],
                reference[i],
                2e-6,
                0.,
            );
            if i > 0 {
                compare(
                    &format!("diode ΔV from {} to {celsius} °C", grid[0]),
                    actual[i] - actual[0],
                    reference[i] - reference[0],
                    2e-6,
                    0.,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn nested_dc_descending_resistance_and_supply() {
    let deck = format!("{DIVIDER}.DC R1 3k 200 -800 V1 5 1 -2\n");
    let rows = nested_dc_trace(
        &deck,
        ("R1", [3000., 2200., 1400., 600.]),
        ("V1", [5., 3., 1.]),
        ["out"],
    );
    let [count, samples @ ..] = ngspice(
        &deck,
        "run\nlet axis = \"res-sweep\"",
        nested_dc_probes::<{ 1 + 12 * 3 }>(&["axis", "v(in)", "v(out)"]),
    );
    assert_eq!(count, rows.len() as f64);
    for ((r, v, [out]), &[r1, supply, voltage]) in rows.into_iter().zip(samples.as_chunks::<3>().0)
    {
        compare("inner R1 (Ω)", r, r1, 0., 0.);
        compare("outer V1 (V)", v, supply, 0., 0.);
        compare(
            &format!("divider V at R1={r} Ω, V1={v} V"),
            out,
            voltage,
            0.,
            1e-8,
        );
        assert!((out - v * 2000. / (r + 2000.)).abs() < 1e-8);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn nested_dc_bjt_collector_curves() {
    // The 0 V sensor exposes the outer drive in ngspice. Hsample converts
    // the signed supply current to a node voltage at 1 V/mA in SPICECraft.
    let deck = "* Common-emitter curves\nVce c 0 2\nIbase 0 feed 25u\nVsense feed b 0\n\
        Q1 c b 0 QM\n.model QM NPN(IS=2e-14 BF=40 BR=1 VAF=50 VAR=20)\n\
        Hsample out 0 Vce -1k\n.DC Vce 0 1.6 .5 Ibase 10u 30u 10u\n";
    let rows = nested_dc_trace(
        deck,
        ("Vce", [0., 0.5, 1., 1.5]),
        ("Ibase", [10e-6, 20e-6, 30e-6]),
        ["b", "out"],
    );
    let [count, samples @ ..] = ngspice(
        deck,
        "run\nlet axis = \"v-sweep\"",
        nested_dc_probes::<{ 1 + 12 * 4 }>(&["axis", "i(Vsense)", "v(b)", "-i(Vce)"]),
    );
    assert_eq!(count, rows.len() as f64);
    for ((v, i, [base, out]), &[vce, ib, vb, ic]) in
        rows.into_iter().zip(samples.as_chunks::<4>().0)
    {
        compare("inner Vce (V)", v, vce, 0., 0.);
        compare("outer Ibase (A)", i, ib, 1e-18, 0.);
        let label = format!("at Vce={v} V, Ibase={i} A");
        compare(&format!("base V {label}"), base, vb, 2e-6, 0.);
        compare(
            &format!("collector A {label}"),
            out / 1000.,
            ic,
            1e-11,
            2e-6,
        );
    }
}

fn nested_dc_trace<const N: usize>(
    deck: &str,
    inner: (&str, [f64; 4]),
    outer: (&str, [f64; 3]),
    nodes: [&str; N],
) -> Vec<(f64, f64, [f64; N])> {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let nominal = DCAnalysis::new().run(session.circuit()).unwrap();
    let RunOutput::NestedDcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected nested DC sweep for {deck}")
    };
    assert_eq!(result.inner_name, inner.0);
    assert_eq!(result.outer_name, outer.0);
    assert_eq!(result.inner_values, inner.1);
    assert_eq!(result.outer_values, outer.1);
    assert_eq!(DCAnalysis::new().run(session.circuit()).unwrap(), nominal);

    // The first target runs through its entire grid for each outer setting.
    let width = result.inner_values.len();
    assert_eq!(
        result.node_voltages.len(),
        width * result.outer_values.len()
    );
    result
        .node_voltages
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let samples = nodes.map(|name| real_node_value(session.circuit(), row, name).unwrap());
            (
                result.inner_values[i % width],
                result.outer_values[i / width],
                samples,
            )
        })
        .collect()
}

// Query the length as well as the individual rows so an extra point at
// either bound cannot silently pass the comparison.
fn nested_dc_probes<const N: usize>(columns: &[&str]) -> [String; N] {
    std::array::from_fn(|i| match i.checked_sub(1) {
        None => "length(axis)".to_owned(),
        Some(j) => format!("{}[{}]", columns[j % columns.len()], j / columns.len()),
    })
}

#[test]
#[ignore = "requires ngspice"]
fn diode_operating_point_and_temperature() {
    let mut session = SimulationSession::from_netlist(DIODE).unwrap();
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected DC output")
    };
    let [dc] = ngspice(DIODE, "op", ["v(out)"]);
    let nominal = real_node_value(session.circuit(), &voltages, "out").unwrap();
    compare("diode V", nominal, dc, 2e-6, 0.0);

    compare_temperature_sweep(DIODE, [27.0, 56.0, 85.0]);
}

#[test]
#[ignore = "requires ngspice"]
fn diode_breakdown_clamp_dc_and_ac() {
    for (temp, model) in [
        (27, "IS=1e-14 IBV=1m"),
        (27, "IS=1e-14 N=1.5"),
        (27, "IS=1u N=1.5 NBV=2 IBV=500u RS=10 TT=1u"),
        (-40, "IS=1n TNOM=35 RS=100 TT=1u"),
        (100, "IS=1n TNOM=35 RS=100 TT=1u"),
    ] {
        // Ground the anode. Supply current is negative, while an increasing
        // drive raises the cathode by the clamp's incremental voltage gain.
        let deck = format!(
            "* Reverse diode clamp\n.temp {temp}\nV1 in 0 DC 10 AC 1\nR1 in out 1k\n\
             D1 0 out DZ\n.model DZ D(BV=5.1 {model})\n"
        );
        let session = SimulationSession::from_netlist_strict(&deck, "clamp.cir").unwrap();
        let circuit = session.circuit();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let (dc, state) = DCAnalysis::new().operating_point_state(circuit).unwrap();
        let ac = ACAnalysis::new(1e5, 1e5, 1).run(circuit).unwrap();
        let gain = ac[0].voltages[out];
        let [bias, current, re, im] = ngspice(
            &deck,
            "op\nac lin 1 100k 100k",
            ["op1.out", "op1.v1#branch", "real(v(out))", "imag(v(out))"],
        );
        let label = format!("clamp {temp} °C {model}");
        compare(&format!("{label} DC V"), dc[out], bias, 1e-6, 0.);
        compare(
            &format!("{label} supply A"),
            state.branch_currents["v1"],
            current,
            1e-9,
            0.,
        );
        compare(&format!("{label} real gain"), gain.re, re, 1e-11, 5e-6);
        compare(&format!("{label} imaginary gain"), gain.im, im, 1e-11, 5e-6);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn model_lookup_follows_the_declaring_definition() {
    // The caller's local declaration must not flow through Xchild into
    // a separately defined callee. Use mixed case and forward references.
    let (sources, calls) = (
        "Ia 0 a 1m\nIb 0 b 1m\nIc 0 c 1m\nId 0 d 1m\n",
        "X1 a b outer\nX2 c sibling\nX3 d child\n",
    );
    for (device, kind, global, outer, sibling, options, tolerance) in [
        (
            "D1 p 0",
            "D",
            "IS=1n",
            "IS={leak}",
            "IS=1e-18",
            ".param leak=1p",
            5e-7,
        ),
        (
            "R1 p 0 1k",
            "R",
            "TC1=.01",
            "TC1=.02",
            "TC1=.03",
            ".temp 127",
            2e-8,
        ),
    ] {
        let deck = format!(
            "* {kind} local and global declarations\n{sources}{calls}\
             .subckt outer p q\n{device} DX\nXchild q child\n.model dx {kind}({outer})\n.ends\n\
             .subckt sibling p\n.model DX {kind}({sibling})\n{device} dx\n.ends\n\
             .subckt child p\n{device} dx\n.ends\n.model DX {kind}({global})\n{options}\n"
        );
        let reference = ngspice(&deck, "op", ["v(a)", "v(b)", "v(c)", "v(d)"]);
        let session = SimulationSession::from_netlist_strict(&deck, "scope.cir").unwrap();
        let circuit = session.circuit();
        let bias = DCAnalysis::new().run(circuit).unwrap();
        for (node, expected) in ["a", "b", "c", "d"].into_iter().zip(reference) {
            compare(
                &format!("{kind} scoped model v({node})"),
                real_node_value(circuit, &bias, node).unwrap(),
                expected,
                tolerance,
                0.,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn diode_operating_points_with_temp_directive() {
    const CELL: &str = "* Current-driven diode in a subcircuit\nI1 0 out 1m\nX1 out cell\n\
        .SUBCKT cell n\nD1 n 0 DM\n.ENDS\n\
        .MODEL DM D(IS=1e-14 N=1 TNOM=20 EG=1.11 XTI=3)\n";
    for celsius in [-40, 27, 85] {
        // Each simulator reads both the temperature and analysis from the same deck.
        for (name, deck) in [
            ("flat", format!("{DIODE}.TEMP {celsius}\n.OP\n")),
            (
                "subcircuit",
                format!("{CELL}.PARAM TC={celsius}\n.TEMP {{TC}}\n.OP\n"),
            ),
        ] {
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::OperatingPoint { voltages, .. } =
                session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected DC output")
            };
            let [reference] = ngspice(&deck, "run", ["v(out)"]);
            compare(
                &format!("{name} diode V at .TEMP {celsius} °C"),
                real_node_value(session.circuit(), &voltages, "out").unwrap(),
                reference,
                2e-6,
                0.0,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn forward_bias_diode_connected_bjt_above_one_volt() {
    for (kind, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        let deck = format!(
            "* High forward bias\nI1 0 b {sign}m\nQ1 b b 0 Qlow\n\
             .model Qlow {kind}(IS=1e-21 BF=100)\n.DC I1 {sign}m {}m {sign}m\n",
            5.0 * sign
        );
        // Tying B to C gives Vbc = 0. The source supplies both forward
        // transport current and its 1/BF contribution to the base current.
        check_forward_sweep(&deck, sign, VT_27C, 1e-21 * (1.0 + 1.0 / 100.0), 5e-7);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn forward_bias_diode_above_eighty_thermal_voltages() {
    let deck = "* Cold diode\nI1 0 b 1m\nD1 b 0 DT\n.model DT D(IS=1e-14)\n\
        .TEMP -150\n.DC I1 1m 5m 1m\n";
    // Use the nominal 27 °C model and default EG and XTI. At -150 °C
    // these five samples require exponents between 89 and 92.
    let ratio = 123.15 / 300.15;
    let vt = VT_27C * ratio;
    let saturation = 1e-14 * ratio.powi(3) * (1.11 * (VT_27C.recip() - vt.recip())).exp();
    check_forward_sweep(deck, 1.0, vt, saturation, 2e-7);
}

fn check_forward_sweep(deck: &str, sign: f64, vt: f64, saturation: f64, tolerance: f64) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a current sweep")
    };
    let currents = [1e-3, 2e-3, 3e-3, 4e-3, 5e-3].map(|i| sign * i);
    assert_eq!(result.source_values, currents);
    assert_eq!(result.node_voltages.len(), currents.len());
    let reference = ngspice(deck, "run", [0, 1, 2, 3, 4].map(|i| format!("v(b)[{i}]")));
    for ((row, drive), sample) in result.node_voltages.iter().zip(currents).zip(reference) {
        let actual = real_node_value(session.circuit(), row, "b").unwrap();
        let exact = sign * vt * (drive.abs() / saturation).ln_1p();
        let label = format!("forward bias V at I1={drive} A, VT={vt} V");
        compare(&label, actual, sample, tolerance, 0.);
        assert!(
            (actual - exact).abs() <= 1e-8,
            "{label} measured {actual:e}, analytic {exact:e}"
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn forward_bias_floating_diode_between_equal_resistors() {
    let deck = "* Floating diode\nVin in 0 5\nR1 in a 100\nD1 a b D\nR2 b 0 100\n\
        .model D D(IS=1e-14 N=1.5)\n.DC Vin 0 5 0.5\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a voltage sweep")
    };
    assert_eq!(result.node_voltages.len(), 11);
    let probes: [String; 22] =
        std::array::from_fn(|i| format!("v({})[{}]", ["a", "b"][i % 2], i / 2));
    let reference = ngspice(deck, "run", probes);
    for (i, (row, &[va, vb])) in result
        .node_voltages
        .iter()
        .zip(reference.as_chunks::<2>().0)
        .enumerate()
    {
        let supply = i as f64 * 0.5;
        assert_eq!(result.source_values[i], supply);
        let [a, b] = ["a", "b"].map(|node| real_node_value(session.circuit(), row, node).unwrap());
        compare(&format!("diode anode V at Vin={supply} V"), a, va, 3e-7, 0.);
        compare(
            &format!("diode cathode V at Vin={supply} V"),
            b,
            vb,
            3e-7,
            0.,
        );
        // Equal resistor drops give Va + Vb = Vin. The current through
        // R2 must match Shockley evaluated at the signed junction voltage.
        assert!((a + b - supply).abs() < 1e-8);
        let current = 1e-14 * ((a - b) / (1.5 * VT_27C)).exp_m1();
        assert!((current - b / 100.0).abs() < 1e-8);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn diode_connected_bjt_temperature() {
    let deck = "* BJT\nI1 0 out 1m\nQ1 out out 0 0 QMOD\n\
        .MODEL QMOD NPN(IS=2e-14 BF=5 TNOM=20 EG=0.9 XTI=2 XTB=1.5)\n";
    compare_temperature_sweep(deck, [20.0, 60.0, 100.0]);
}

fn compare_temperature_sweep(deck: &str, temperatures: [f64; 3]) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let [start, middle, stop] = temperatures;
    let RunOutput::ParameterSweep { result, .. } = session
        .run(AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Temperature,
            start,
            stop,
            points: 3,
        })
        .unwrap()
    else {
        panic!("expected temperature sweep")
    };
    let reference = ngspice(
        deck,
        &format!("dc temp {start} {stop} {}", middle - start),
        ["v(out)[0]", "v(out)[1]", "v(out)[2]"],
    );
    assert_eq!(result.step_values, temperatures);
    assert_eq!(result.node_voltages.len(), reference.len());
    let nominal = real_node_value(session.circuit(), &result.node_voltages[0], "out").unwrap();
    for (i, (row, value)) in result.node_voltages.iter().zip(reference).enumerate() {
        let actual = real_node_value(session.circuit(), row, "out").unwrap();
        compare(
            &format!("bias V at {} °C", temperatures[i]),
            actual,
            value,
            2e-6,
            0.0,
        );
        if i > 0 {
            compare(
                &format!("change in V from {start} °C to {} °C", temperatures[i]),
                actual - nominal,
                value - reference[0],
                2e-6,
                0.0,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn rc_complex_frequency_response() {
    let mut session = SimulationSession::from_netlist(&format!("{RC}.AC DEC 1 10 1k\n")).unwrap();
    let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected AC output")
    };
    let reference = ngspice(
        RC,
        "ac dec 1 10 1k",
        [
            "real(v(out)[0])",
            "imag(v(out)[0])",
            "real(v(out)[1])",
            "imag(v(out)[1])",
            "real(v(out)[2])",
            "imag(v(out)[2])",
        ],
    );
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    assert_eq!(results.len(), 3);
    for (point, pair) in results.iter().zip(reference.as_chunks::<2>().0) {
        let freq = point.frequency;
        compare(
            &format!("AC real V at {freq} Hz"),
            point.voltages[out].re,
            pair[0],
            0.0,
            1e-8,
        );
        compare(
            &format!("AC imaginary V at {freq} Hz"),
            point.voltages[out].im,
            pair[1],
            0.0,
            1e-8,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn rc_output_noise() {
    let mut session =
        SimulationSession::from_netlist(&format!("{RC}.NOISE V(out) V1 DEC 1 10 1k\n")).unwrap();
    let RunOutput::Noise { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected noise output")
    };
    let reference = ngspice(
        RC,
        "set temp=26.85\nnoise v(out) V1 dec 1 10 1k 1\nsetplot noise1",
        [
            "onoise_spectrum[0]",
            "onoise_spectrum[1]",
            "onoise_spectrum[2]",
        ],
    );
    assert_eq!(results.len(), reference.len());
    for (point, value) in results.iter().zip(reference) {
        compare(
            &format!("noise V/√Hz at {} Hz", point.frequency),
            point.noise_spectral_density,
            value,
            0.0,
            2e-5,
        );
    }
}

const RESISTOR_MODEL: &str = ".MODEL hot R(TC1=.002 TC2=5u TNOM=20)";

#[test]
#[ignore = "requires ngspice"]
fn step_temp_list_diode_with_temperature_dependent_feed_resistor() {
    let circuit = format!(
        "* Temperature-dependent limiter\nV1 in 0 5\nR1 in a 1k hot\nD1 a k DM\n\
         Rsense k 0 100\n{RESISTOR_MODEL}\n\
         .MODEL DM D(IS=10f N=1.5 RS=22 TNOM=35 EG=1.06 XTI=2.2)\n"
    );
    let deck = format!("{circuit}.TEMP 30\n.STEP TEMP LIST 85 -40 20 85\n.OP\n");
    let prepared = spice_core::parser::parse_prepared_netlist(&deck)
        .unwrap()
        .without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    session.set_sweep_workers(4).unwrap();
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a temperature sweep")
    };
    assert_eq!(result.step_values, [85., -40., 20., 85.]);
    assert_eq!(result.node_voltages.len(), 4);
    assert_eq!(result.node_voltages[0], result.node_voltages[3]);
    assert_eq!(session.circuit().ambient_temperature_c(), Some(30.));
    for (row, temp) in result.node_voltages.iter().zip(result.step_values) {
        // ngspice 44.2 has no .STEP. Solve each bias independently, using
        // supply current as a cross-check on the 100 Ω sense resistor.
        let fixed = format!("{circuit}.TEMP {temp}\n.OP\n");
        let [vd, supply] = ngspice(&fixed, "run", ["v(a,k)", "-i(v1)"]);
        let a = real_node_value(session.circuit(), row, "a").unwrap();
        let k = real_node_value(session.circuit(), row, "k").unwrap();
        let current = k / 100.;
        compare(&format!("diode drop V at {temp} °C"), a - k, vd, 5e-7, 0.);
        compare(
            &format!("sense current A at {temp} °C"),
            current,
            supply,
            5e-10,
            0.,
        );

        // Allow for the 1 pS node shunts in the independent load-line check.
        let dt = temp - 20.;
        let feed = 1000. * (1. + 0.002 * dt + 5e-6 * dt * dt);
        assert!((5. - a - current * feed).abs() < 5e-9);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn resistor_temperature_coefficients_and_instance_overrides() {
    for (card, nominal, tc1, tc2) in [
        ("1k TC=.003", 27., 0.003, 0.),
        ("1k TC1=.003 TC2=-2u", 27., 0.003, -2e-6),
        ("1k hot", 20., 0.002, 5e-6),
        ("1k hot TC1=.003", 20., 0.003, 5e-6),
        ("hot 1k TC2=-2u", 20., 0.002, -2e-6),
        ("1k hot TC=0", 20., 0., 5e-6),
        ("1k hot TC1=0 TC2=0", 20., 0., 0.),
    ] {
        for celsius in [-40., 20., 85.] {
            let deck = format!(
                "* Resistor temperature\nV1 in 0 9\nR1 in out {card}\nR2 out 0 2k\n\
                 {RESISTOR_MODEL}\n.TEMP {celsius}\n.OP\n"
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::OperatingPoint { voltages, .. } =
                session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected divider bias")
            };
            let actual = real_node_value(session.circuit(), &voltages, "out").unwrap();
            let [sample] = ngspice(&deck, "run", ["v(out)"]);
            let delta = celsius - nominal;
            let resistance = 1000. * (1. + tc1 * delta + tc2 * delta * delta);
            let exact = 9. * 2000. / (2000. + resistance);
            let label = format!("{card} divider V at {celsius} °C");
            compare(&label, actual, sample, 0., 1e-8);
            assert!(
                (actual - exact).abs() < 1e-8,
                "{label}: {actual} vs {exact}"
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn resistor_temperature_and_nominal_resistance_in_either_sweep_order() {
    for (ranges, scale, inner, outer) in [
        (
            "TEMP -10 80 30 R1 2k 1k -500",
            "temp-sweep",
            ("TEMP", [-10., 20., 50., 80.]),
            ("R1", [2000., 1500., 1000.]),
        ),
        (
            "R1 250 1750 500 TEMP -10 50 30",
            "res-sweep",
            ("R1", [250., 750., 1250., 1750.]),
            ("TEMP", [-10., 20., 50.]),
        ),
    ] {
        let deck = format!(
            "* Swept resistor temperature\nV1 in 0 9\nR1 in out 1k hot\nR2 out 0 2k\n\
             {RESISTOR_MODEL}\n.TEMP 85\n.DC {ranges}\n"
        );
        let rows = nested_dc_trace(&deck, inner, outer, ["out"]);
        let [count, samples @ ..] = ngspice(
            &deck,
            &format!("run\nlet axis = \"{scale}\""),
            nested_dc_probes::<{ 1 + 12 * 2 }>(&["axis", "v(out)"]),
        );
        assert_eq!(count, rows.len() as f64);
        for ((x, y, [out]), &[axis, voltage]) in rows.into_iter().zip(samples.as_chunks::<2>().0) {
            compare(scale, x, axis, 0., 0.);
            let (temp, nominal) = if inner.0 == "TEMP" { (x, y) } else { (y, x) };
            let delta = temp - 20.;
            let resistance = nominal * (1. + 0.002 * delta + 5e-6 * delta * delta);
            let label = format!("divider V at {temp} °C, nominal R1={nominal} Ω");
            compare(&label, out, voltage, 0., 1e-8);
            assert!((out - 9. * 2000. / (2000. + resistance)).abs() < 1e-8);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn resistor_temperature_sensitivity_to_nominal_values() {
    for celsius in [-40, 85] {
        let deck = format!(
            "* Nominal resistance sensitivities\nV1 in 0 9\nR1 in out 1k hot\n\
             R2 out 0 2k TC1=-.001 TC2=2u\n{RESISTOR_MODEL}\n.TEMP {celsius}\n"
        );
        let result = inferred_sensitivity(&format!("{deck}.SENS V(out)\n"));
        // Vary the nominal ohms on each card while holding temperature fixed.
        let [bias, r1, r2] = ngspice(
            &deck,
            "op\ndc R1 999.99 1000.01 .01\ndc R2 1999.99 2000.01 .01",
            [
                "op1.out",
                "(dc1.out[2]-dc1.out[0])/.02",
                "(dc2.out[2]-dc2.out[0])/.02",
            ],
        );
        compare(
            &format!("bias V at {celsius} °C"),
            result.output_voltage,
            bias,
            0.,
            1e-8,
        );
        compare_sensitivity(&result, bias, "R1", 1000., r1, 1e-8);
        compare_sensitivity(&result, bias, "R2", 2000., r2, 1e-8);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn resistor_temperature_rc_transfer_and_thermal_noise() {
    for celsius in [-40, 85] {
        let deck = format!(
            "* RC transfer and noise\nV1 in 0 DC 0 AC 1\nR1 in out 1k hot\nC1 out 0 1u\n\
             {RESISTOR_MODEL}\n.TEMP {celsius}\n.NOISE V(out) V1 DEC 1 10 100k\n"
        );
        compare_noise_and_transfer(&deck, "V1", NoiseInputKind::Voltage);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn resistor_noise_with_temp_directive() {
    for celsius in [-40.0_f64, 27.0, 85.0] {
        let deck = format!(
            "* Resistor noise\nI1 0 out DC 1m AC 1\nR1 out 0 1k\n\
             .TEMP {celsius}\n.NOISE V(out) I1 LIN 1 1k 1k\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Noise { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected noise output")
        };
        let [reference] = ngspice(&deck, "run\nsetplot noise1", ["onoise_spectrum"]);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].frequency, 1000.0);
        let actual = results[0].noise_spectral_density;
        let johnson = (4.0 * 1.380_649e-23 * (celsius + 273.15) * 1000.0).sqrt();
        assert!((actual / johnson - 1.0).abs() < 1e-8);
        compare(
            &format!("resistor noise V/√Hz at .TEMP {celsius} °C"),
            actual,
            reference,
            0.0,
            1e-6,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn noise_referred_to_voltage_source() {
    compare_input_noise(
        "V1",
        "V1 in 0 DC 0 AC 1\nR1 in mid 1k",
        NoiseInputKind::Voltage,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn noise_referred_to_current_source() {
    // The current source sinks current, reversing the transfer polarity.
    compare_input_noise(
        "I1",
        "I1 mid 0 DC 0 AC 1\nR1 mid 0 1k",
        NoiseInputKind::Current,
    );
}

fn compare_input_noise(source: &str, drive: &str, kind: NoiseInputKind) {
    let deck = format!(
        "* Two-stage RC ladder\n{drive}\nC1 mid 0 100n\nR2 mid out 2k\n\
         C2 out 0 10n\nR3 out 0 3k\n.TEMP 27\n.NOISE V(out) {source} DEC 1 10 100k\n"
    );
    compare_noise_and_transfer(&deck, source, kind);
}

fn compare_noise_and_transfer(deck: &str, source: &str, kind: NoiseInputKind) {
    let session = SimulationSession::from_netlist(deck).unwrap();
    let samples = NoiseAnalysis::new(10.0, 100_000.0, 1)
        .run_sweep_with_input(session.circuit(), source, ACSweepMode::Decade)
        .unwrap();

    // A separate unit-drive AC solve gives the complex transfer, including
    // the sign and phase that cannot be inferred from the two noise densities.
    let probes: [String; 20] = std::array::from_fn(|index| {
        let i = index / 4;
        match index % 4 {
            0 => format!("noise1.onoise_spectrum[{i}]"),
            1 => format!("noise1.inoise_spectrum[{i}]"),
            2 => format!("real(v(out)[{i}])"),
            _ => format!("imag(v(out)[{i}])"),
        }
    });
    let reference = ngspice(deck, "run\nac dec 1 10 100k", probes);
    let unit = match kind {
        NoiseInputKind::Voltage => "V",
        NoiseInputKind::Current => "A",
    };
    assert_eq!(samples.len(), 5);
    for (i, (point, &[output, input, re, im])) in
        samples.iter().zip(reference.as_chunks::<4>().0).enumerate()
    {
        let frequency = point.output.frequency;
        assert!((frequency / 10_f64.powi(i as i32 + 1) - 1.0).abs() < 1e-12);
        assert_eq!(point.input_kind, kind);
        compare(
            &format!("{source} output V/√Hz at {frequency} Hz"),
            point.output.total_noise,
            output,
            0.0,
            1e-6,
        );
        compare(
            &format!("{source} input {unit}/√Hz at {frequency} Hz"),
            point.input_noise.unwrap(),
            input,
            0.0,
            1e-6,
        );
        for (component, actual, expected) in [
            ("real", point.transfer.re, re),
            ("imaginary", point.transfer.im, im),
        ] {
            compare(
                &format!("{source} {component} transfer V/{unit} at {frequency} Hz"),
                actual,
                expected,
                0.0,
                1e-8,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn rc_charging_at_one_time_constant() {
    let mut session = SimulationSession::from_netlist(RC).unwrap();
    let RunOutput::Transient { result, .. } = session
        .run(AnalysisRequest::Transient {
            stop_time: 1e-3,
            time_step: 1e-6,
        })
        .unwrap()
    else {
        panic!("expected transient output")
    };
    let [reference] = ngspice(RC, "tran 1u 1m 0 1u uic", ["v(out)[length(v(out))-1]"]);
    assert_eq!(result.time_points.last(), Some(&1e-3));
    compare(
        "RC at 1 ms V",
        real_node_value(session.circuit(), result.voltages.last().unwrap(), "out").unwrap(),
        reference,
        1e-4,
        0.0,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn affine_feedback_with_signed_sense_current() {
    let deck = "* Feedback\nVin in 0 DC 0 AC 1 45\n\
        Bdrive out 0 V={2*V(in)+1000*I(Vsense)+7}\nVsense load out 0\n\
        Rload load 0 1k\nCload load 0 1u\n";
    let mut session =
        SimulationSession::from_netlist(&format!("{deck}.AC LIN 1 200 200\n")).unwrap();
    let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected AC output")
    };
    assert_eq!(results.len(), 1);
    let [vr, vi, ir, ii] = ngspice(
        deck,
        "ac lin 1 200 200",
        [
            "real(v(out))",
            "imag(v(out))",
            "real(i(Vsense))",
            "imag(i(Vsense))",
        ],
    );
    let voltage = results[0].voltages[session.circuit().get_node_index("out").unwrap() - 1];
    let current = results[0].branch_currents["vsense"];
    compare("feedback real V", voltage.re, vr, 2e-9, 0.0);
    compare("feedback imaginary V", voltage.im, vi, 2e-9, 0.0);
    compare("sense real A", current.re, ir, 2e-12, 0.0);
    compare("sense imaginary A", current.im, ii, 2e-12, 0.0);
}

const CONTROLLED_OUTPUTS: [&str; 4] = ["e", "g", "f", "h"];

fn controlled_decks() -> [(&'static str, String); 2] {
    const TOP: &str = "* Controlled sources with a non-ground reference\nVref ref 0 DC 1 AC 0.5\n";
    // F1 and H1 refer to a branch declared later in their own scope.
    const CELL: &str =
        "E1 e ref p ref 2\nG1 g ref p ref 2m\nF1 f ref Vsense 3\nH1 h ref Vsense 4k\n\
        Vsense p ref DC 2 AC 1 90 PWL(0 0 1m 3 2m -1)\nRin p ref 1k\n\
        Re e ref 1k\nRg g ref 1k\nRf f ref 1k\nRh h ref 1k\n";
    let nested = format!(
        "{TOP}Xstage ref e g f h wrapper\n.SUBCKT wrapper ref e g f h\n\
         Xcell ref e g f h controls\n.ENDS wrapper\n\
         .SUBCKT controls ref e g f h\n{CELL}.ENDS controls\n"
    );
    [("flat", format!("{TOP}{CELL}")), ("nested", nested)]
}

#[test]
#[ignore = "requires ngspice"]
fn controlled_sources_dc() {
    for (scope, deck) in controlled_decks() {
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::OperatingPoint { voltages, .. } =
            session.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected DC output")
        };
        let reference = ngspice(&deck, "op", CONTROLLED_OUTPUTS.map(|n| format!("v({n})")));
        for (node, expected) in CONTROLLED_OUTPUTS.into_iter().zip(reference) {
            compare(
                &format!("{scope} DC v({node})"),
                real_node_value(session.circuit(), &voltages, node).unwrap(),
                expected,
                2e-8,
                0.0,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn controlled_sources_ac() {
    for (scope, deck) in controlled_decks() {
        let mut session =
            SimulationSession::from_netlist(&format!("{deck}.AC LIN 1 1k 1k\n")).unwrap();
        let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected AC output")
        };
        assert_eq!(results.len(), 1);
        let (sense, ng_sense) = if scope == "nested" {
            ("xstage.xcell.vsense", "v.xstage.xcell.vsense")
        } else {
            ("vsense", "vsense")
        };
        let probes: [String; 10] = std::array::from_fn(|i| {
            let component = ["real", "imag"][i % 2];
            match CONTROLLED_OUTPUTS.get(i / 2) {
                Some(node) => format!("{component}(v({node}))"),
                None => format!("{component}(i({ng_sense}))"),
            }
        });
        let reference = ngspice(&deck, "ac lin 1 1k 1k", probes);
        let (voltages, &[ir, ii]) = reference.split_last_chunk::<2>().unwrap();
        let current = results[0].branch_currents[sense];
        compare(
            &format!("{scope} real i({sense})"),
            current.re,
            ir,
            2e-12,
            0.0,
        );
        compare(
            &format!("{scope} imaginary i({sense})"),
            current.im,
            ii,
            2e-12,
            0.0,
        );
        for (node, &[re, im]) in CONTROLLED_OUTPUTS
            .into_iter()
            .zip(voltages.as_chunks::<2>().0)
        {
            let voltage = results[0].voltages[session.circuit().get_node_index(node).unwrap() - 1];
            compare(
                &format!("{scope} real v({node})"),
                voltage.re,
                re,
                2e-8,
                0.0,
            );
            compare(
                &format!("{scope} imaginary v({node})"),
                voltage.im,
                im,
                2e-8,
                0.0,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn controlled_sources_transient() {
    for (scope, deck) in controlled_decks() {
        let session = SimulationSession::from_netlist(&deck).unwrap();
        // With only resistive loads the voltage tracks the PWL input exactly.
        // Sample both ramps on the same fixed grid as ngspice's linearize.
        let mut analysis = TransientAnalysis::new(2e-3, 500e-6);
        analysis.timestep_controller.min_timestep = 500e-6;
        analysis.timestep_controller.max_timestep = 500e-6;
        let result = analysis.run(session.circuit()).unwrap();
        assert_eq!(result.time_points, [0.0, 500e-6, 1e-3, 1.5e-3, 2e-3]);
        let probes: [String; 16] =
            std::array::from_fn(|i| format!("v({})[{}]", CONTROLLED_OUTPUTS[i / 4], i % 4 + 1));
        let reference = ngspice(&deck, "tran 500u 2m\nlinearize v(e) v(g) v(f) v(h)", probes);
        for (node, samples) in CONTROLLED_OUTPUTS
            .into_iter()
            .zip(reference.as_chunks::<4>().0)
        {
            let index = session.circuit().get_node_index(node).unwrap() - 1;
            for (i, &expected) in samples.iter().enumerate() {
                let time = result.time_points[i + 1];
                compare(
                    &format!("{scope} v({node}) at {time} s"),
                    result.voltages[i + 1][index],
                    expected,
                    2e-8,
                    0.0,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn ideal_voltage_gain_under_heavy_load() {
    // The 1 µΩ load exposes any unintended output impedance.
    // Scale the input to keep the load current in amperes.
    let deck = "* Heavily loaded voltage amplifier\n\
        Vctrl in 0 DC 1u AC 1u 45 PWL(0 0 1u 2u 2u -1u)\n\
        Edriver out 0 in 0 2\nRload out 0 1u\n";
    let reference = ngspice(
        deck,
        "op\nac lin 1 1k 1k\ntran 1u 2u\nlinearize v(out)",
        [
            "op1.out",
            "real(ac1.out)",
            "imag(ac1.out)",
            "real(ac1.edriver#branch)",
            "imag(ac1.edriver#branch)",
            "v(out)[1]",
            "v(out)[2]",
        ],
    );
    let session = SimulationSession::from_netlist(deck).unwrap();
    let circuit = session.circuit();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let dc = DCAnalysis::new().run(circuit).unwrap();
    let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
    let volts = ac[0].voltages[out];
    let amps = ac[0].branch_currents["edriver"];
    let mut analysis = TransientAnalysis::new(2e-6, 1e-6);
    analysis.timestep_controller.min_timestep = 1e-6;
    analysis.timestep_controller.max_timestep = 1e-6;
    let trace = analysis.run(circuit).unwrap();
    assert_eq!(trace.time_points, [0.0, 1e-6, 2e-6]);
    let measurements = [
        ("DC V", dc[out]),
        ("AC real V", volts.re),
        ("AC imaginary V", volts.im),
        ("AC real A", amps.re),
        ("AC imaginary A", amps.im),
        ("V at 1 µs", trace.voltages[1][out]),
        ("V at 2 µs", trace.voltages[2][out]),
    ];
    for ((name, actual), expected) in measurements.into_iter().zip(reference) {
        compare(&format!("Edriver {name}"), actual, expected, 0.0, 1e-8);
    }
}

// Interpolate the adaptive trace at the physical time of an ngspice sample.
fn transient_voltage(result: &TransientResult, out: usize, t: f64) -> f64 {
    if t == result.time_points[0] {
        return result.voltages[0][out];
    }
    let right = result.time_points.partition_point(|&time| time < t);
    let t0 = result.time_points[right - 1];
    let t1 = result.time_points[right];
    let v0 = result.voltages[right - 1][out];
    let v1 = result.voltages[right][out];
    v0 + (v1 - v0) * (t - t0) / (t1 - t0)
}

fn compare_startup(label: &str, actual: f64, reference: f64, analytic: f64, tolerance: f64) {
    compare(label, actual, reference, tolerance, 0.0);
    for value in [actual, reference] {
        assert!(
            (value - analytic).abs() <= tolerance,
            "{label} measured {value:e} V, analytic {analytic:e} V"
        );
    }
}

fn check_startup(source: &str, capacitor: &str, inductor: &str, drive: f64, ic_volts: [f64; 2]) {
    const NODES: [&str; 2] = ["rc", "rl"];
    const TICKS: [usize; 4] = [10, 50, 100, 200];
    const TOLERANCE: f64 = 5e-6;

    for uic in [false, true] {
        let mode = if uic { " UIC" } else { "" };
        let deck = format!(
            "* RC and RL startup\nV1 in 0 {source}\nRc in rc 1k\n{capacitor}\n\
             {inductor}\nRl rl 0 1k\n.TRAN 10u 2m 0 1u{mode}\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        assert_eq!(result.time_points.last(), Some(&2e-3));
        let probes: [String; NODES.len() * TICKS.len()] = std::array::from_fn(|i| {
            format!("v({})[{}]", NODES[i / TICKS.len()], TICKS[i % TICKS.len()])
        });
        let reference = ngspice(&deck, "run\nlinearize v(rc) v(rl)", probes);

        // Both time constants are 1 ms. The RL output is the voltage across
        // 1 kΩ, so +1 mA from in to rl contributes +1 V at startup.
        for (i, node) in NODES.into_iter().enumerate() {
            let out = session.circuit().get_node_index(node).unwrap() - 1;
            let start = if uic { ic_volts[i] } else { drive };
            for (j, tick) in TICKS.into_iter().enumerate() {
                let t = (tick as f64 * 10e-6).min(2e-3);
                let exact = drive + (start - drive) * (-t / 1e-3).exp();
                let actual = transient_voltage(&result, out, t);
                let expected = reference[i * TICKS.len() + j];
                let label =
                    format!("{source} {capacitor} {inductor} .TRAN{mode} v({node}) at {t} s");
                compare_startup(&label, actual, expected, exact, TOLERANCE);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn inferred_transient_startup_with_constant_drive() {
    check_startup("DC 2", "Cc rc 0 1u", "Ll in rl 1", 2.0, [0.0, 0.0]);
    check_startup(
        "DC 2",
        "Cc rc 0 1u IC=1",
        "Ll in rl 1 IC=-3m",
        2.0,
        [1.0, -3.0],
    );
}

#[test]
#[ignore = "requires ngspice"]
fn inferred_transient_startup_with_zero_input_and_reversed_terminals() {
    check_startup(
        "DC 0",
        "Cc rc 0 1u IC=-1.5",
        "Ll in rl 1 IC=2m",
        0.0,
        [-1.5, 2.0],
    );
    check_startup(
        "DC 0",
        "Cc 0 rc 1u IC=-1.5",
        "Ll rl in 1 IC=2m",
        0.0,
        [1.5, -2.0],
    );
}

#[test]
#[ignore = "requires ngspice"]
fn inferred_transient_startup_with_explicit_dc_and_waveforms() {
    // Both delays last longer than the simulation. Transient bias must use
    // the waveform at time zero.
    for (source, drive) in [
        ("DC 4 PULSE(1 3 3m 1u 1u 1m 8m)", 1.0),
        ("DC 4 SIN(2 1 100 3m)", 2.0),
    ] {
        check_startup(source, "Cc rc 0 1u", "Ll in rl 1", drive, [0.0, 0.0]);
    }
}

const FLOATING_IC: &str = "* Floating capacitor\nVdrive in 0 4\nR1 in out 500\nR2 ref 0 500\n\
    C1 out ref 1u\n.IC V(out)=2 V(ref)=-1\n";

#[test]
#[ignore = "requires ngspice"]
fn node_ic_leaves_the_operating_point_unchanged() {
    let deck = format!("{FLOATING_IC}.OP\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected operating point")
    };
    let [out, reference] = ngspice(&deck, "run", ["v(out)", "v(ref)"]);
    for (node, expected, dc) in [("out", out, 4.0), ("ref", reference, 0.0)] {
        let actual = real_node_value(session.circuit(), &voltages, node).unwrap();
        compare_startup(&format!(".IC .OP v({node})"), actual, expected, dc, 1e-8);
    }
}

fn check_node_ic(
    circuit: &str,
    node: &str,
    pinned: f64,
    released: f64,
    uic_start: f64,
    equilibrium: f64,
) {
    for uic in [false, true] {
        let mode = if uic { " UIC" } else { "" };
        let deck = format!("{circuit}.TRAN 10u 2m 0 1u{mode}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        assert_eq!(result.time_points.first(), Some(&0.0));
        assert_eq!(result.time_points.last(), Some(&2e-3));
        let out = session.circuit().get_node_index(node).unwrap() - 1;
        // ngspice starts the UIC trace at its first positive step. Only
        // ordinary startup has a physical t=0 sample of the pinned node.
        let ticks = [if uic { 1 } else { 0 }, 10, 50, 100, 200];
        let reference = ngspice(
            &deck,
            &format!("run\nlinearize v({node})"),
            ticks.map(|i| format!("v({node})[{i}]")),
        );
        let start = if uic { uic_start } else { released };
        for (tick, sample) in ticks.into_iter().zip(reference) {
            let t = (f64::from(tick) * 10e-6).min(2e-3);
            let actual = transient_voltage(&result, out, t);
            let exact = if tick == 0 {
                pinned
            } else {
                equilibrium + (start - equilibrium) * (-t / 1e-3).exp()
            };
            let label = format!(".IC .TRAN{mode} v({node}) at {t} s from {start} V");
            compare_startup(&label, actual, sample, exact, 5e-6);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn node_ic_releases_both_terminals_of_a_floating_capacitor() {
    // A 3 V difference survives release. The equal resistors immediately
    // impose V(out) + V(ref) = 4 V, giving 3.5 V and 0.5 V at t=0+.
    check_node_ic(FLOATING_IC, "out", 2.0, 3.5, 3.5, 4.0);
    check_node_ic(FLOATING_IC, "ref", -1.0, 0.5, 0.5, 0.0);
}

#[test]
#[ignore = "requires ngspice"]
fn node_ic_with_driven_reference_and_component_override() {
    // The unlisted ref node contributes zero to the UIC voltage difference.
    // Vref then lifts the output to 3 V. Reversing the capacitor and giving
    // it IC=0.5 V instead sets V(ref) - V(out) = 0.5 V.
    for (card, uic_start) in [("C1 out ref 1u", 3.0), ("C1 ref out 1u IC=.5", 0.5)] {
        let deck = format!(
            "* Driven reference\nVdrive in 0 4\nR1 in out 1k\nVref ref 0 1\n{card}\n.IC V(out)=2\n"
        );
        check_node_ic(&deck, "out", 2.0, 2.0, uic_start, 4.0);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn node_ic_sets_the_diode_junction_voltage_behind_series_resistance() {
    let deck = "* Reverse-biased diode\nI1 0 out 1m\nD1 out 0 DM\n\
        .model DM D(IS=1e-14 RS=500 CJO=1u M=0)\n.IC V(out)=-.3\n.TRAN 1u 10u UIC\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient output")
    };
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    // The 1 mA drive immediately drops 0.5 V across RS. The reverse-biased
    // junction starts at -0.3 V and charges at 1 mA / 1 µF = 1000 V/s.
    assert_eq!(result.time_points.first(), Some(&0.0));
    assert!((result.voltages[0][out] - 0.2).abs() < 1e-8);
    let ticks = [1, 2, 5, 10];
    let reference = ngspice(
        deck,
        "run\nlinearize v(out)",
        ticks.map(|i| format!("v(out)[{i}]")),
    );
    for (tick, sample) in ticks.into_iter().zip(reference) {
        let t = f64::from(tick) * 1e-6;
        let actual = transient_voltage(&result, out, t);
        let label = format!(".IC diode terminal voltage at {tick} µs");
        compare_startup(&label, actual, sample, 0.2 + 1000.0 * t, 1e-8);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn coarse_passive_uic_matches_fine_grid_charging_and_discharge() {
    for (device, charging) in [
        ("V1 in 0 1\nR1 in out 1k\nC1 out 0 1n", true),
        ("V1 in 0 1\nL1 in out 1m\nR1 out 0 1k", true),
        ("R1 out 0 1k\nC1 0 out 1n IC=-1", false),
        ("R1 out 0 1k\nL1 out 0 1m IC=-1m", false),
    ] {
        let deck = format!("* Single-pole startup\n{device}\n");
        let mut session =
            SimulationSession::from_netlist(&format!("{deck}.tran 1u 10u UIC\n")).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let ticks = [1, 2, 5, 10];
        let reference = ngspice(
            &deck,
            "tran 1u 10u 0 1n UIC\nlinearize v(out)",
            ticks.map(|i| format!("v(out)[{i}]")),
        );
        for (tick, sample) in ticks.into_iter().zip(reference) {
            let actual = transient_voltage(&result, out, f64::from(tick) / 1e6);
            let decay = (-f64::from(tick)).exp();
            compare_startup(
                &format!("{} at {tick} µs", device.replace('\n', ", ")),
                actual,
                sample,
                if charging { 1. - decay } else { decay },
                1e-6,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn coupled_rlc_uic_matches_fine_grid_voltage_and_current_at_stop() {
    use std::ops::ControlFlow::Continue;

    let deck = "* Underdamped RLC\nVin in 0 1\nR1 in mid 200\nL1 mid out 1m\nC1 out 0 1n\n";
    let session = SimulationSession::from_netlist(&format!("{deck}.tran 1u 12u UIC\n")).unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut endpoint = None;
    let status = session
        .visit_transient(request, |sample| {
            endpoint = Some((
                sample.time,
                sample.voltages[out],
                sample.branch_currents["l1"],
            ));
            Ok(Continue(()))
        })
        .unwrap();
    assert_eq!(status, Continue(()));
    let (time, voltage, current) = endpoint.unwrap();
    assert_eq!(time, 12e-6);

    // Read the last accepted point directly in both simulators. Positive
    // inductor current flows from mid to out. It has reversed by 12 µs.
    let [stop, v_ref, i_ref] = ngspice(
        deck,
        "tran 1n 12u 0 0.2n UIC\nlet last = length(time) - 1",
        ["time[last]", "v(out)[last]", "i(L1)[last]"],
    );
    assert!((stop - time).abs() <= 1e-18);
    compare("RLC UIC V(out) at 12 µs", voltage, v_ref, 3e-6, 0.);
    compare("RLC UIC I(L1) at 12 µs", current, i_ref, 3e-9, 0.);
}

#[test]
#[ignore = "requires ngspice"]
fn coupled_windings_resolve_the_fast_mode_before_the_first_requested_interval() {
    use std::ops::ControlFlow::Continue;

    for k in [0.99, -0.99] {
        for (load, stop) in [("R2 s 0 1k", "20n"), ("V2 s 0 0", "40n")] {
            let deck = format!(
                "* Coupled windings\nV1 in 0 1\nR1 in p 1k\nL1 p 0 1m\n\
                 {load}\nL2 s 0 1m\nK1 L1 L2 {k}\n"
            );
            // End exactly at the old first step to avoid interpolation.
            // The independent simulator takes at least 10,000 intervals.
            let reference = ngspice(
                &deck,
                &format!("tran 2p {stop} 0 2p UIC\nlet last = length(time) - 1"),
                [
                    "time[last]",
                    "v(p)[last]",
                    "v(s)[last]",
                    "i(L1)[last]",
                    "i(L2)[last]",
                ],
            );
            let session = SimulationSession::from_netlist_strict(
                &format!("{deck}.tran {stop} {stop} UIC\n"),
                "windings.cir",
            )
            .unwrap();
            let [p, s] = ["p", "s"].map(|node| session.circuit().get_node_index(node).unwrap() - 1);
            let mut endpoint = None;
            let status = session
                .visit_transient(
                    AnalysisRequest::infer_from_specs(session.analyses()),
                    |sample| {
                        endpoint = Some([
                            sample.time,
                            sample.voltages[p],
                            sample.voltages[s],
                            sample.branch_currents["l1"],
                            sample.branch_currents["l2"],
                        ]);
                        Ok(Continue(()))
                    },
                )
                .unwrap();
            assert_eq!(status, Continue(()));
            let sample = endpoint.unwrap();
            assert!((sample[0] - reference[0]).abs() <= 1e-20);
            for (i, probe) in ["V(p)", "V(s)", "I(L1)", "I(L2)"].iter().enumerate() {
                compare(
                    &format!("K={k} {load} {probe} at {stop} s"),
                    sample[i + 1],
                    reference[i + 1],
                    if i < 2 { 5e-6 } else { 5e-9 },
                    0.,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn damped_sine_resolves_the_envelope_before_the_first_cycle() {
    // The 1 µs decay is much shorter than either the 1 ms period or
    // SPICECraft's initial 10 µs step. Give ngspice 1 ns as its maximum.
    for (drive, delay, mode) in [
        ("I1 0 out SIN(0 1m 1k 0 1Meg 90)", 0, "UIC"),
        ("V1 in 0 SIN(0 1 1k 10u 1Meg 90)\nR1 in out 1k", 10, ""),
    ] {
        let deck = format!("* Damped sine\n{drive}\nC1 out 0 1n\n");
        let stop = delay + 10;
        let mut session =
            SimulationSession::from_netlist(&format!("{deck}.tran 10u {stop}u {mode}\n")).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let ticks = [1, 2, 5, 10].map(|i| delay + i);
        let reference = ngspice(
            &deck,
            &format!("tran 1u {stop}u 0 1n {mode}\nlinearize v(out)"),
            ticks.map(|i| format!("v(out)[{i}]")),
        );
        for (tick, sample) in ticks.into_iter().zip(reference) {
            let actual = transient_voltage(&result, out, f64::from(tick) / 1e6);
            compare(
                &format!("damped sine TD={delay} µs at {tick} µs"),
                actual,
                sample,
                1e-5,
                0.,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn delayed_sine_startup_preserves_phase_until_oscillation() {
    let deck = "* Delayed sine\nV1 out 0 DC 4 SIN(2 3 1k 100u 1k 30)\nR1 out 0 1k\n\
        .TRAN 1u 1.1m 0 100n\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient output")
    };
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    // Linear interpolation across the change of slope can bias the sample
    // at exactly 100 µs. Check the breakpoint itself against the formula.
    assert!((transient_voltage(&result, out, 100e-6) - 3.5).abs() < 1e-10);
    let ticks = [0, 50, 99, 101, 150, 200, 350, 600, 850, 1100];
    let reference = ngspice(
        deck,
        "run\nlinearize v(out)",
        ticks.map(|i| format!("v(out)[{i}]")),
    );
    for (tick, sample) in ticks.into_iter().zip(reference) {
        let t = (f64::from(tick) * 1e-6).min(1.1e-3);
        let actual = transient_voltage(&result, out, t);
        let x = (t - 100e-6).max(0.0) * 1e3;
        let phase = std::f64::consts::TAU * x + std::f64::consts::FRAC_PI_6;
        let exact = 2.0 + 3.0 * (-x).exp() * phase.sin();
        compare_startup(
            &format!("delayed sine at {tick} µs"),
            actual,
            sample,
            exact,
            1e-6,
        );
    }
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected operating point")
    };
    let [dc] = ngspice(deck, "op", ["v(out)"]);
    compare_startup("delayed sine .OP", voltages[out], dc, 4.0, 1e-8);
}

fn check_junction_startup(circuit: &str, equilibrium: f64, charging: impl Fn(f64) -> f64) {
    let ticks = [5, 10, 25, 50, 100, 200, 300];
    for uic in [false, true] {
        let mode = if uic { " UIC" } else { "" };
        let deck = format!("* Junction charge\n{circuit}\n.TEMP 27\n.TRAN 10n 3u 0 1n{mode}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        assert_eq!(result.time_points.last(), Some(&3e-6));
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let reference = ngspice(
            &deck,
            "run\nlinearize v(out)",
            ticks.map(|i| format!("v(out)[{i}]")),
        );
        for (tick, sample) in ticks.into_iter().zip(reference) {
            let t = (f64::from(tick) * 10e-9).min(3e-6);
            let exact = if uic { charging(t / 1e-6) } else { equilibrium };
            let actual = transient_voltage(&result, out, t);
            let label = format!(
                "{} .TRAN{mode} v(out) at {t} s",
                circuit.lines().next().unwrap()
            );
            compare_startup(&label, actual, sample, exact, 2e-6);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn diode_diffusion_charge_startup() {
    // With Q = TT × Ij and x = t / TT, Ij + dIj/dx = 1 mA.
    // RS always carries the full 1 mA, including the charging current.
    check_junction_startup(
        "D1 out 0 DM\nI1 0 out 1m\n.model DM D(IS=1u RS=100 TT=1u TNOM=27)",
        0.1 + VT_27C * 1001_f64.ln(),
        |x| 0.1 + VT_27C * (-1000.0 * (-x).exp_m1()).ln_1p(),
    );
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_emitter_junction_startup() {
    // MJE=0 makes CJE constant. The base follows the 1 µs RC response.
    check_junction_startup(
        "Q1 supply out 0 QM\nVcc supply 0 2\nVbias in 0 -0.1\nR1 in out 100k\n\
         .model QM NPN(IS=1e-16 CJE=10p MJE=0)",
        -0.1,
        |x| 0.1 * (-x).exp_m1(),
    );
}

#[test]
#[ignore = "requires ngspice"]
fn jfet_gate_junction_startup() {
    // Let u = sqrt(1 - Vgs/PB) and x = t/(R CGS). For C(V) = CGS/u
    // we have 2 du/dx = u_inf² - u² with u(0) = 1.
    let u_inf = (1.0_f64 + 0.1 / 0.8).sqrt();
    check_junction_startup(
        "J1 supply out 0 JM\nVdd supply 0 2\nVbias in 0 -0.1\nR1 in out 100k\n\
         .model JM NJF(IS=1e-16 CGS=10p PB=.8)",
        -0.1,
        |x| {
            let u = u_inf * (u_inf * x / 2.0 + u_inf.recip().atanh()).tanh();
            0.8 * (1.0 - u * u)
        },
    );
}

fn check_uic_charge_sharing(device: &str, circuit: &str, voltage: impl Fn(f64) -> f64) {
    let deck = format!("* {device} charge sharing\n{circuit}\n.TRAN 1n 2u 0 1n UIC\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient output")
    };
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    assert_eq!(result.time_points[0], 0.0);
    assert_eq!(result.time_points.last(), Some(&2e-6));
    let start = result.voltages[0][out];
    assert!(
        (start - voltage(0.0)).abs() < 1e-9,
        "{device} initial voltage {start:e}, expected {:e}",
        voltage(0.0)
    );
    // ngspice starts at a positive time. At the instantaneous voltage step
    // its usual tight reference tolerances can exhaust the minimum timestep.
    let ticks = [1, 10, 50, 100, 200, 500, 1000, 1500, 2000];
    let reference = ngspice(
        &deck,
        "option reltol=1e-4 gmin=1e-18\nrun\nlinearize v(out)",
        ticks.map(|i| format!("v(out)[{i}]")),
    );
    for (ns, sample) in ticks.into_iter().zip(reference) {
        let t = f64::from(ns) / 1e9;
        let actual = transient_voltage(&result, out, t);
        let label = format!("{device} shared charge V(out) at {ns} ns");
        compare_startup(&label, actual, sample, voltage(t), 1e-7);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn mos_uic_charge_sharing_between_body_and_gate() {
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        // Two equal 10 pF capacitors share the gate step. The 1 MΩ drain
        // resistor then sees their sum, giving a 20 µs time constant.
        let circuit = format!(
            "Vg g 0 {}\nI1 0 out {sign}u\nR1 out 0 1meg\nM1 out g 0 0 MM W=10u L=1u\n\
             .MODEL MM {kind}(LEVEL=1 VTO={} CBD=10p CGDO=1u MJ=0 IS=0)",
            sign * 0.4,
            sign * 0.7
        );
        check_uic_charge_sharing(kind, &circuit, |t| sign * (1.0 - 0.8 * (-t / 20e-6).exp()));
    }
}

#[test]
#[ignore = "requires ngspice"]
fn uic_charge_sharing_between_graded_junctions() {
    for (device, n, p, model) in [
        ("J1", "NJF", "PJF", "CGS=10p CGD=10p PB=.8"),
        (
            "Q1",
            "NPN",
            "PNP",
            "CJE=10p CJC=10p VJE=.8 VJC=.8 MJE=.5 MJC=.5",
        ),
    ] {
        for (kind, sign) in [(n, 1.0), (p, -1.0)] {
            let circuit = format!(
                "V1 in 0 {}\nI1 out 0 {sign}u\n{device} in out 0 MOD\n\
                 .MODEL MOD {kind}(IS=1e-24 {model})",
                sign * 0.4
            );
            check_uic_charge_sharing(kind, &circuit, |t| {
                // For u = sqrt(1 − Vout/PB), v = sqrt(1 − (Vout−Vin)/PB),
                // Q = 2 PB C (2 − u − v) and v² − u² = Vin/PB.
                // Solving with Q = −I t gives Vout(0+) = 0.1875 V for NJF and NPN.
                let sum = 2.0 + 1e-6 * t / (2.0 * 0.8 * 10e-12);
                let u = (sum - 0.4 / (0.8 * sum)) / 2.0;
                sign * 0.8 * (1.0 - u * u)
            });
        }
    }
}

// Compare at the same times, independent of each solver's adaptive grid.
// ngspice linearize samples the requested output grid, starting at zero.
fn transient_samples<const N: usize>(
    deck: &str,
    step: f64,
    stop: f64,
    ticks: [usize; N],
    tolerance: f64,
) -> [f64; N] {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Transient { result, .. } = session
        .run(AnalysisRequest::Transient {
            stop_time: stop,
            time_step: step,
        })
        .unwrap()
    else {
        panic!("expected transient output")
    };
    assert_eq!(result.time_points.last(), Some(&stop));
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let reference = ngspice(
        deck,
        &format!(
            "tran {step:e} {stop:e} 0 {:e} uic\nlinearize v(out)",
            step / 10.0
        ),
        ticks.map(|i| format!("v(out)[{i}]")),
    );
    std::array::from_fn(|i| {
        let t = ticks[i] as f64 * step;
        // For a sample at the stop time, 1000 × 1 ns can round one
        // representable value past 1 µs.
        assert!(t > 0.0 && t <= stop.next_up());
        let t = t.min(stop);
        let voltage = transient_voltage(&result, out, t);
        compare(
            &format!("v(out) at {t:.5e} s"),
            voltage,
            reference[i],
            tolerance,
            0.0,
        );
        voltage
    })
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_base_emitter_ramp() {
    check_bjt_ramp(
        "V1 in 0 PWL(0 0 100n -0.1 4u -0.1)\nR1 in out 100k\nQ1 0 out 0 QT",
        "NPN",
        "CJE=10p CJC=0",
        |ramp, high_pass| high_pass - ramp,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_base_collector_ramp() {
    check_bjt_ramp(
        "V1 c 0 PWL(0 0 100n 0.1 4u 0.1)\nR1 out 0 100k\nQ1 c out 0 QT",
        "NPN",
        "CJE=0 CJC=10p",
        |_, high_pass| high_pass,
    );
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_collector_ramp_shares_charge_between_junctions() {
    // The falling collector voltage couples through CJC / (CJC + CJE).
    check_bjt_ramp(
        "V1 c 0 PWL(0 0 100n -0.1 4u -0.1)\nR1 out 0 100k\nQ1 c out 0 QT",
        "PNP",
        "CJE=6p CJC=4p",
        |_, high_pass| -0.4 * high_pass,
    );
}

fn check_bjt_ramp(
    circuit: &str,
    kind: &str,
    capacitances: &str,
    expected: impl Fn(f64, f64) -> f64,
) {
    let deck = format!(
        "* Constant BJT junction capacitances\n{circuit}\n\
         .MODEL QT {kind}(IS=1e-15 BF=100 BR=1 {capacitances} MJE=0 MJC=0 TF=0 TR=0)\n"
    );
    let ticks = [20, 50, 100, 350, 1100, 3100];
    let step = 1e-9;
    let samples = transient_samples(&deck, step, 4e-6, ticks, 2e-6);
    // In the limit of negligible junction conduction, all three fixtures
    // have the same 100 kΩ × 10 pF time constant.
    let tau = 1e-6;
    let rise = 100e-9;
    let slope = 0.1 / rise;
    for (tick, actual) in ticks.into_iter().zip(samples) {
        let t = tick as f64 * step;
        let ramp = slope * t.min(rise);
        let high_pass =
            -slope * tau * (-t.min(rise) / tau).exp_m1() * (-(t - rise).max(0.0) / tau).exp();
        let ideal = expected(ramp, high_pass);
        assert!(
            (actual - ideal).abs() < 2e-6,
            "{tick} ns: {actual} vs {ideal}"
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_depletion_capacitance_at_nominal_temperature() {
    // Only one junction has capacitance. Give the other terminal a different
    // DC bias so using the wrong junction voltage would change the result.
    for (kind, sign, terminals, caps, grading, boundary) in [
        ("NPN", 1.0, "idle b 0", "CJE=10p CJC=0", "", 0.375),
        ("PNP", -1.0, "0 b idle", "CJE=0 CJC=10p", "", 0.375),
        (
            "NPN",
            1.0,
            "idle b 0",
            "CJE=10p CJC=0",
            "VJE=0.65 MJE=0.45 FC=0.4",
            0.26,
        ),
        (
            "PNP",
            -1.0,
            "0 b idle",
            "CJE=0 CJC=10p",
            "VJC=0.85 MJC=0.27 FC=0.3",
            0.255,
        ),
    ] {
        for v in [-0.6, 0.0, 0.1, boundary, 0.48] {
            let bias = sign * v;
            let deck = format!(
                "* Junction capacitance at 27 C\nVb b 0 DC {bias} AC 1\nVidle idle 0 DC {}\n\
                 Q1 {terminals} QT\n.MODEL QT {kind}(IS=1e-15 BF=100 BR=1 {caps} {grading} TF=0 TR=0)\n",
                sign * 0.1
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let ac = ACAnalysis::new(1e6, 1e6, 1).run(session.circuit()).unwrap();
            // With a 1 V drive and zero transit times, the imaginary input
            // admittance is ωC. Vb reports current into the source.
            let actual = -ac[0].branch_currents["vb"].im / ac[0].omega;
            let [reference] = ngspice(&deck, "ac lin 1 1meg 1meg", ["-imag(i(Vb))/(2*pi*1meg)"]);
            compare(
                &format!("{kind} junction capacitance (F) at Vb={bias} V, {caps} {grading}"),
                actual,
                reference,
                0.0,
                1e-8,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_transit_time_terminal_admittances() {
    // A unit base drive probes Cbe and Cbc separately. With no base-width
    // modulation, dQ/dV = transit time × dI_transport/dV on each junction.
    let forward = 2e-9 * 2e-14 / VT_27C * (0.65 / VT_27C).exp();
    let reverse = 5e-9 * 2e-14 / VT_27C * (0.60 / VT_27C).exp();
    for (kind, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        for (model, be, bc) in [
            ("", 0.0, 0.0),
            ("TF=2n", forward, 0.0),
            ("TR=5n", 0.0, reverse),
            ("TF=2n TR=5n", forward, reverse),
            (
                "TF=2n TR=5n CJE=3p CJC=4p MJE=0 MJC=0",
                forward + 3e-12,
                reverse + 4e-12,
            ),
        ] {
            let deck = format!(
                "* BJT transit capacitance\nVB b 0 DC 0 AC 1\nVE e 0 DC {}\nVC c 0 DC {}\n\
                 Q1 c b e 0 QM\n.MODEL QM {kind}(IS=2e-14 BF=5 BR=2 {model})\n",
                -sign * 0.65,
                -sign * 0.60
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let ac = ACAnalysis::new(1e6, 1e6, 1).run(session.circuit()).unwrap();
            let reference = ngspice(
                &deck,
                "ac lin 1 1meg 1meg",
                [
                    "imag(i(VE))/(2*pi*1meg)",
                    "imag(i(VC))/(2*pi*1meg)",
                    "-imag(i(VB))/(2*pi*1meg)",
                ],
            );
            let probes = [("ve", 1.0, be), ("vc", 1.0, bc), ("vb", -1.0, be + bc)];
            for ((branch, direction, exact), sample) in probes.into_iter().zip(reference) {
                let actual = direction * ac[0].branch_currents[branch].im / ac[0].omega;
                let label = format!("{kind} {model} capacitance at {branch} (F)");
                compare(&label, actual, sample, 1e-21, 1e-5);
                assert!(
                    (actual - exact).abs() <= (exact * 1e-7).max(1e-21),
                    "{label} measured {actual:e}, analytic {exact:e}"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_transit_time_discharge_after_base_current_ramp() {
    for (kind, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        // The terminal at ±1.2 V keeps one junction reverse biased. The
        // other stores Q = T × beta × Ib, with BF × TF = BR × TR = 10 ns.
        for (nodes, beta) in [("bias out 0", 5.0), ("0 out bias", 2.0)] {
            let deck = format!(
                "* BJT transit time\nVbias bias 0 {}\n\
                 I1 0 out PWL(0 {}u 10n {}u 40n {}u)\nQ1 {nodes} 0 QM\n\
                 .MODEL QM {kind}(IS=2e-14 BF=5 BR=2 TF=2n TR=5n)\n.TRAN 100p 40n 0 10p\n",
                sign * 1.2,
                sign * 200.0,
                sign * 50.0,
                sign * 50.0
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected transient output")
            };
            let out = session.circuit().get_node_index("out").unwrap() - 1;
            assert_eq!(result.time_points.last(), Some(&40e-9));
            let ticks = [0, 20, 50, 100, 120, 150, 200, 300, 400];
            let reference = ngspice(
                &deck,
                "run\nlinearize v(out)",
                ticks.map(|i| format!("v(out)[{i}]")),
            );
            for (tick, sample) in ticks.into_iter().zip(reference) {
                // In units x = t/(10 ns), the conductive base current
                // satisfies Ib + dIb/dx = Idrive over the ramp and plateau.
                let x = f64::from(tick) / 100.0;
                let ib = if x <= 1.0 {
                    200e-6 - 150e-6 * (x + (-x).exp_m1())
                } else {
                    50e-6 + 150e-6 * (1.0 - (-1.0_f64).exp()) * (1.0 - x).exp()
                };
                let exact = sign * VT_27C * (beta * ib / 2e-14).ln_1p();
                let actual = transient_voltage(&result, out, x * 10e-9);
                let label = format!("{kind} Q1 {nodes} base voltage at {} ns", x * 10.0);
                compare_startup(&label, actual, sample, exact, 2e-6);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_early_effect_loaded_operating_point() {
    for (kind, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        for pins in ["out b 0", "0 b out"] {
            for model in [
                "",
                "VAF=0 VAR=0",
                "VAF=35",
                "VAR=9",
                "VAF=35 VAR=9",
                "VAF=-35 VAR=-9",
            ] {
                let deck = format!(
                    "* Loaded BJT\nVB b 0 {}\nVS rail 0 {}\nRL rail out 1k\nQ1 {pins} 0 QM\n\
                     .MODEL QM {kind}(IS=2e-14 BF=5 BR=2 {model})\n.OP\n",
                    sign * 0.65,
                    sign * 4.0
                );
                let mut session = SimulationSession::from_netlist(&deck).unwrap();
                let RunOutput::OperatingPoint { voltages, .. } =
                    session.run(AnalysisRequest::Infer).unwrap()
                else {
                    panic!("expected operating point")
                };
                let [sample] = ngspice(&deck, "run", ["v(out)"]);
                let actual = real_node_value(session.circuit(), &voltages, "out").unwrap();
                compare(
                    &format!("{kind} Q1 {pins} {model} DC output (V)"),
                    actual,
                    sample,
                    25e-6,
                    0.0,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_early_effect_complex_terminal_matrix() {
    // Excite each terminal separately. In particular, driving the collector
    // changes forward charge at fixed Vbe. This appears in Im(I(VE)).
    for (kind, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        for (be, bc, vaf, var) in [
            (0.65, -1.2, 35, 9),
            (0.65, 0.60, 35, 9),
            (0.60, 0.65, -35, -9),
            (-0.60, 0.65, -20, -9),
        ] {
            for drive in ["vb", "vc", "ve"] {
                let deck = format!(
                    "* BJT terminal admittance\nVB b 0 DC 0 AC {}\nVC c 0 DC {} AC {}\n\
                     VE e 0 DC {} AC {}\nQ1 c b e 0 QM\n\
                     .MODEL QM {kind}(IS=2e-14 BF=5 BR=2 TF=2n TR=5n VAF={vaf} VAR={var})\n",
                    u8::from(drive == "vb"),
                    -sign * bc,
                    u8::from(drive == "vc"),
                    -sign * be,
                    u8::from(drive == "ve")
                );
                let session = SimulationSession::from_netlist(&deck).unwrap();
                let ac = ACAnalysis::new(10e6, 10e6, 1)
                    .run(session.circuit())
                    .unwrap();
                let branches = ["vb", "vc", "ve"];
                let probes: [String; 6] = std::array::from_fn(|i| {
                    format!("{}(i({}))", ["real", "imag"][i % 2], branches[i / 2])
                });
                let reference = ngspice(&deck, "ac lin 1 10meg 10meg", probes);
                for (name, &[re, im]) in branches.into_iter().zip(reference.as_chunks::<2>().0) {
                    let current = ac[0].branch_currents[name];
                    for (part, actual, sample) in
                        [("real", current.re, re), ("imag", current.im, im)]
                    {
                        let label =
                            format!("{kind} Vbe={be} Vbc={bc} {drive} drive, {part} I({name}) (A)");
                        compare(&label, actual, sample, 5e-12, 1.5e-5);
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_early_effect_collector_ramp_changes_base_charge() {
    for (kind, sign) in [("NPN", 1.0), ("PNP", -1.0)] {
        let low = sign * 1.2;
        let high = sign * 2.2;
        for vaf in [35, -35] {
            let deck = format!(
                "* Collector ramp\nVB b 0 {}\n\
                 VC c 0 PWL(0 {low} 5n {low} 15n {high} 25n {high} 35n {low} 45n {low})\n\
                 Q1 c b 0 0 QM\n.MODEL QM {kind}(IS=2e-14 BF=5 BR=2 TF=2n TR=5n VAF={vaf} VAR=9)\n\
                 F1 out 0 VB 1\nR1 out 0 1k\nC1 out 0 2p\n.TRAN 100p 45n 0 10p\n",
                sign * 0.65
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected transient output")
            };
            let out = session.circuit().get_node_index("out").unwrap() - 1;
            assert_eq!(result.time_points.last(), Some(&45e-9));
            let ns = [5, 6, 10, 15, 18, 24, 26, 30, 35, 38, 45];
            let reference = ngspice(
                &deck,
                "run\nlinearize v(out)",
                ns.map(|t| format!("v(out)[{}] - v(out)[0]", t * 10)),
            );
            // With fixed Vbe and negligible BC current the extra base
            // current is TF × IF × (dVc/dt) / VAF. F1 copies the base
            // current into a 1 kΩ readout with a 2 ns time constant.
            let forward = 2e-14 * (0.65 / VT_27C).exp_m1();
            let amplitude = 1e3 * 2e-9 * forward * sign * 1e8 / f64::from(vaf);
            for (tick, sample) in ns.into_iter().zip(reference) {
                let t = f64::from(tick);
                let step = |edge: f64| -(-(t - edge).max(0.0) / 2.0).exp_m1();
                let exact = amplitude * (step(5.0) - step(15.0) - step(25.0) + step(35.0));
                let actual = transient_voltage(&result, out, (t * 1e-9).min(45e-9))
                    - result.voltages[0][out];
                let label = format!("{kind} VAF={vaf} collector ramp readout change at {tick} ns");
                compare_startup(&label, actual, sample, exact, 2e-6);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_base_ramp_crosses_depletion_boundary() {
    let deck = "* NPN base-emitter depletion\n\
        V1 in 0 PWL(0 0 500n -0.6 1.5u -0.6 2.5u 0.45 7u 0.45)\n\
        R1 in out 1k\nQ1 0 out 0 QT\n\
        .MODEL QT NPN(IS=1e-18 BF=100 BR=1 CJE=1n CJC=0 VJE=0.65 MJE=0.45 FC=0.4 TF=0 TR=0)\n";
    let samples = transient_samples(
        deck,
        1e-9,
        7e-6,
        [250, 500, 1000, 1500, 2000, 2500, 3500, 4500, 6500],
        2e-6,
    );
    assert!(samples[3] < 0.0 && samples[6] < 0.26);
    check_depletion_tail(samples[7], samples[8], 0.65, 0.45, 0.4);
}

#[test]
#[ignore = "requires ngspice"]
fn bjt_collector_ramp_crosses_depletion_boundary() {
    let deck = "* PNP base-collector depletion\n\
        V1 c 0 PWL(0 0 500n 0.45 7u 0.45)\nR1 out 0 1k\nQ1 c out 0 QT\n\
        .MODEL QT PNP(IS=1e-18 BF=100 BR=1 CJE=0 CJC=1n VJC=0.85 MJC=0.27 FC=0.3 TF=0 TR=0)\n";
    let samples = transient_samples(
        deck,
        1e-9,
        7e-6,
        [100, 250, 500, 1000, 1250, 1500, 3500, 6500],
        2e-6,
    );
    // PNP forward bias is Vc - Vb. The collector stays at 0.45 V after the ramp.
    assert!(0.45 - samples[3] < 0.255);
    check_depletion_tail(0.45 - samples[5], 0.45 - samples[6], 0.85, 0.27, 0.3);
}

fn check_depletion_tail(start: f64, stop: f64, vj: f64, m: f64, fc: f64) {
    // Both sources hold 0.45 V and R*C0 = 1 µs. Above the boundary C is
    // linear in forward bias, so integrating R*C(V)/(0.45-V) gives the
    // elapsed time in closed form when the junction current is negligible.
    assert!(fc * vj < start && start < stop && stop < 0.45);
    let at_boundary = (1.0 - fc).powf(-m);
    let slope = m * at_boundary / (vj * (1.0 - fc));
    let at_final = at_boundary + slope * (0.45 - fc * vj);
    let elapsed_us = at_final * ((0.45 - start) / (0.45 - stop)).ln() - slope * (stop - start);
    assert!(
        (elapsed_us - 2.0).abs() < 1e-3,
        "expected 2 µs, got {elapsed_us} µs"
    );
}

#[test]
#[ignore = "requires ngspice"]
fn diode_storage_terminal_admittance() {
    for (temp, junction) in [
        (-40, "CJ0=10p VJ=.76 M=.38"),
        (50, "CJ=10p PB=.76 MJ=.38"),
        (125, "CJO=10p VJ=.76 M=.38"),
    ] {
        for bias in [-0.6, 0.17, 0.50, 0.75] {
            for rs in [0, 22] {
                let deck = format!(
                    "* Diode storage admittance\n.TEMP {temp}\nVdrive out 0 DC {bias} AC 1\n\
                     D1 out 0 DM\n.model DM D(IS=1e-14 N=1 TNOM=50 RS={rs} {junction} FC=.4 TT=12n)\n"
                );
                let session = SimulationSession::from_netlist(&deck).unwrap();
                let ac = ACAnalysis::new(1e6, 1e8, 3).run(session.circuit()).unwrap();
                // A unit terminal drive sees the series combination of RS
                // and the junction's conductance and charge derivative.
                let reference = ngspice(
                    &deck,
                    "ac dec 1 1meg 100meg",
                    [
                        "-real(i(Vdrive)[0])",
                        "-imag(i(Vdrive)[0])",
                        "-real(i(Vdrive)[1])",
                        "-imag(i(Vdrive)[1])",
                        "-real(i(Vdrive)[2])",
                        "-imag(i(Vdrive)[2])",
                    ],
                );
                assert_eq!(ac.len(), 3);
                for (point, [g, b]) in ac.iter().zip(reference.as_chunks::<2>().0) {
                    let y = -point.branch_currents["vdrive"];
                    for (part, actual, expected) in [("G", y.re, *g), ("B", y.im, *b)] {
                        compare(
                            &format!(
                                "D1 {part} (S) at {} Hz, {bias} V, {temp} °C, RS={rs}",
                                point.frequency
                            ),
                            actual,
                            expected,
                            2e-12,
                            2e-5,
                        );
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn diode_storage_after_drive_reversal() {
    for temp in [27, 85] {
        for transit in [0, 100] {
            let deck = format!(
                "* Diode reverse recovery\n.TEMP {temp}\n\
                 V1 in 0 PWL(0 0 200n 1.5 600n 1.5 700n -1 1.2u -1)\n\
                 R1 in out 100\nD1 out 0 DM\n\
                 .model DM D(IS=1e-14 TNOM=50 RS=22 CJO=500p VJ=.76 M=.38 FC=.4 TT={transit}n)\n"
            );
            let ns = [50, 100, 200, 400, 600, 650, 690, 700, 730, 800, 1050];
            let samples = transient_samples(&deck, 0.05e-9, 1.2e-6, ns.map(|t| 20 * t), 5e-6);
            // At 700 ns the supply has reached -1 V. With 100 ns transit
            // time, stored diffusion charge still keeps the terminal positive.
            if transit == 0 {
                assert!(samples[7] < -0.05);
            } else {
                assert!(samples[7] > 0.25);
            }
        }
    }
}

// At a settled plateau the resistor current flows through the conducting
// diode. Reverse leakage from an antiparallel diode is at most 10 fA.
fn check_clamp(drive: f64, resistance: f64, output: f64) {
    let current = (drive - output) / resistance;
    let expected = current.signum() * VT_27C * (current.abs() / 1e-14).ln_1p();
    assert!(
        (output - expected).abs() < 2e-6,
        "clamp: {output} vs {expected}"
    );
}

#[test]
#[ignore = "requires ngspice"]
fn pulsed_diode_rc_charges_clamps_and_discharges() {
    let deck = "* Diode clamp\nV1 in 0 PULSE(0 5 1u 1u 1u 50u 500u)\n\
        R1 in out 1k\nC1 out 0 10n\nD1 out 0 DM\n.model DM D(IS=1e-14 N=1)\n";
    let samples = transient_samples(
        deck,
        50e-9,
        90e-6,
        [30, 45, 60, 1020, 1100, 1300, 1700],
        10e-6,
    );
    // Before conduction the linear ramp response is S[t - τ(1 - exp(-t/τ))].
    let early = 5e6 * (0.5e-6 + 10e-6 * (-0.05_f64).exp_m1());
    assert!((samples[0] - early).abs() < 10e-6);
    check_clamp(5.0, 1e3, samples[3]);
    // Both late samples are below 0.2 V, two RC time constants apart.
    assert!((samples[6] - samples[5] * (-2.0_f64).exp()).abs() < 10e-6);
}

#[test]
#[ignore = "requires ngspice"]
fn stiff_antiparallel_clipper_reverses_bias() {
    let deck = "* Stiff clipper\nV1 in 0 PWL(0 0 200n 10 2u 10 2.4u -10 4u -10 4.4u 10 6u 10)\n\
        R1 in out 100\nC1 out 0 100p\nD1 out 0 DM\nD2 0 out DM\n.model DM D(IS=1e-14 N=1)\n";
    let samples = transient_samples(
        deck,
        1e-9,
        6e-6,
        [
            100, 500, 1900, 2200, 2210, 2250, 2500, 3900, 4200, 4210, 4250, 4500,
        ],
        10e-6,
    );
    check_clamp(10.0, 100.0, samples[2]);
    check_clamp(-10.0, 100.0, samples[7]);
    check_clamp(10.0, 100.0, samples[11]);
    // Opposite ramp directions give equal and opposite values at matching offsets.
    for i in 3..=5 {
        assert!((samples[i] + samples[i + 5]).abs() < 10e-6);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn coupled_windings_evaluate_the_full_coefficient_at_one_kilohertz() {
    let deck = "* Transformer\nV1 in 0 AC 1\nL1 in 0 1m\nL2 out 0 1m\nR1 out 0 1Meg\n\
        K1 L1 L2 {0.5 + 0.3}\n";
    let [re, im] = ngspice(deck, "ac lin 1 1k 1k", ["real(v(out))", "imag(v(out))"]);
    let prepared = spice_core::parser::parse_prepared_netlist(deck)
        .unwrap()
        .without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let circuit = session.circuit();
    let result = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
    let out = result[0].voltages[circuit.get_node_index("out").unwrap() - 1];
    compare("coupled winding real V", out.re, re, 2e-11, 0.);
    compare("coupled winding imaginary V", out.im, im, 2e-11, 0.);
}

#[test]
#[ignore = "requires ngspice"]
fn coupled_windings_match_both_rl_modes() {
    let deck = "* Coupled windings\nV1 in 0 DC 1\nR1 in p 10\nL1 p 0 1m\nL2 out 0 1m\n\
        K1 L1 L2 0.6\nR2 out 0 10\n";
    let ticks = [100, 400, 800, 1600, 3200, 4800];
    let values = transient_samples(deck, 100e-9, 500e-6, ticks, 5e-6);
    for (i, value) in ticks.into_iter().zip(values) {
        let t = i as f64 * 100e-9;
        // The sum and difference of currents settle with τ = (L ± M)/R.
        let expected = 0.5 * ((-t / 160e-6).exp() - (-t / 40e-6).exp());
        assert!(
            (value - expected).abs() < 5e-6,
            "t={t}: {value} vs {expected}"
        );
    }
}

const PZ: &str = "pz in 0 out 0 vol pz";
const BIASED_DIODE: &str = "* Biased diode\nV1 in 0 DC 0.9 AC 1m\nR1 in out 1k\n\
    C1 out 0 10n\nD1 out 0 DM\n.model DM D(IS=1e-14 N=1.15)\n";

fn voltage_roots(deck: &str) -> PZResult {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::PoleZero { result } = session
        .run(AnalysisRequest::PoleZero {
            input_source: Some("V1".into()),
            input_node: Some("in".into()),
            output_node: Some("out".into()),
        })
        .unwrap()
    else {
        panic!("expected pole-zero output")
    };
    result
}

fn inferred_roots(deck: &str) -> PZResult {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::PoleZero { result } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected pole-zero output from {deck}")
    };
    result
}

// Match each complex pole once, independent of solver ordering.
fn compare_poles(result: &PZResult, reference: &[[f64; 2]], relative: f64) {
    assert_eq!(result.pole_real.len(), reference.len());
    assert_eq!(result.pole_imag.len(), reference.len());
    let mut poles: Vec<_> = result.pole_real.iter().zip(&result.pole_imag).collect();
    for &[re, im] in reference {
        let nearest = poles
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (a.0 - re)
                    .hypot(a.1 - im)
                    .total_cmp(&(b.0 - re).hypot(b.1 - im))
            })
            .unwrap()
            .0;
        let (&x, &y) = poles.swap_remove(nearest);
        compare("pole real rad/s", x, re, 1e-6, relative);
        compare("pole imaginary rad/s", y, im, 1e-6, relative);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn grounded_rlc_conjugate_poles() {
    let deck = "* RLC low pass\nV1 in 0 DC 0 AC 1\nR1 in mid 100\nL1 mid out 10m\nC1 out 0 1u\n";
    let result = voltage_roots(deck);
    let [re1, im1, re2, im2] = ngspice(
        deck,
        PZ,
        [
            "real(pole(1))",
            "imag(pole(1))",
            "real(pole(2))",
            "imag(pole(2))",
        ],
    );
    compare_poles(&result, &[[re1, im1], [re2, im2]], 1e-7);
    assert!(result.zero_real.is_empty() && result.zero_imag.is_empty());
}

#[test]
#[ignore = "requires ngspice"]
fn grounded_rc_finite_zero_and_poles() {
    let deck =
        "* RC ladder\nV1 in 0 DC 1 AC 1\nR1 in out 1k\nC1 out 0 1u\nR2 out mid 1k\nC2 mid 0 1u\n";
    compare_ladder_roots(deck, PZ, &voltage_roots(deck));
}

fn compare_ladder_roots(deck: &str, analysis: &str, result: &PZResult) {
    let [re1, im1, re2, im2, zr, zi] = ngspice(
        deck,
        analysis,
        [
            "real(pole(1))",
            "imag(pole(1))",
            "real(pole(2))",
            "imag(pole(2))",
            "real(zero(1))",
            "imag(zero(1))",
        ],
    );
    compare_poles(result, &[[re1, im1], [re2, im2]], 1e-7);
    assert_eq!(result.zero_real.len(), 1);
    assert_eq!(result.zero_imag.len(), 1);
    compare("zero real rad/s", result.zero_real[0], zr, 1e-6, 1e-7);
    compare("zero imaginary rad/s", result.zero_imag[0], zi, 1e-6, 1e-7);
}

const SHUNTED_RC: &str = "* RC with input shunt\nR1 in out 1k\nR2 in 0 1k\nC1 out 0 1u\n";

fn check_rc_port(deck: &str, expected_pole: f64) {
    let result = inferred_roots(deck);
    let [re, im] = ngspice(deck, "run", ["real(pole(1))", "imag(pole(1))"]);
    assert!((re - expected_pole).abs() < 1e-6 && im.abs() < 1e-6);
    compare_poles(&result, &[[re, im]], 1e-7);
    assert!(result.zero_real.is_empty() && result.zero_imag.is_empty());
}

#[test]
#[ignore = "requires ngspice"]
fn pz_directive_across_existing_voltage_source() {
    check_rc_port(&format!("{RC}.PZ in 0 out 0 VOL PZ\n"), -1000.0);
}

#[test]
#[ignore = "requires ngspice"]
fn pz_directive_voltage_port_with_shunt() {
    check_rc_port(&format!("{SHUNTED_RC}.PZ in 0 out 0 VOL PZ\n"), -1000.0);
}

#[test]
#[ignore = "requires ngspice"]
fn pz_directive_current_port_with_shunt() {
    // For current drive the capacitor discharges through both 1 kΩ resistors.
    check_rc_port(&format!("{SHUNTED_RC}.PZ in 0 out 0 CUR PZ\n"), -500.0);
}

#[test]
#[ignore = "requires ngspice"]
fn pz_directive_differential_input_and_output() {
    let deck = "* Asymmetric differential RC network\n\
        R1 inp op 1k\nR2 op 0 1k\nC1 op 0 1u\nR3 inn on 2k\nR4 on 0 1k\nC2 on 0 2u\n\
        .PZ inp inn op on VOL PZ\n";
    compare_ladder_roots(deck, "run", &inferred_roots(deck));
}

#[test]
#[ignore = "requires ngspice"]
fn biased_diode_pole_and_weak_signal_harmonics() {
    let roots = voltage_roots(BIASED_DIODE);
    let [re, im] = ngspice(BIASED_DIODE, PZ, ["real(pole(1))", "imag(pole(1))"]);
    compare_poles(&roots, &[[re, im]], 1e-4);
    assert!(roots.zero_real.is_empty() && roots.zero_imag.is_empty());

    let mut session = SimulationSession::from_netlist(BIASED_DIODE).unwrap();
    let RunOutput::Distortion { results, .. } = session
        .run(AnalysisRequest::Distortion {
            start: 100.0,
            stop: 10_000.0,
            points: 3,
            reference_signal: "out".into(),
        })
        .unwrap()
    else {
        panic!("expected distortion output")
    };
    // ngspice needs a dedicated source amplitude for its single-tone analysis.
    let deck = BIASED_DIODE.replace("AC 1m", "AC 1m DISTOF1 1m");
    let reference = ngspice(
        &deck,
        "ac dec 1 100 10k\ndisto dec 1 100 10k",
        [
            "mag(ac1.out[0])",
            "mag(disto1.out[0])",
            "mag(disto2.out[0])",
            "mag(ac1.out[1])",
            "mag(disto1.out[1])",
            "mag(disto2.out[1])",
            "mag(ac1.out[2])",
            "mag(disto1.out[2])",
            "mag(disto2.out[2])",
        ],
    );
    assert_eq!(results.len(), 3);
    for (point, &[fundamental, second, third]) in results.iter().zip(reference.as_chunks::<3>().0) {
        let freq = point.frequency;
        compare(
            &format!("H2 V at {freq} Hz"),
            point.second_harmonic_amplitude,
            second,
            0.0,
            1e-4,
        );
        compare(
            &format!("H3 V at {freq} Hz"),
            point.third_harmonic_amplitude,
            third,
            0.0,
            1e-4,
        );
        compare(
            &format!("THD % at {freq} Hz"),
            point.total_distortion_percent,
            100.0 * second.hypot(third) / fundamental,
            0.0,
            1e-4,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn disto_directive_decade_uses_distof1_instead_of_ac() {
    compare_diode_disto("V1 in 0 DC 0.9 AC 8m 20 DISTOF1 1m 45", "DEC 1 100 10k");
}

#[test]
#[ignore = "requires ngspice"]
fn disto_directive_linear_current_input() {
    // LIN counts interior frequencies. This yields 100, 200 and 300 Hz.
    compare_diode_disto(
        "V1 in 0 DC 0.9\nI1 0 out DC 0 DISTOF1 1u 35",
        "LIN 1 100 300",
    );
}

#[test]
#[ignore = "requires ngspice"]
fn disto_directive_octave_with_quadrature_voltage_sources() {
    // A relative phase shift changes the peak amplitude of the combined drive.
    compare_diode_disto(
        "V1 upstream 0 DC 0.9 DISTOF1 1m 45\nV2 in upstream DC 0 DISTOF1 0.5m -45",
        "OCT 1 100 750",
    );
}

fn compare_diode_disto(sources: &str, sweep: &str) {
    let deck = format!(
        "* Single-tone diode distortion\n{sources}\nR1 in out 1k\nC1 out 0 10n\n\
         D1 out 0 DM\n.MODEL DM D(IS=1e-14 N=1.15)\n.DISTO {sweep}\n.PRINT DISTO V(out)\n"
    );
    compare_disto_peaks(&deck, sweep, 1e-4);
}

#[test]
#[ignore = "requires ngspice"]
fn disto_directive_jfet_channel_regions() {
    for (model, terminals, rail) in [("NJF", "out gate 0", 10.0), ("PJF", "0 gate out", -0.5)] {
        let amplifier = jfet_amplifier(model, terminals, rail, "DISTOF1 1m");
        let deck = format!("{amplifier}.DISTO DEC 1 100 10k\n.PRINT DISTO V(out)\n");
        compare_disto_peaks(&deck, model, 1e-6);
    }
}

fn compare_disto_peaks(deck: &str, label: &str, relative: f64) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Distortion {
        results,
        reference_signal,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected distortion output from {deck}")
    };
    assert_eq!(reference_signal, "out");
    let probes: [String; 9] = std::array::from_fn(|i| {
        let index = i / 3;
        match i % 3 {
            0 => format!("real(disto1.frequency[{index}])"),
            1 => format!("mag(disto1.out[{index}])"),
            _ => format!("mag(disto2.out[{index}])"),
        }
    });
    let reference = ngspice(deck, "run", probes);
    assert_eq!(results.len(), 3);
    for (point, &[frequency, second, third]) in results.iter().zip(reference.as_chunks::<3>().0) {
        compare(
            &format!("{label} frequency Hz"),
            point.frequency,
            frequency,
            0.0,
            1e-12,
        );
        compare(
            &format!("{label} H2 V at {frequency:.6} Hz"),
            point.second_harmonic_amplitude,
            second,
            0.0,
            relative,
        );
        compare(
            &format!("{label} H3 V at {frequency:.6} Hz"),
            point.third_harmonic_amplitude,
            third,
            0.0,
            relative,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn njf_common_source_bias_and_gain() {
    compare_jfet_amplifier("NJF", 1.0);
}

#[test]
#[ignore = "requires ngspice"]
fn pjf_common_source_bias_and_gain() {
    compare_jfet_amplifier("PJF", -1.0);
}

fn jfet_amplifier(model: &str, terminals: &str, rail: f64, drive: &str) -> String {
    // ngspice uses VTO=-2 for both depletion-mode polarities. Keep the
    // positive AC drive while reversing the DC supplies for the P-channel case.
    format!(
        "* Common-source JFET\nVdd rail 0 DC {rail}\nVg gate 0 DC {} {drive}\n\
         R1 rail out 1k\nC1 out 0 100n\nJ1 {terminals} MOD\n\
         .MODEL MOD {model}(LEVEL=1 BETA=200u VTO=-2 LAMBDA=0.02 IS=1e-14 NLEV=2)\n",
        -0.5 * rail.signum()
    )
}

fn compare_jfet_amplifier(model: &str, sign: f64) {
    for terminals in ["out gate 0", "0 gate out"] {
        for supply in [10.0, 0.5] {
            let rail = sign * supply;
            let deck = jfet_amplifier(model, terminals, rail, "AC 1");
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let circuit = session.circuit();
            let out = circuit.get_node_index("out").unwrap() - 1;
            let dc = DCAnalysis::new().run(circuit).unwrap();
            let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
            let voltage = ac[0].voltages[out];
            let current = ac[0].branch_currents["vdd"];
            let [bias, vr, vi, ir, ii] = ngspice(
                &deck,
                "op\nac lin 1 1k 1k",
                [
                    "op1.out",
                    "real(v(out))",
                    "imag(v(out))",
                    "real(i(Vdd))",
                    "imag(i(Vdd))",
                ],
            );
            let label = format!("{model} ({terminals}) Vdd={rail} V");
            compare(&format!("{label} DC V"), dc[out], bias, 1e-6, 0.0);
            for (quantity, actual, expected) in [
                ("real V", voltage.re, vr),
                ("imaginary V", voltage.im, vi),
                ("real supply A", current.re, ir),
                ("imaginary supply A", current.im, ii),
            ] {
                compare(
                    &format!("{label} AC {quantity}"),
                    actual,
                    expected,
                    0.0,
                    1e-6,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn jfet_depletion_capacitances() {
    for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
        for (temp, gate, instance, parameters) in [
            (27, 0.0, "", ""),
            (27, 0.60, "AREA=1.5", ""),
            (27, 0.32, "M=2", "PB=0.8 FC=0.4"),
            (27, 0.54, "AREA=1.5 M=2", "PB=0.8 FC=0.4"),
            (-40, -0.6, "AREA=1.5 M=2", "PB=0.8 FC=0.4"),
            (85, 0.54, "AREA=1.5 M=2", "PB=0.8 FC=0.4 TNOM=40"),
        ] {
            let deck = format!(
                "* JFET junctions\n.TEMP {temp}\nVg g 0 DC {} AC 1\nVd d 0 {}\nVs s 0 0\n\
                 J1 d g s JM {instance}\n.MODEL JM {model}(CGS=10p CGD=5p {parameters})\n",
                sign * gate,
                sign * 0.2,
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let ac = ACAnalysis::new(1e6, 1e6, 1).run(session.circuit()).unwrap();
            // Clamping both ends of the channel keeps its AC current real.
            // The imaginary branch currents measure the two junctions separately.
            let [gs, gd] = ngspice(
                &deck,
                "ac lin 1 1meg 1meg",
                ["imag(i(Vs))/(2*pi*1meg)", "imag(i(Vd))/(2*pi*1meg)"],
            );
            for (source, reference) in [("vs", gs), ("vd", gd)] {
                compare(
                    &format!(
                        "{model} gate to {source} (F) at Vg={} V, {temp} °C",
                        sign * gate
                    ),
                    ac[0].branch_currents[source].im / ac[0].omega,
                    reference,
                    0.0,
                    1e-7,
                );
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn jfet_depletion_feedback_in_common_source_amplifier() {
    for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
        for temp in [27, 85] {
            let deck = format!(
                "* Gate-drain feedback\n.TEMP {temp}\nVdd rail 0 {}\nVin in 0 DC {} AC 1\n\
                 Rg in gate 4.7k\nRd rail out 1k\nJ1 out gate 0 JM AREA=1.5 M=2\n\
                 .MODEL JM {model}(BETA=200u LAMBDA=0.02 CGS=10p CGD=5p PB=0.8 FC=0.4)\n",
                sign * 5.0,
                -sign * 0.5,
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let circuit = session.circuit();
            let ac = ACAnalysis::new(1e6, 1e6, 1).run(circuit).unwrap();
            let [gr, gi, dr, di] = ngspice(
                &deck,
                "ac lin 1 1meg 1meg",
                [
                    "real(v(gate))",
                    "imag(v(gate))",
                    "real(v(out))",
                    "imag(v(out))",
                ],
            );
            for (node, re, im) in [("gate", gr, gi), ("out", dr, di)] {
                let v = ac[0].voltages[circuit.get_node_index(node).unwrap() - 1];
                let label = format!("{model} feedback V({node}) at {temp} °C");
                compare(&format!("{label} real"), v.re, re, 0., 1e-6);
                compare(&format!("{label} imaginary"), v.im, im, 0., 1e-6);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn jfet_depletion_charge_redistribution() {
    for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
        for (temp, resistance) in [(27, "10g"), (85, "100k")] {
            // Drive the drain through a half sine. With the gate almost
            // floating, the two nonlinear junctions share the induced charge.
            let deck = format!(
                "* JFET gate charge\n.TEMP {temp}\nVd d 0 SIN(0 {} 500k)\nRg out 0 {resistance}\n\
                 J1 d out 0 JM AREA=1.5 M=2\n\
                 .MODEL JM {model}(IS=1e-19 CGS=10p CGD=5p PB=0.8 FC=0.4)\n",
                sign * 2.0,
            );
            let v = transient_samples(
                &deck,
                1e-9,
                1e-6,
                [50, 100, 250, 500, 750, 900, 950, 1000],
                5e-6,
            )
            .map(|v| sign * v);
            assert!(v[1] < 0.32 && v[3] > 0.32);
            if temp == 27 {
                // At 2 V drain bias the gate-source junction is above the
                // knee. Integrate its tangent, and the square-root law on
                // the reverse-biased gate-drain junction. Qgs + Qgd ≈ 0.
                let excess = v[3] - 0.32;
                let gs =
                    1.6 * (1.0 - 0.6_f64.sqrt()) + excess * (1.0 + excess / 1.92) / 0.6_f64.sqrt();
                let gd = 1.6 * (1.0 - (1.0 - (v[3] - 2.0) / 0.8).sqrt());
                assert!((30e-12 * gs + 15e-12 * gd).abs() < 0.5e-15);
                assert!(v[7].abs() < 5e-6);
            } else {
                // The 100 kΩ return drains charge throughout the cycle.
                assert!(v[4] < v[2] && v[7] < -0.05);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn njf_channel_and_load_noise() {
    compare_jfet_noise("NJF", 1.0);
}

#[test]
#[ignore = "requires ngspice"]
fn pjf_channel_and_load_noise() {
    compare_jfet_noise("PJF", -1.0);
}

fn compare_jfet_noise(model: &str, sign: f64) {
    let probes = [
        "onoise_j1_id",
        "onoise_r1_thermal",
        "onoise_spectrum",
        "inoise_spectrum",
    ];
    for terminals in ["out gate 0", "0 gate out"] {
        for supply in [10.0, 0.5] {
            let rail = sign * supply;
            let deck = jfet_amplifier(model, terminals, rail, "AC 1");
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let samples = NoiseAnalysis::new(100.0, 1e4, 1)
                .run_sweep_with_input(session.circuit(), "Vg", ACSweepMode::Decade)
                .unwrap();
            // Match the default 300 K noise temperature and request individual
            // source contributions at every frequency with ngspice's final 1.
            let names: [String; 12] =
                std::array::from_fn(|i| format!("{}[{}]", probes[i % 4], i / 4));
            let reference = ngspice(
                &deck,
                "set temp=26.85\nnoise v(out) Vg dec 1 100 10k 1\nsetplot noise1",
                names,
            );
            assert_eq!(samples.len(), 3);
            for (point, expected) in samples.iter().zip(reference.as_chunks::<4>().0) {
                assert_eq!(point.input_kind, NoiseInputKind::Voltage);
                assert_eq!(point.output.contributions.len(), 2);
                let thermal = |name: &str| {
                    let source = point
                        .output
                        .contributions
                        .iter()
                        .find(|item| item.source_name == name)
                        .unwrap();
                    assert_eq!(source.noise_type, NoiseType::Thermal);
                    source.value
                };
                let actual = [
                    thermal("J1"),
                    thermal("R1"),
                    point.output.total_noise,
                    point.input_noise.unwrap(),
                ];
                let freq = point.output.frequency;
                for ((quantity, value), &target) in probes.into_iter().zip(actual).zip(expected) {
                    compare(
                        &format!("{model} ({terminals}) Vdd={rail} V {quantity} at {freq} Hz"),
                        value,
                        target,
                        0.0,
                        1e-6,
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn jfet_gate_junction_bias_and_incremental_voltage() {
    // Ground both ends of the channel. The two gate junctions share the current.
    for (model, drive) in [("NJF", "200u"), ("PJF", "-200u")] {
        let deck = format!(
            "* JFET gate current\nIg 0 gate DC {drive} AC 1m\nJ1 0 gate 0 MOD\n\
             .MODEL MOD {model}(LEVEL=1 BETA=200u VTO=-2 LAMBDA=0.02 IS=2e-12)\n"
        );
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let circuit = session.circuit();
        let gate = circuit.get_node_index("gate").unwrap() - 1;
        let dc = DCAnalysis::new().run(circuit).unwrap();
        let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
        let [bias, response] = ngspice(&deck, "op\nac lin 1 1k 1k", ["op1.gate", "real(v(gate))"]);
        compare(&format!("{model} DC gate V"), dc[gate], bias, 2e-6, 0.0);
        assert!(ac[0].voltages[gate].im.abs() < 1e-12);
        compare(
            &format!("{model} AC gate V"),
            ac[0].voltages[gate].re,
            response,
            0.0,
            5e-6,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn jfet_temperature_bias_gate_currents_and_gain() {
    // Omitting XTI and explicitly setting XTI=3 give different gate currents
    // in ngspice 44.2. Exercise both pairs of channel temperature coefficients.
    for (case, parameters) in [
        ("defaults", ""),
        ("TCV/BEX", "TNOM=40 N=1.3 EG=1 XTI=3 TCV=1m BEX=-1.5"),
        (
            "VTOTC/BETATCE",
            "TNOM=20 N=1.4 EG=1.02 XTI=1.7 VTOTC=-0.7m BETATCE=-0.35",
        ),
    ] {
        for (model, sign) in [("NJF", 1.), ("PJF", -1.)] {
            for temp in [-40, 85, 125] {
                let deck = format!(
                    "* Level 1 JFET temperature\n.TEMP {temp}\n\
                     Vdd rail 0 DC {}\nVg gate 0 DC {} AC 1\n\
                     R1 rail out 1k\nC1 out 0 100n\nJ1 out gate 0 JM\n\
                     Vf f 0 DC {}\nJ2 0 f 0 JM\nVr r 0 DC {}\nJ3 0 r 0 JM\n\
                     .MODEL JM {model}(LEVEL=1 LAMBDA=0.02 {parameters})\n",
                    5. * sign,
                    -sign,
                    0.5 * sign,
                    -0.2 * sign,
                );
                let session = SimulationSession::from_netlist(&deck).unwrap();
                let circuit = session.circuit();
                assert_eq!(circuit.ambient_temperature_c(), Some(f64::from(temp)));
                let (dc, state) = DCAnalysis::new().operating_point_state(circuit).unwrap();
                let out = circuit.get_node_index("out").unwrap() - 1;
                let gain = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap()[0].voltages[out];
                // The cold reverse leakage is smaller than the numerical
                // shunts. Suppress ngspice's junction shunts and subtract
                // SPICECraft's node shunt from each measured supply current.
                let gate_current = |source: &str, node: &str| {
                    let voltage = real_node_value(circuit, &dc, node).unwrap();
                    -state.branch_currents[source] - 1e-12 * voltage
                };
                let [bias, forward, reverse, re, im] = ngspice(
                    &deck,
                    "option gmin=1e-30\nop\nac lin 1 1k 1k",
                    [
                        "op1.out",
                        "-op1.vf#branch",
                        "-op1.vr#branch",
                        "real(v(out))",
                        "imag(v(out))",
                    ],
                );
                let label = format!("{model} {case} at {temp} °C");
                compare(&format!("{label} output V"), dc[out], bias, 1e-6, 0.);
                for (name, value, reference) in [
                    ("forward", gate_current("vf", "f"), forward),
                    ("reverse", gate_current("vr", "r"), reverse),
                ] {
                    compare(
                        &format!("{label} {name} gate A"),
                        value,
                        reference,
                        0.,
                        1e-5,
                    );
                }
                compare(&format!("{label} real gain"), gain.re, re, 0., 1e-6);
                compare(&format!("{label} imaginary gain"), gain.im, im, 0., 1e-6);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn current_driven_mos_follower_bias() {
    // IS=0 disables the body current. The two ngspice junction shunts
    // then correspond to the drain and source node shunts in this deck.
    let deck = include_str!("common/mos_follower.cir");
    let session = SimulationSession::from_netlist(deck).unwrap();
    let circuit = session.circuit();
    let dc = DCAnalysis::new().run(circuit).unwrap();
    let [vd, vs] = ngspice(deck, "op", ["v(drain)", "v(source)"]);
    for (name, reference) in [("drain", vd), ("source", vs)] {
        let voltage = real_node_value(circuit, &dc, name).unwrap();
        compare(name, voltage, reference, 1e-9, 0.);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn nmos_level1_bias_and_gain() {
    check_mos1("NMOS", 1.0);
}

#[test]
#[ignore = "requires ngspice"]
fn pmos_level1_bias_and_gain() {
    check_mos1("PMOS", -1.0);
}

fn check_mos1(model: &str, sign: f64) {
    // Reverse the DC supplies and threshold for PMOS, retaining the same
    // positive 1 V AC test drive. Swap drain and source to exercise both
    // orientations of the channel in each polarity.
    for terminals in ["out gate 0", "0 gate out"] {
        let deck = |gate, body| {
            format!(
                "* Level 1 common source\nVdd rail 0 {}\nVg gate 0 DC {} AC {gate}\n\
                 Vb body 0 DC {} AC {body}\nR1 rail out 5k\nM1 {terminals} body MOD W=10u L=1u\n\
                 .MODEL MOD {model}(LEVEL=1 VTO={} KP=20u LAMBDA=0.02 GAMMA=0.4 PHI=0.6 TNOM=20)\n",
                5.0 * sign,
                2.0 * sign,
                -0.5 * sign,
                0.7 * sign
            )
        };
        let gate_drive = deck(1, 0);
        let ac_session = |input: &str| {
            SimulationSession::from_netlist(&format!("{input}.AC LIN 1 1 1\n")).unwrap()
        };
        let mut session = ac_session(&gate_drive);
        let RunOutput::ParameterSweep { result, .. } = session
            .run(AnalysisRequest::ParameterSweep {
                sweep: ParameterSweepKind::Temperature,
                start: -20.0,
                stop: 100.0,
                points: 4,
            })
            .unwrap()
        else {
            panic!("expected temperature sweep")
        };
        let reference = ngspice(
            &gate_drive,
            "dc temp -20 100 40",
            ["v(out)[0]", "v(out)[1]", "v(out)[2]", "v(out)[3]"],
        );
        let temperatures = [-20.0, 20.0, 60.0, 100.0];
        assert_eq!(result.step_values.len(), temperatures.len());
        assert_eq!(result.node_voltages.len(), reference.len());
        for (i, (row, expected)) in result.node_voltages.iter().zip(reference).enumerate() {
            let temperature = temperatures[i];
            assert!((result.step_values[i] - temperature).abs() < 1e-12);
            let actual = real_node_value(session.circuit(), row, "out").unwrap();
            // ngspice includes temperature-dependent leakage at the substrate junctions.
            let tolerance = if temperature == 100.0 { 5e-6 } else { 1e-6 };
            compare(
                &format!("{model} ({terminals}) output V at {temperature} °C"),
                actual,
                expected,
                tolerance,
                0.0,
            );
        }

        // Vary the substrate voltage with the gate and rail held fixed.
        let RunOutput::DcSweep { result, .. } = session
            .run(AnalysisRequest::DcSweep {
                source: "Vb".into(),
                start: 0.0,
                stop: -sign,
                points: 3,
            })
            .unwrap()
        else {
            panic!("expected substrate bias sweep")
        };
        let reference = ngspice(
            &gate_drive,
            &format!("dc Vb 0 {} {}", -sign, -0.5 * sign),
            ["v(out)[0]", "v(out)[1]", "v(out)[2]"],
        );
        assert_eq!(result.source_values, [0.0, -0.5 * sign, -sign]);
        assert_eq!(result.node_voltages.len(), reference.len());
        for (i, (row, expected)) in result.node_voltages.iter().zip(reference).enumerate() {
            let bias = result.source_values[i];
            let actual = real_node_value(session.circuit(), row, "out").unwrap();
            compare(
                &format!("{model} ({terminals}) output V at Vb = {bias} V"),
                actual,
                expected,
                1e-6,
                0.0,
            );
        }

        // Reuse the swept circuit for gate gain to check bias restoration.
        let body_drive = deck(0, 1);
        for (drive, input, mut session) in [
            ("gate", &gate_drive, session),
            ("body", &body_drive, ac_session(&body_drive)),
        ] {
            let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
                panic!("expected AC output")
            };
            let [gain] = ngspice(input, "ac lin 1 1 1", ["real(v(out))"]);
            let out = session.circuit().get_node_index("out").unwrap() - 1;
            assert_eq!(results.len(), 1);
            assert!(results[0].voltages[out].im.abs() < 1e-9);
            compare(
                &format!("{model} ({terminals}) {drive} gain at 1 Hz"),
                results[0].voltages[out].re,
                gain,
                0.0,
                1e-6,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn mos1_lateral_diffusion_and_instance_multiplier() {
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        // Leff = 2 µm and |Vgs| − |Vto| = 1 V. The first two devices
        // have β = 2 mA/V² and the third uses the same model with M = 1.
        let deck = format!(
            "* MOS1 channel scaling\nVg g 0 DC {} AC 1\nVlo lo 0 {}\nVhi hi 0 {}\n\
             R1 lo linear 1k\nR2 hi sat 1k\nR3 hi single 1k\n\
             M1 linear g 0 0 MOD W=16u L=2.5u M=2.5\n\
             M2 sat g 0 0 MOD W=16u L=2.5u M=2.5\n\
             M3 single g 0 0 MOD W=16u L=2.5u\n\
             .MODEL MOD {kind}(LEVEL=1 VTO={sign} KP=100u LD=.25u)\n",
            2.0 * sign,
            1.25 * sign,
            2.5 * sign
        );
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let circuit = session.circuit();
        let dc = DCAnalysis::new().run(circuit).unwrap();
        let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
        let reference = ngspice(
            &deck,
            "op\nac lin 1 1k 1k",
            [
                "op1.linear",
                "real(v(linear))",
                "op1.sat",
                "real(v(sat))",
                "op1.single",
                "real(v(single))",
            ],
        );
        let expected = [
            ("linear", 0.5, -0.5),
            ("sat", 1.5, -2.0),
            ("single", 2.1, -0.8),
        ];
        for ((node, bias, gain), &[v, g]) in expected.into_iter().zip(reference.as_chunks::<2>().0)
        {
            let out = circuit.get_node_index(node).unwrap() - 1;
            let actual_gain = ac[0].voltages[out].re;
            compare(&format!("{kind} {node} DC V"), dc[out], v, 1e-8, 0.0);
            compare(&format!("{kind} {node} gain"), actual_gain, g, 0.0, 1e-8);
            assert!((dc[out] - sign * bias).abs() < 1e-8);
            assert!((actual_gain - gain).abs() < gain.abs() * 1e-8);
        }
    }
}

const MOS_OVERLAP: &str = "LEVEL=1 KP=100u CGSO=1u CGDO=0.5u CGBO=3u";

#[test]
#[ignore = "requires ngspice"]
fn mos_overlap_terminal_currents() {
    const BRANCHES: [&str; 4] = ["vs", "vd", "vb", "vg"];
    // Clamp each terminal independently. Reversing the DC drain and source
    // biases must leave overlap attached to the same physical terminals.
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        for (geometry, ld, vs, vd, pf) in [
            ("W=20u L=2u", "", 0.0, 0.1, [20.0, 10.0, 6.0, -36.0]),
            ("W=8u L=4u", "", 0.1, 0.0, [8.0, 4.0, 12.0, -24.0]),
            // Cgb = M × CGBO × (L − 2 LD) = 15 pF.
            (
                "W=16u L=2.5u M=2.5",
                "LD=.25u",
                0.0,
                0.1,
                [40.0, 20.0, 15.0, -75.0],
            ),
        ] {
            let deck = format!(
                "* MOS1 overlap in cutoff\nVg g 0 DC 0 AC 1\nVs s 0 DC {}\nVd d 0 DC {}\n\
                 Vb b 0 DC {}\nM1 d g s b MOD {geometry}\n\
                 .MODEL MOD {kind}(VTO={sign} {MOS_OVERLAP} {ld})\n.AC DEC 1 1k 1meg\n",
                sign * vs,
                sign * vd,
                -sign * 0.1
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
                panic!("expected AC output")
            };
            assert_eq!(results.len(), 4);
            let probes: [String; 16] =
                std::array::from_fn(|i| format!("imag(i({})[{}])", BRANCHES[i % 4], i / 4));
            let reference = ngspice(&deck, "run", probes);
            for (point, samples) in results.iter().zip(reference.as_chunks::<4>().0) {
                for ((branch, c), &sample) in BRANCHES.into_iter().zip(pf).zip(samples) {
                    let actual = point.branch_currents[branch].im;
                    let label =
                        format!("{kind} {geometry} Im I({branch}) at {} Hz", point.frequency);
                    compare(&label, actual, sample, 0.0, 1e-8);
                    let exact = point.omega * c * 1e-12;
                    assert!((actual - exact).abs() <= exact.abs() * 1e-8, "{label}");
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn mos_overlap_gate_response_to_drain_ramp() {
    // Cgd dVd/dt drives the gate for 100 ns. Each time constant is
    // 10 kΩ times the sum of all three overlap capacitances.
    check_mos_overlap_ramp("W=20u L=2u", "", 20e-6, 360.0);
    check_mos_overlap_ramp("W=16u L=2.5u M=2.5", "LD=.25u", 40e-6, 750.0);
}

fn check_mos_overlap_ramp(geometry: &str, ld: &str, drive: f64, tau_ns: f64) {
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        let drain = sign * 0.2;
        let deck = format!(
            "* MOS1 overlap charge transfer\nVd d 0 PWL(0 0 100n {drain} 1u {drain})\n\
             Rg out 0 10k\nM1 d out 0 0 MOD {geometry}\n\
             .MODEL MOD {kind}(VTO={sign} {MOS_OVERLAP} {ld})\n.TRAN 1n 1u 0 100p\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        assert_eq!(result.time_points.last(), Some(&1e-6));
        let ticks = [25, 50, 100, 150, 300, 500, 750, 1000];
        let reference = ngspice(
            &deck,
            "run\nlinearize v(out)",
            ticks.map(|i| format!("v(out)[{i}]")),
        );
        for (tick, sample) in ticks.into_iter().zip(reference) {
            let ns = f64::from(tick);
            let ramp = -sign * drive * 1e4 * (-ns.min(100.0) / tau_ns).exp_m1();
            let exact = ramp * (-(ns - 100.0).max(0.0) / tau_ns).exp();
            let actual = transient_voltage(&result, out, ns / 1e9);
            let label = format!("{kind} {geometry} gate voltage at {tick} ns");
            compare_startup(&label, actual, sample, exact, 1e-7);
        }
    }
}

const MOS_BODY_GEOMETRY: &str = "AD=100p AS=80p PD=50u PS=30u";

#[test]
#[ignore = "requires ngspice"]
fn mos_body_depletion_terminal_currents() {
    check_mos_body_currents("", "CBD=9p CBS=4p", 22.5e-12, 10e-12);
    check_mos_body_currents(
        MOS_BODY_GEOMETRY,
        "CJ=.1 CJSW=100n MJSW=.75",
        37.5e-12,
        27.5e-12,
    );
}

fn check_mos_body_currents(geometry: &str, params: &str, drain: f64, source: f64) {
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        for temp in [-40, 35, 100] {
            // Both junctions at zero bias, two reverse biases in either
            // channel orientation, then each junction beyond FC × PB.
            for (d, s) in [
                (0.0, 0.0),
                (0.6, 0.25),
                (0.1, 0.45),
                (-0.29, 0.15),
                (0.15, -0.29),
            ] {
                let vd = sign * d;
                let vs = sign * s;
                let deck = format!(
                    "* MOS1 body junctions\n.TEMP {temp}\nVd d 0 {vd}\nVs s 0 {vs}\nVb b 0 DC 0 AC 1\n\
                     M1 d 0 s b MOD W=12u L=2u M=2.5 {geometry}\n.MODEL MOD {kind}(LEVEL=1 VTO={sign} \
                     KP=100u {params} PB=.8 MJ=.37 FC=.25 TNOM=35)\n"
                );
                let session = SimulationSession::from_netlist(&deck).unwrap();
                let ac = ACAnalysis::new(1e6, 1e6, 1).run(session.circuit()).unwrap();
                // The voltage sources clamp both diffusions. Only the
                // quadrature currents measure charge independent of leakage.
                let reference = ngspice(
                    &deck,
                    "ac lin 1 1meg 1meg",
                    ["imag(i(Vd))", "imag(i(Vs))", "imag(i(Vb))"],
                );
                let probes = [("vd", drain), ("vs", source), ("vb", -(drain + source))];
                for ((branch, c0), sample) in probes.into_iter().zip(reference) {
                    let label =
                        format!("{kind} {params} Vd={vd} Vs={vs} at {temp} °C Im I({branch})");
                    let actual = ac[0].branch_currents[branch].im;
                    compare(&label, actual, sample, 0.0, 1e-7);
                    if temp == 35 && d == 0.0 && s == 0.0 {
                        assert!((actual / ac[0].omega - c0).abs() < 1e-20, "{label}");
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn mos_body_geometry_and_override_precedence() {
    use std::f64::consts::SQRT_2;

    // At zero bias CJ contributes 10 and 8 pF. CJSW independently
    // contributes 5 and 3 pF. M multiplies both terms, even with CBD/CBS.
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        for (params, bias, drain, source) in [
            ("", 0.0, 37.5, 27.5),
            ("CBD=0", 0.0, 12.5, 27.5),
            ("CBS=0", 0.0, 37.5, 7.5),
            ("CBD=20p CBS=6p", 0.0, 62.5, 22.5),
            // At one PB of reverse bias, default grading divides each
            // contribution by sqrt(2). Overriding MJ leaves MJSW at .5.
            ("", 0.8, 37.5 / SQRT_2, 27.5 / SQRT_2),
            ("MJ=0", 0.8, 25.0 + 12.5 / SQRT_2, 20.0 + 7.5 / SQRT_2),
        ] {
            let v = sign * bias;
            let deck = format!(
                "* MOS1 diffusion dimensions\nVd d 0 {v}\nVs s 0 {v}\nVb b 0 DC 0 AC 1\n\
                 M1 d 0 s b MOD W=12u L=2u M=2.5 {MOS_BODY_GEOMETRY}\n\
                 .MODEL MOD {kind}(LEVEL=1 VTO={sign} KP=100u CJ=.1 CJSW=100n {params})\n"
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let ac = ACAnalysis::new(1e6, 1e6, 1).run(session.circuit()).unwrap();
            let reference = ngspice(
                &deck,
                "ac lin 1 1meg 1meg",
                ["imag(i(Vd))/(2*pi*1meg)", "imag(i(Vs))/(2*pi*1meg)"],
            );
            for ((branch, pf), sample) in [("vd", drain), ("vs", source)].into_iter().zip(reference)
            {
                let label = format!("{kind} {params} V={v} junction capacitance at {branch} (F)");
                let actual = ac[0].branch_currents[branch].im / ac[0].omega;
                compare(&label, actual, sample, 0.0, 1e-7);
                assert!((actual - pf * 1e-12).abs() < 1e-20, "{label}");
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn mos_body_depletion_charge_and_discharge() {
    check_mos_body_charge("", "CBD=8p CBS=4p PB=.8 MJ=.5", |x| x + x * x / 3.2);
    // Equal bottom and sidewall capacitances at zero bias. Only the
    // sidewall is graded. Solving for u = sqrt(1 + |V|/PB) gives
    // (u + 1)² = 4 + 2x/PB where x is charge divided by their sum.
    check_mos_body_charge(
        "AD=80p AS=40p PD=40u PS=20u",
        "CJ=.05 CJSW=100n PB=.8 MJ=0 MJSW=.5",
        |x| 0.8 * (((4.0 + 2.0 * x / 0.8).sqrt() - 1.0).powi(2) - 1.0),
    );
}

fn check_mos_body_charge(geometry: &str, params: &str, voltage: impl Fn(f64) -> f64) {
    // Integrated PWL current at 100 ns intervals in units of Ipeak × 100 ns.
    const AREAS: [f64; 7] = [0.5, 1.5, 2.5, 3.0, 2.5, 1.5, 1.0];
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        let drive = |i: f64| {
            format!(
                "PWL(0 0 100n {i}u 300n {i}u 500n {}u 600n {}u 700n 0)",
                -i, -i
            )
        };
        let deck = format!(
            "* MOS1 body charge\nId 0 d {}\nIs 0 s {}\nM1 d 0 s 0 MOD W=12u L=2u M=2.5 {geometry}\n\
             .MODEL MOD {kind}(LEVEL=1 VTO={sign} KP=100u {params})\n\
             .TRAN 1n 700n 0 100p UIC\n",
            drive(sign * 50.0),
            drive(sign * 15.0)
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient output")
        };
        assert_eq!(result.time_points.last(), Some(&700e-9));
        let probes: [String; 14] =
            std::array::from_fn(|i| format!("v({})[{}]", ["d", "s"][i % 2], (i / 2 + 1) * 100));
        let reference = ngspice(&deck, "run\nlinearize v(d) v(s)", probes);
        for (i, (area, samples)) in AREAS
            .into_iter()
            .zip(reference.as_chunks::<2>().0)
            .enumerate()
        {
            let ns = 100 * (i + 1);
            for ((terminal, scale), &sample) in [("d", 0.25), ("s", 0.15)].into_iter().zip(samples)
            {
                // Both junctions stay reverse biased. Each circuit has
                // C0 = 20 pF at the drain and 10 pF at the source after M.
                let exact = sign * voltage(area * scale);
                let out = session.circuit().get_node_index(terminal).unwrap() - 1;
                let actual = transient_voltage(&result, out, ns as f64 / 1e9);
                let label = format!("{kind} {params} V({terminal}) at {ns} ns");
                compare_startup(&label, actual, sample, exact, 5e-7);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn finite_pulse_gate_ramp_integrates_drain_current() {
    for (kind, sign) in [("NMOS", 1), ("PMOS", -1)] {
        for (delay, stop) in [("0", "1u"), ("1u", "2u")] {
            let deck = format!(
                "* MOS gate ramp\nVG g 0 PULSE(0 {} {delay} 1u 1u 2u 10u)\n\
                 C1 d 0 100p\nM1 d g 0 0 m W=10u L=1u\n\
                 .model m {kind}(LEVEL=1 KP=100u VTO={sign} LAMBDA=0 IS=0)\n\
                 .IC V(d)={}\n",
                2 * sign,
                5 * sign
            );
            // Let SPICECraft start with a full ramp interval. Force ngspice
            // to take at least 1,000 steps through that same transition.
            let [actual] = measure_sweep(
                &format!("{deck}.TRAN 1u {stop}\n"),
                AnalysisKind::Tran,
                [&format!("FIND V(d) AT={stop}")],
            );
            let [reference] = ngspice(
                &deck,
                &format!("tran 1n {stop} 0 1n"),
                ["v(d)[length(v(d))-1]"],
            );
            compare(
                &format!("{kind} drain after {delay} delay"),
                actual,
                reference,
                20e-6,
                0.,
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn scalar_voltage_branch_matches_explicit_thevenin_circuit() {
    // Reproduce SPICECraft's scalar voltage model explicitly. An ideal
    // behavioral voltage in ngspice alone lacks the series resistance.
    let feed = "Vin in 0 DC 0 AC 2u 45\nRfeed in out 1u\n";
    let [bias, current, re, im] = ngspice(
        &format!("* Explicit Thevenin equivalent\n{feed}Voffset src 0 2u\nRseries src out 1u\n"),
        "op\nac lin 1 1k 1k",
        [
            "op1.out",
            "op1.voffset#branch",
            "real(ac1.voffset#branch)",
            "imag(ac1.voffset#branch)",
        ],
    );
    let deck = format!("{feed}Boffset out 0 V={{2u}}\n");
    let session = SimulationSession::from_netlist(&deck).unwrap();
    let circuit = session.circuit();
    let mut matrix = spice_core::solver::MNAMatrix::stamp_dc(circuit);
    let dc = matrix.solve_dc().unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let dc_i = matrix.branch_current_solution(&dc)["boffset"];
    let ac_i = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap()[0].branch_currents["boffset"];
    compare("Boffset output (V)", dc[out], bias, 1e-15, 0.);
    compare("Boffset DC current (A)", dc_i, current, 1e-10, 0.);
    compare("Boffset AC real current (A)", ac_i.re, re, 1e-10, 0.);
    compare("Boffset AC imaginary current (A)", ac_i.im, im, 1e-10, 0.);
}
