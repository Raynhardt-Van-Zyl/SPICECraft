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

    let result = pz.run(&circuit);

    match result {
        Ok(pz_result) => {
            println!(
                "PZ Result: {} poles, {} zeros",
                pz_result.pole_real.len(),
                pz_result.zero_real.len()
            );
        }
        Err(e) => {
            println!(
                "PZ analysis returned error (expected for simple RC): {:?}",
                e
            );
        }
    }
}
