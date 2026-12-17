use super::nodes::two_terminal_nodes;
use crate::{circuit::Circuit, netlist::SourceSignal, Result};
use std::collections::HashMap;

pub(super) fn add_voltage_source(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    name: &str,
    pins: &[String],
    signal: &SourceSignal,
) -> Result<()> {
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let source = signal.clone().into_voltage_source(name, node_p, node_n)?;
    circuit.add_element(Box::new(source));
    Ok(())
}

pub(super) fn add_current_source(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    name: &str,
    pins: &[String],
    signal: &SourceSignal,
) -> Result<()> {
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let source = signal.clone().into_current_source(name, node_p, node_n)?;
    circuit.add_element(Box::new(source));
    Ok(())
}
