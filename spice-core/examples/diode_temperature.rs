use spice_core::engine::{
    real_node_value, AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession,
};

fn main() -> spice_core::Result<()> {
    let mut session = SimulationSession::from_netlist(
        "* Forward-biased diode\n\
         V1 in 0 5\n\
         R1 in out 1k\n\
         D1 out 0 DM\n\
         .MODEL DM D(IS=1e-14 N=1 TNOM=27 EG=1.11 XTI=3)\n",
    )?;
    let RunOutput::ParameterSweep { result, .. } =
        session.run(AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Temperature,
            start: 27.0,
            stop: 85.0,
            points: 3,
        })?
    else {
        unreachable!("expected a temperature sweep");
    };

    for (temperature, voltages) in result.step_values.iter().zip(&result.node_voltages) {
        let voltage = real_node_value(session.circuit(), voltages, "out")?;
        println!("{temperature:5.1} °C   {voltage:.6} V");
    }

    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint)?
    else {
        unreachable!("expected a nominal DC operating point");
    };
    let nominal = real_node_value(session.circuit(), &voltages, "out")?;
    println!("Nominal    {nominal:.6} V");
    Ok(())
}
