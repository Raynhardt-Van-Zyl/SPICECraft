//! Optional comparisons against the ngspice executable. See NGSPICE.md.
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

// Run fixed test decks with no personal startup file. Printing named scalars
// avoids temporary files and dependence on ngspice's tabular output layout.
fn ngspice<const N: usize>(deck: &str, analysis: &str, probes: [&str; N]) -> [f64; N] {
    let mut input = format!(
        "{deck}.options reltol=1e-9 abstol=1e-14 vntol=1e-10\n\
         .control\nset numdgt=16\n{analysis}\n"
    );
    for (i, probe) in probes.iter().enumerate() {
        input.push_str(&format!("let ref{i} = {probe}\nprint ref{i}\n"));
    }
    input.push_str("quit\n.endc\n.end\n");

    let mut child = Command::new(env::var_os("NGSPICE").unwrap_or_else(|| "ngspice".into()))
        .args(["-n", "-b"])
        .env("LC_ALL", "C")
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
    assert!(
        output.status.success() && !stderr.to_ascii_lowercase().contains("error:"),
        "ngspice failed for {analysis}\n{stdout}\n{stderr}"
    );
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
                    "missing or invalid {} for {analysis}\n{stdout}\n{stderr}",
                    probes[i]
                )
            })
    })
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
    let mut session = SimulationSession::from_netlist(RC).unwrap();
    let RunOutput::Noise { results, .. } = session
        .run(AnalysisRequest::Noise {
            start: 10.0,
            stop: 1000.0,
            points: 3,
            output_node: "out".into(),
            ref_node: "0".into(),
        })
        .unwrap()
    else {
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
