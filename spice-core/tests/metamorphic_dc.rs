use proptest::prelude::*;
use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

fn operating_point_voltage(netlist: &str, node_name: &str) -> f64 {
    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");
    let output = session
        .run(AnalysisRequest::OperatingPoint)
        .expect("operating point should solve");

    match output {
        RunOutput::OperatingPoint { nodes, voltages } => {
            let position = nodes
                .iter()
                .position(|node| node == node_name)
                .unwrap_or_else(|| panic!("node {node_name} missing from {nodes:?}"));
            voltages[position]
        }
        other => panic!("expected operating point output, got {}", other.kind()),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn linear_resistor_divider_output_scales_with_source(source_voltage in 0.1f64..100.0, scale in 0.1f64..10.0) {
        let base_netlist = format!(
            "\
Metamorphic divider
V1 in 0 DC {source_voltage}
R1 in out 1000
R2 out 0 3000
.OP
.END
"
        );
        let scaled_source = source_voltage * scale;
        let scaled_netlist = format!(
            "\
Metamorphic divider scaled
V1 in 0 DC {scaled_source}
R1 in out 1000
R2 out 0 3000
.OP
.END
"
        );

        let base_out = operating_point_voltage(&base_netlist, "out");
        let scaled_out = operating_point_voltage(&scaled_netlist, "out");
        prop_assert!(
            (scaled_out - (base_out * scale)).abs() < 1e-8,
            "linear source scaling failed: base={base_out}, scaled={scaled_out}, scale={scale}"
        );
    }

    #[test]
    fn resistor_divider_solution_is_invariant_under_node_renaming(source_voltage in 0.1f64..100.0) {
        let first = format!(
            "\
Named divider
V1 in 0 DC {source_voltage}
R1 in out 2000
R2 out 0 1000
.OP
.END
"
        );
        let renamed = format!(
            "\
Renamed divider
V1 supply 0 DC {source_voltage}
R1 supply sense 2000
R2 sense 0 1000
.OP
.END
"
        );

        let first_out = operating_point_voltage(&first, "out");
        let renamed_out = operating_point_voltage(&renamed, "sense");
        prop_assert!(
            (first_out - renamed_out).abs() < 1e-8,
            "node renaming changed solution: first={first_out}, renamed={renamed_out}"
        );
    }
}
