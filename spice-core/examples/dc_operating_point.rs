use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

fn main() -> spice_core::Result<()> {
    let netlist = r#"
* Resistive divider
V1 in 0 DC 10
R1 in out 10k
R2 out 0 10k
"#;

    let mut session = SimulationSession::from_netlist(netlist)?;
    let output = session.run(AnalysisRequest::OperatingPoint)?;
    let RunOutput::OperatingPoint { voltages, .. } = output else {
        unreachable!("operating point request returned non-dc output");
    };

    println!("circuit: {}", session.circuit().name);
    println!("elements: {}", session.circuit().elements().len());
    println!("nodes: {}", session.circuit().node_count());
    println!(
        "v(out): {:.6} V",
        spice_core::engine::named_real_values(session.circuit(), &voltages)
            .into_iter()
            .find(|value| value.name == "out")
            .map(|value| value.value)
            .unwrap_or(0.0)
    );

    Ok(())
}
