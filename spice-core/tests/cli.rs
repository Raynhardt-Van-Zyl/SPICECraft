use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_spicecraft"))
}

fn pipe(netlist: &str) -> Output {
    pipe_with(&[], netlist)
}

fn pipe_with(args: &[&str], netlist: &str) -> Output {
    let mut process = command()
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(netlist.as_bytes())
        .unwrap();
    process.wait_with_output().unwrap()
}

fn csv(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

fn numbers(row: &str) -> Vec<f64> {
    row.split(',').map(|s| s.parse().unwrap()).collect()
}

#[test]
fn file_input_streams_the_rc_frequency_response() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/rc_lowpass.cir");
    let text = csv(command().arg(path).output().unwrap());
    let mut rows = text.lines();
    let header = rows.next().unwrap();
    assert_eq!(
        header,
        "Frequency (Hz),in_mag (V),in_phase (deg),out_mag (V),out_phase (deg)"
    );
    let data = rows.map(numbers).collect::<Vec<_>>();
    assert_eq!(data.len(), 21);
    assert_eq!(data[10][0], 100.0);
    let wt = std::f64::consts::TAU * 100.0 * 1e-3;
    assert!((data[10][3] - 1.0 / wt.hypot(1.0)).abs() < 1e-8);
    assert!((data[10][4] + wt.atan().to_degrees()).abs() < 1e-6);
}

#[test]
fn stdin_supports_the_default_bias_signed_sweeps_and_windows() {
    let deck = "V1 in 0 9\nR1 in out 1k\nR2 out 0 2k\n";
    let bias = csv(pipe(deck));
    assert_eq!(bias.lines().next(), Some("in,out"));
    assert!((numbers(bias.lines().nth(1).unwrap())[1] - 6.0).abs() < 1e-8);
    let sweep = csv(pipe(&format!("{deck}.DC V1 1 0 -0.3\n")));
    let steps: Vec<f64> = sweep.lines().skip(1).map(|s| numbers(s)[0]).collect();
    assert_eq!(steps, [1., 0.7, 0.4, 0.1]);
    let transient = csv(pipe(&format!("{deck}.TRAN 1u 3u 2u 250n\n")));
    let rows: Vec<_> = transient.lines().skip(1).map(numbers).collect();
    assert_eq!(rows[0][0], 2e-6);
    assert_eq!(rows.last().unwrap()[0], 3e-6);
}

#[test]
fn malformed_requests_keep_stdout_clean() {
    for (deck, message) in [
        ("", "no components"),
        ("V1 in 0 1\nRbad in out", "Rbad"),
        ("V1 in 0 1\nZunknown in 0 3", "Zunknown"),
        ("V1 in 0 1\n.AC DEC 0 1 10", "AC"),
        ("V1 in 0 1\n.FOUR 1k V(in)", "FOUR"),
        ("V1 in 0 1\nV2 in 0 2", "ingular"),
    ] {
        let output = pipe(deck);
        assert!(!output.status.success(), "{deck}");
        assert!(output.stdout.is_empty(), "{deck}");
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostic.contains(message), "{diagnostic}");
    }
}

#[test]
fn help_and_usage_do_not_run_a_simulation() {
    assert!(csv(command().arg("--help").output().unwrap()).contains("Usage:"));
    for (args, reason) in [
        (
            &["one", "two"][..],
            "unexpected argument 'one', the netlist file comes last",
        ),
        (
            &["deck.cir", "--strict"],
            "missing netlist file after '--strict'",
        ),
        (
            &["--strikt", "--workers", "2", "deck.cir"],
            "unknown option '--strikt'",
        ),
        (&["-x", "deck.cir"], "unknown option '-x'"),
        (&["--workers=2", "deck.cir"], "unknown option '--workers=2'"),
        (
            &["--workers", "deck.cir"],
            "--workers requires a value before the file",
        ),
        (&["--strict", "--help"], "--help takes no other arguments"),
        (
            &["--version", "deck.cir"],
            "--version takes no other arguments",
        ),
        (
            &["--strict", "-h", "deck.cir"],
            "-h takes no other arguments",
        ),
    ] {
        let bad = command().args(args).output().unwrap();
        assert_eq!(bad.status.code(), Some(2), "{args:?}");
        assert!(bad.stdout.is_empty(), "{args:?}");
        let message = String::from_utf8(bad.stderr).unwrap();
        // The first line survives when a terminal scrolls the help away.
        let (first, help) = message.split_once('\n').unwrap();
        assert_eq!(first.trim_end(), format!("spicecraft: {reason}"));
        assert!(help.trim_start().starts_with("Usage:"), "{help}");
    }
    let twice = command()
        .args(["--strict", "--strict", "deck.cir"])
        .output()
        .unwrap();
    assert_eq!(twice.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(twice.stderr).unwrap().trim_end(),
        "spicecraft: duplicate option --strict"
    );
}

#[test]
fn transfer_and_noise_reports_share_the_library_output_format() {
    let divider = "V1 in 0 9\nR1 in out 1k\nR2 out 0 2k\n";
    let tf = csv(pipe(&format!("{divider}.TF V(out) V1\n")));
    let row = tf.lines().nth(1).unwrap().split(',').collect::<Vec<_>>();
    assert_eq!(&row[..2], &["V1", "out"]);
    assert!((row[2].parse::<f64>().unwrap() - 2.0 / 3.0).abs() < 1e-8);
    let noise = csv(pipe(&format!("{divider}.NOISE V(out) V1 DEC 1 10 1k\n")));
    assert_eq!(noise.lines().count(), 4);
    let expected = (4.0_f64 * 1.380649e-23 * 300.0 * (2000. / 3.)).sqrt();
    for row in noise.lines().skip(1) {
        assert!((numbers(row)[1] / expected - 1.0).abs() < 1e-8);
    }
}

#[test]
fn named_parameters_reach_the_csv_axis_and_all_solved_rows() {
    let deck = ".PARAM RVAL=1k\nV1 in 0 10\nRUP in out {RVAL}\nRDOWN out 0 1k\n.STEP PARAM RVAL 1k 3.5k 1k\n";
    let text = csv(pipe(deck));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("Parameter (RVAL),in,out"));
    for r in [1000.0, 2000.0, 3000.0] {
        let row = numbers(lines.next().unwrap());
        assert_eq!(row[0], r);
        assert!((row[2] - 10_000.0 / (1000.0 + r)).abs() < 1e-8);
    }
    assert!(lines.next().is_none());
}

#[test]
fn ordered_parameter_lists_retain_repeated_csv_rows() {
    let deck = ".PARAM RVAL=1k\nI1 0 out 1m\nR1 out 0 {RVAL}\n.STEP PARAM RVAL LIST 2k 470 1k 2k\n";
    let text = csv(pipe(deck));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("Parameter (RVAL),out"));
    for resistance in [2000., 470., 1000., 2000.] {
        let row = numbers(lines.next().unwrap());
        assert_eq!(row[0], resistance);
        assert!((row[1] - 1e-3 * resistance).abs() < 1e-8);
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn one_step_rebinds_the_supply_gain_and_temperature_before_solving_each_row() {
    let text = csv(pipe(
        ".PARAM TRIM=2
.PARAM DRIVE={TRIM + 1}
.TEMP {27 + 10 * TRIM}
Vdrive in 0 DC {DRIVE / 2}
G1 0 out in 0 {TRIM * 1m}
Rload out 0 1k TC1=5m
.STEP PARAM TRIM 1 3 1
.END",
    ));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("Parameter (TRIM),in,out"));
    // G1 injects TRIM mA per input volt. The load grows by 50 Ω per
    // unit of TRIM because the temperature rises by 10 °C per unit.
    for (trim, input, output) in [(1., 1., 1.05), (2., 1.5, 3.3), (3., 2., 6.9)] {
        let row = numbers(lines.next().unwrap());
        assert_eq!(row.len(), 3);
        assert_eq!(row[0], trim);
        assert!((row[1] - input).abs() < 1e-12, "{row:?}");
        assert!((row[2] - output).abs() < 1e-8, "{row:?}");
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn explicit_temperature_reaches_the_operating_point() {
    let deck = "V1 in 0 5\nR1 in out 1k\nD1 out 0 DM\n.MODEL DM D\n";
    for (temp, expected) in [(27, 0.692888), (85, 0.596611)] {
        let text = csv(pipe(&format!("{deck}.TEMP {temp}\n.OP\n")));
        let row = numbers(text.lines().nth(1).unwrap());
        assert!((row[1] - expected).abs() < 1e-6, "{text}");
    }
    let output = pipe(&format!("{deck}.TEMP -300\n"));
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains(".TEMP"));
}

#[test]
fn temperature_sweep_prints_celsius_and_each_bias() {
    let text = csv(pipe(include_str!("../examples/diode_temperature.cir")));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("Temperature (degC),in,out"));
    for (temp, expected) in [(27., 0.692888), (56., 0.645052), (85., 0.596611)] {
        let row = numbers(lines.next().unwrap());
        assert_eq!(row[0], temp);
        assert!((row[2] - expected).abs() < 1e-6, "{text}");
    }
    assert!(lines.next().is_none());
    for directive in [".STEP TEMP 0 5 -1", ".STEP TEMP LIST", ".STEP UNKNOWN"] {
        let output = pipe(&format!("V1 in 0 1\n{directive}\n"));
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn netlist_reports_use_csv_and_never_print_partial_measurements() {
    let text = csv(pipe(include_str!("../examples/ramp_measurements.cir")));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("Name,Value"));
    let (name, value) = lines.next().unwrap().split_once(',').unwrap();
    assert_eq!(name, "mean");
    assert!((value.parse::<f64>().unwrap() - 1.2).abs() < 1e-10);
    let (name, value) = lines.nth(3).unwrap().split_once(',').unwrap();
    assert_eq!(name, "middle");
    assert!((value.parse::<f64>().unwrap() - 1.125).abs() < 1e-10);
    assert!(lines.next().is_none());
    let deck = "V1 out 0 SIN(0 1 1k)\n.TRAN 10u 4m\n";
    let spectrum = csv(pipe(&format!("{deck}.FOUR 1k V(out)\n")));
    assert!(spectrum.starts_with("Harmonic,Frequency (Hz),Peak amplitude (V)"));
    assert_eq!(spectrum.lines().count(), 11);
    let output = pipe(&format!(
        "{deck}.MEAS TRAN v AVG V(out)\n.MEAS TRAN w RMS V(missing)\n"
    ));
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn differential_pole_zero_report_has_two_poles_and_one_zero() {
    let text = csv(pipe(include_str!("../examples/rc_ports.cir")));
    assert!(text.starts_with("Type,Real (rad/s),Imaginary (rad/s)"));
    assert_eq!(
        text.lines().filter(|row| row.starts_with("pole,")).count(),
        2
    );
    let zero = text.lines().find(|row| row.starts_with("zero,")).unwrap();
    assert!((numbers(&zero[5..])[0] + 2000. / 3.).abs() < 1e-5);
}

fn check_report(deck: &str, expected: &[(&str, f64)]) {
    let text = csv(pipe(deck));
    let mut rows = text.lines();
    assert_eq!(rows.next(), Some("Name,Value"));
    for &(label, value) in expected {
        let (name, field) = rows.next().unwrap().split_once(',').unwrap();
        assert_eq!(name, label);
        let actual = field.parse::<f64>().unwrap();
        assert!(
            (actual - value).abs() < 1e-10,
            "{name}: {actual} vs {value}"
        );
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn descending_dc_reports_retain_edge_direction_and_signed_area() {
    // V(a) follows the swept voltage. Its integral from 3 V to -1 V is
    // negative, and the differential crosses -1.25 V at a bias of -0.25 V.
    check_report(
        "Va a 0 0
Vref ref 0 1
.DC Va 3 -1 -1
.MEAS DC area INTEG V(a)
.MEAS DC crossing WHEN V(a,ref)=-1.25 FALL=1
.MEASURE DC reversed FIND V(ref,a) WHEN V(a)=-.75 FALL=LAST
.MEAS DC sample FIND V(a,ref) AT=-.5
.END",
        &[
            ("area", -4.),
            ("crossing", -0.25),
            ("reversed", 1.75),
            ("sample", -1.5),
        ],
    );
}

#[test]
fn ac_measurements_project_the_differential_phasor_and_report_phase_in_radians() {
    // V(a,b) = -0.16 + 0.12j. The phase is in quadrant II and the gain
    // in dB is negative even though the magnitude is positive.
    check_report(
        "Va a 0 AC 120m 90
Vb b 0 AC 160m
.AC LIN 3 1k 3k
.MEAS AC plain MAX V(a,b)
.MEAS AC magnitude MIN VM(a,b)
.MEAS AC real FIND VR(a,b) AT=1.25k
.MEAS AC imag FIND VI(a,b) AT=1.5k
.MEAS AC phase FIND VP(a,b) AT=2k
.MEAS AC gain FIND VDB(a,b) AT=2.5k
.END",
        &[
            ("plain", 0.2),
            ("magnitude", 0.2),
            ("real", -0.16),
            ("imag", 0.12),
            ("phase", 0.12_f64.atan2(-0.16)),
            ("gain", 20. * 0.2_f64.log10()),
        ],
    );
}

#[test]
fn invalid_sweep_reports_never_emit_a_plot_or_partial_csv() {
    let circuit = "V1 in 0 AC 1\nR1 in out 1k\nC1 out 0 1u\n";
    for (plot, kind, query) in [
        (".DC V1 -1 1 1", "DC", "WHEN V(in)=0 TD=0"),
        (".AC LIN 3 0 1k", "AC", "WHEN VM(out)=.5 TD=0"),
        (".DC V1 -1 1 1", "DC", "TRIG AT=0 TARG AT=1"),
        (".AC LIN 3 0 1k", "AC", "TRIG AT=0 TARG AT=1"),
        (".DC V1 -1 1 1", "DC", "FIND V(in) AT=-2"),
        (".AC LIN 3 0 1k", "AC", "FIND VI(out) WHEN VM(out)=2"),
        (".DC V1 -1 1 1 R1 1k 2k 1k", "DC", "MIN V(in)"),
    ] {
        let deck =
            format!("{circuit}{plot}\n.MEAS {kind} first MAX V(in)\n.MEAS {kind} last {query}\n");
        let output = pipe(&deck);
        assert!(!output.status.success(), "{deck}");
        assert!(output.stdout.is_empty(), "{deck}");
        assert!(!output.stderr.is_empty(), "{deck}");
    }
}

#[test]
fn dc_sensitivity_report_includes_a_zero_bias_input() {
    let text = csv(pipe("I1 0 out 0\nR1 out 0 1k\n.SENS V(out)\n"));
    let row = text.lines().find(|line| line.starts_with("I1,")).unwrap();
    let fields: Vec<_> = row.split(',').collect();
    assert!((fields[2].parse::<f64>().unwrap() - 1000.0).abs() < 2e-6);
    assert_eq!(fields[4], "out");
    assert_eq!(fields[5].parse::<f64>().unwrap(), 0.0);
}

#[test]
fn differential_tf_quotes_the_voltage_probe_in_csv() {
    let text = csv(pipe(
        "V1 in 0 9\nR1 in out 1k\nR2 out 0 2k\n.TF V(out,in) V1\n",
    ));
    let values = numbers(
        text.lines()
            .nth(1)
            .unwrap()
            .strip_prefix("V1,\"V(out,in)\",")
            .unwrap(),
    );
    assert!((values[0] + 1. / 3.).abs() < 1e-8);
    assert!((values[2] - 2000. / 3.).abs() < 1e-5);
}

#[test]
fn distortion_reports_peak_harmonics_and_rejects_missing_or_two_tone_drives() {
    let deck = include_str!("../examples/diode_distortion.cir");
    let text = csv(pipe(deck));
    let mut rows = text.lines();
    assert!(rows
        .next()
        .unwrap()
        .starts_with("Reference node,Frequency (Hz),H2 peak (V)"));
    let data: Vec<_> = rows
        .map(|row| numbers(row.strip_prefix("junction,").unwrap()))
        .collect();
    assert_eq!(data.len(), 7);
    assert_eq!(data[0][0], 100.);
    assert_eq!(data[6][0], 1e5);
    for row in data {
        assert!(row[1] > row[3] && row[3] > 0.);
        assert!(row[2] < 0. && row[4] < row[2]);
        let ratio = 10f64.powf(row[2] / 20.).hypot(10f64.powf(row[4] / 20.));
        assert!((100. * ratio - row[5]).abs() < 1e-12);
    }
    for invalid in [
        deck.replace("DISTOF1", "AC"),
        deck.replace("100k", "100k 0.9"),
    ] {
        let output = pipe(&invalid);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(".DISTO"));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn crossing_reports_interpolate_two_signals_and_abort_on_missing_edges() {
    let deck = include_str!("../examples/rc_crossings.cir");
    let text = csv(pipe(deck));
    let mut rows = text.lines();
    assert_eq!(rows.next(), Some("Name,Value"));
    // Ramp time equals RC. At its end Vout=1/e, then the remaining
    // error decays exponentially from 1-1/e with time constant RC.
    let tau = 1e-4;
    let crossing = tau * (1. + (2. * (1. - (-1f64).exp())).ln());
    for (name, expected, tolerance) in [
        ("t_rise", crossing, 5e-9),
        ("t_fall", 2e-3 + crossing, 5e-9),
        ("sampled", (-0.5f64).exp() - 0.5, 4e-5),
        ("propagation", crossing - 0.5 * tau, 5e-9),
    ] {
        let (label, value) = rows.next().unwrap().split_once(',').unwrap();
        assert_eq!(label, name);
        assert!((value.parse::<f64>().unwrap() - expected).abs() < tolerance);
    }
    assert_eq!(rows.next(), None);
    let failed = pipe(&deck.replace("FALL=LAST", "FALL=2"));
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    assert!(!failed.stderr.is_empty());
}

#[test]
fn reverse_recovery_example_reports_voltage_and_added_delay() {
    let text = csv(pipe(include_str!("../examples/diode_recovery.cir")));
    let mut rows = text.lines();
    assert_eq!(rows.next(), Some("Name,Value"));
    // ngspice 44.2 with a 1 ns maximum step. A 100 ns transit time
    // holds the junction positive after the drive has reversed.
    for (name, expected, tolerance) in [
        ("stored_v", 0.2801808, 5e-4),
        ("reference_v", -0.05981374, 5e-5),
        ("added_delay", 22.07601e-9, 0.05e-9),
    ] {
        let (label, value) = rows.next().unwrap().split_once(',').unwrap();
        assert_eq!(label, name);
        assert!((value.parse::<f64>().unwrap() - expected).abs() < tolerance);
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn a_missing_bias_is_explained_after_the_recovery_attempts() {
    for (args, analysis) in [
        (&[][..], ".op"),
        (&["--ac-probe", "V(e)"][..], ".ac dec 1 1k 1k"),
        (&["--tran-probe", "V(e)"][..], ".tran 1u 1u"),
        (&["--tran-stats"][..], ".tran 1u 1u"),
    ] {
        let deck = format!(
            "* No supply for the follower\nVdd in 0 5 AC 1\nR1 in a 1T\nR2 a c 1k\n\
             R3 c b 100k\nQ1 c b e Q\nIe e 0 1m\n.model Q NPN(IS=1e-15 BF=100)\n\
             {analysis}\n.end\n"
        );
        let output = pipe_with(args, &deck);
        assert!(!output.status.success() && output.stdout.is_empty());
        let error = String::from_utf8_lossy(&output.stderr);
        for part in [
            "Convergence failed after 200 iterations. \
             At the nominal DC values, V(",
            "still changed by",
            "Connected elements: ",
            "Shunt stepping converged down to",
        ] {
            assert!(error.contains(part), "{args:?}: {error}");
        }
    }
}
