use spice_core::{analysis::DistortionAnalysis, parser::parse_netlist, SpicError};
use std::f64::consts::TAU;

#[test]
fn distortion_normalizes_each_frequency_to_the_requested_ac_node() {
    // Shunting the ideal source with a diode leaves the RC transfer function
    // unchanged. This checks the normalization, not the device's harmonic model.
    let circuit = parse_netlist(
        "* Reference nodes\nV1 in 0 DC 0 AC 2\nD1 in 0 DM\n.MODEL DM D\nR1 in out 1k\nC1 out 0 1u\n",
    ).unwrap();
    for reference in ["out", "in"] {
        let results = DistortionAnalysis::new(10.0, 1000.0, 3)
            .reference_signal(reference)
            .run(&circuit)
            .unwrap();
        assert_eq!(results.len(), 3);
        for (sample, frequency) in results.iter().zip([10.0, 100.0, 1000.0]) {
            assert_eq!(sample.frequency, frequency);
            let fundamental = if reference == "in" {
                2.0
            } else {
                // H = 1 / (1 + R*gmin + jωRC), gmin = 1 pS.
                2.0 / (1.0_f64 + 1e-9).hypot(TAU * frequency * 1e-3)
            };
            let second = sample.second_harmonic_amplitude;
            assert!(second > 0.0);
            let ratio = second / fundamental;
            assert!((sample.second_harmonic_dB - 20.0 * ratio.log10()).abs() < 1e-10);
            assert_eq!(sample.third_harmonic_amplitude, 0.0);
            assert!((sample.total_distortion_percent - 100.0 * ratio).abs() < 1e-10);
            assert_eq!(sample.total_distortion_dB, sample.second_harmonic_dB);
        }
    }
}

#[test]
fn distortion_refuses_missing_or_undriven_references() {
    let circuit = parse_netlist("* No AC drive\nV1 out 0 DC 5\n").unwrap();
    let analysis = DistortionAnalysis::new(10.0, 10.0, 1);
    let error = analysis.run(&circuit).unwrap_err().to_string();
    assert!(error.contains("out") && error.contains("10 Hz"), "{error}");
    assert!(matches!(
        analysis.reference_signal("absent").run(&circuit),
        Err(SpicError::NodeNotFound(name)) if name == "absent"
    ));
}
