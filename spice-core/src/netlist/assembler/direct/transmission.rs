use super::nodes::four_terminal_nodes;
use crate::{
    circuit::{
        elements::{LosslessTransmissionLine, MutualInductor},
        Circuit,
    },
    netlist::{assembler::transmission as line_builder, LossyLineParams},
    Result,
};
use std::collections::HashMap;

pub(super) fn add_lossless_transmission_line(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    name: &str,
    pins: &[String],
    characteristic_impedance: f64,
    delay: f64,
) -> Result<()> {
    let nodes = four_terminal_nodes(circuit, node_map, pins, "transmission line")?;
    let [node_p1, node_n1, node_p2, node_n2] = nodes;
    circuit.add_element(Box::new(LosslessTransmissionLine::new(
        name,
        node_p1,
        node_n1,
        node_p2,
        node_n2,
        characteristic_impedance,
        delay,
    )));
    Ok(())
}

pub(super) fn add_lossy_transmission_line(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    name: &str,
    pins: &[String],
    line_params: LossyLineParams,
) -> Result<()> {
    let nodes = four_terminal_nodes(circuit, node_map, pins, "lossy transmission line")?;
    circuit.add_element(Box::new(line_builder::build_lossy_transmission_line(
        name,
        nodes,
        line_params,
    )));
    Ok(())
}

pub(super) fn add_mutual_inductor(
    circuit: &mut Circuit,
    inductor_values: &HashMap<String, f64>,
    name: &str,
    primary: &str,
    secondary: &str,
    coupling: f64,
) -> Result<()> {
    let mut mutual = MutualInductor::new(name, primary, secondary, coupling);
    if let (Some(primary_inductance), Some(secondary_inductance)) = (
        inductor_values.get(&primary.to_uppercase()),
        inductor_values.get(&secondary.to_uppercase()),
    ) {
        mutual = mutual
            .with_mutual_inductance(coupling * (primary_inductance * secondary_inductance).sqrt());
    }
    circuit.add_element(Box::new(mutual));
    Ok(())
}
