use spice_core::{
    analysis::{NoiseAnalysis, PoleZeroAnalysis},
    parser::parse_netlist,
};

#[test]
fn test_noise_analysis() {
    let netlist = r#"
* Simple Noise Test Circuit
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;

    let circuit = parse_netlist(netlist).unwrap();

    let noise = NoiseAnalysis::new(1.0, 1e6, 10)
        .output_node("output")
        .ref_node("0");
    let results = noise.run(&circuit);

    match results {
        Ok(noise_results) => {
            println!("Noise Analysis: {} points", noise_results.len());
            assert!(noise_results.len() == 10, "Should have 10 frequency points");
        }
        Err(e) => {
            panic!("Noise analysis failed: {:?}", e);
        }
    }
}

#[test]
fn test_pole_zero_analysis() {
    let netlist = r#"
* Simple RC Circuit for PZ Test
R1 input output 1k
C1 output 0 1u
V1 input 0 DC 5
"#;

    let circuit = parse_netlist(netlist).unwrap();

    let pz = PoleZeroAnalysis::new()
        .input_node("input")
        .output_node("output");

    let result = pz.run(&circuit).unwrap();
    assert_eq!(result.pole_real.len(), 1);
    assert!((result.pole_real[0] + 1000.0).abs() < 1e-4);
    assert_eq!(result.pole_imag, [0.0]);
    assert!(result.zero_real.is_empty());
    assert!(result.zero_imag.is_empty());
}
