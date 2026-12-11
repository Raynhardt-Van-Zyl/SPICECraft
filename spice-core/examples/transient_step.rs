use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

fn main() -> spice_core::Result<()> {
    let netlist = r#"
* RC charging response
V1 in 0 PULSE(0 5 0 1u 1u 1m 2m)
R1 in out 1k
C1 out 0 1u
"#;

    let mut session = SimulationSession::from_netlist(netlist)?;
    let output = session.run(AnalysisRequest::Transient {
        stop_time: 5e-3,
        time_step: 25e-6,
    })?;
    let RunOutput::Transient { result, .. } = output else {
        unreachable!("transient request returned non-transient output");
    };

    for (time, solution) in result
        .time_points
        .iter()
        .zip(result.voltages.iter())
        .step_by((result.time_points.len() / 8).max(1))
    {
        let out = spice_core::engine::named_real_values(session.circuit(), solution)
            .into_iter()
            .find(|value| value.name == "out")
            .map(|value| value.value)
            .unwrap_or(0.0);
        println!("{time:.6} s: v(out) = {out:.6} V");
    }

    Ok(())
}
