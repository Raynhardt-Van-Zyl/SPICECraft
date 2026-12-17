use spice_core::{
    analysis::{CurrentSensResult, SensResult, SensValue},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::{write_csv, CsvExporter},
};
use std::{fs, io};

const HEADER: &str = "Element,Parameter,Sensitivity,Normalized sensitivity,Output node,DC bias (V)";
const CURRENT_HEADER: &str =
    "Element,Parameter,Sensitivity,Normalized sensitivity,Output source,DC bias (A)";

#[test]
fn divider_output_reports_derivatives_and_the_nominal_bias_in_analysis_order() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE divider\nV1 in 0 10\nRUP in out 1k\nRDOWN out 0 1k\n",
    )
    .unwrap();
    let output = session
        .run(AnalysisRequest::Sensitivity {
            output_node: "out".into(),
        })
        .unwrap();
    let mut bytes = Vec::new();
    write_csv(&mut bytes, &output).unwrap();
    let csv = String::from_utf8(bytes).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some(HEADER));
    // V(out) = V1 * RDOWN / (RUP + RDOWN).
    for (element, derivative, normalized) in [
        ("V1", 0.5, 1.0),
        ("RUP", -0.0025, -0.5),
        ("RDOWN", 0.0025, 0.5),
    ] {
        let fields: Vec<_> = lines.next().unwrap().split(',').collect();
        assert_eq!(fields.len(), 6);
        assert_eq!(fields[0], element);
        assert_eq!(fields[1], "VALUE");
        assert!((fields[2].parse::<f64>().unwrap() - derivative).abs() < 1e-8);
        assert!((fields[3].parse::<f64>().unwrap() - normalized).abs() < 1e-8);
        assert_eq!(fields[4], "out");
        assert!((fields[5].parse::<f64>().unwrap() - 5.0).abs() < 1e-8);
    }
    assert_eq!(lines.next(), None);
}

const MONITOR: &str = "Vin in 0 6\nRload in out 2k\nVsense 0 out 0\n";

#[test]
fn current_sensitivity_reports_the_declared_source_and_signed_bias_in_amperes() {
    let mut session =
        SimulationSession::from_netlist(&format!("{MONITOR}.SENS I(vSENSE)")).unwrap();
    let output = session.run(AnalysisRequest::Infer).unwrap();
    assert_eq!(output.kind(), "sens");
    let mut bytes = Vec::new();
    write_csv(&mut bytes, &output).unwrap();
    let csv = String::from_utf8(bytes).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some(CURRENT_HEADER));
    // With the monitor reversed, I(Vsense) = -(Vin + Vsense)/Rload,
    // plus the output node shunt current when Vsense is nonzero.
    for (name, derivative, normalized) in [
        ("Vin", -1. / 2000., 1.),
        ("Rload", 6. / 2000_f64.powi(2), -1.),
        ("Vsense", -1. / 2000. - 1e-12, 0.),
    ] {
        let fields: Vec<_> = lines.next().unwrap().split(',').collect();
        assert_eq!(fields.len(), 6);
        assert_eq!(&fields[..2], &[name, "VALUE"]);
        assert!((fields[2].parse::<f64>().unwrap() - derivative).abs() < 1e-13);
        assert!((fields[3].parse::<f64>().unwrap() - normalized).abs() < 1e-12);
        assert_eq!(fields[4], "Vsense");
        assert!((fields[5].parse::<f64>().unwrap() + 3e-3).abs() < 1e-14);
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn differential_sensitivity_keeps_voltage_units_and_quotes_both_nodes_together() {
    let mut session =
        SimulationSession::from_netlist(&format!("{MONITOR}.SENS V(out,in)")).unwrap();
    let output = session.run(AnalysisRequest::Infer).unwrap();
    let mut bytes = Vec::new();
    write_csv(&mut bytes, &output).unwrap();
    let csv = String::from_utf8(bytes).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some(HEADER));
    for name in ["Vin", "Rload", "Vsense"] {
        let row = lines.next().unwrap();
        assert!(row.starts_with(name));
        let (_, bias) = row.split_once(",\"V(out,in)\",").unwrap();
        assert_eq!(bias.parse::<f64>().unwrap(), -6.);
    }
    assert_eq!(lines.next(), None);
}

fn samples(derivative: f64, normalized: f64, bias: f64) -> [RunOutput; 2] {
    let sensitivities = vec![
        SensValue {
            element_name: "V1".into(),
            parameter: "VALUE".into(),
            sensitivity: 1.,
            normalized_sensitivity: 1.,
        },
        SensValue {
            element_name: "R,2".into(),
            parameter: "a\"b".into(),
            sensitivity: derivative,
            normalized_sensitivity: normalized,
        },
    ];
    [
        RunOutput::Sensitivity {
            result: SensResult {
                output_node: "a\rb".into(),
                output_voltage: bias,
                sensitivities: sensitivities.clone(),
            },
        },
        RunOutput::CurrentSensitivity {
            result: CurrentSensResult {
                output_source: "V,a\"b".into(),
                output_current: bias,
                sensitivities,
            },
        },
    ]
}

#[test]
fn sensitivity_file_and_stream_preserve_escaped_names_and_small_numbers() {
    let path = std::env::temp_dir().join(format!("spice-sensitivity-{}.csv", std::process::id()));
    let exporter = CsvExporter::new(path.to_str().unwrap());
    let labels = [(HEADER, "\"a\rb\""), (CURRENT_HEADER, "\"V,a\"\"b\"")];
    for (output, (header, label)) in samples(-1.23e-14, -0.0, 1e-8).into_iter().zip(labels) {
        let mut bytes = Vec::new();
        write_csv(&mut bytes, &output).unwrap();
        exporter.write_output(&output).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(String::from_utf8(bytes).unwrap(), format!(
            "{header}\nV1,VALUE,1e0,1e0,{label},1e-8\n\"R,2\",\"a\"\"b\",-1.23e-14,-0e0,{label},1e-8\n"
        ));
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn nonfinite_bias_or_late_sensitivity_leaves_stream_and_file_untouched() {
    let path =
        std::env::temp_dir().join(format!("spice-bad-sensitivity-{}.csv", std::process::id()));
    fs::write(&path, "previous").unwrap();
    let exporter = CsvExporter::new(path.to_str().unwrap());
    for output in [
        samples(f64::INFINITY, 1., 1.),
        samples(1., f64::NAN, 1.),
        samples(1., 1., f64::NEG_INFINITY),
    ]
    .into_iter()
    .flatten()
    {
        let mut bytes = Vec::new();
        let err = write_csv(&mut bytes, &output).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(bytes.is_empty());
        let err = exporter.write_output(&output).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
    }
    fs::remove_file(path).unwrap();
}
