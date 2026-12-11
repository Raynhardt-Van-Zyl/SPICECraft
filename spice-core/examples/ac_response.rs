use spice_core::{
    analysis::ACSweepMode,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
};

fn main() -> spice_core::Result<()> {
    let netlist = r#"
* RC low-pass filter
V1 in 0 DC 0 AC 1
R1 in out 1k
C1 out 0 1u
"#;

    let mut session = SimulationSession::from_netlist(netlist)?;
    let output = session.run(AnalysisRequest::Ac {
        start: 10.0,
        stop: 100_000.0,
        points: 8,
        sweep_mode: ACSweepMode::Decade,
    })?;
    let RunOutput::Ac { results, .. } = output else {
        unreachable!("ac request returned non-ac output");
    };

    for point in results {
        let out = spice_core::engine::named_complex_values(session.circuit(), &point.voltages)
            .into_iter()
            .find(|value| value.name == "out")
            .map(|value| value.value)
            .unwrap_or(num_complex::Complex64::new(0.0, 0.0));
        println!(
            "{:.3} Hz: |v(out)| = {:.6}, phase = {:.2} deg",
            point.frequency,
            out.norm(),
            out.arg().to_degrees()
        );
    }

    Ok(())
}
