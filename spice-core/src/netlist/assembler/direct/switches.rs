use super::nodes::{get_or_create_node, two_terminal_nodes};
use crate::{
    circuit::Circuit,
    netlist::{assembler::models::ModelRegistry, fault::Checked},
};
use std::collections::HashMap;

pub(super) fn add_voltage_controlled_switch(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    model_registry: &ModelRegistry<'_>,
    component: &crate::netlist::ComponentSpec,
    [control_positive, control_negative]: [&str; 2],
    model_name: &str,
    initially_on: bool,
) -> Checked<()> {
    let name = component.name.as_str();
    let pins = &component.pins;
    let model = model_registry.switch_model(model_name)?;
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let control_p = get_or_create_node(circuit, node_map, control_positive);
    let control_n = get_or_create_node(circuit, node_map, control_negative);
    let nodes = [node_p, node_n, control_p, control_n];
    circuit.add_element(model.voltage_controlled(name, nodes, initially_on)?);
    Ok(())
}

pub(super) fn add_current_controlled_switch(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    model_registry: &ModelRegistry<'_>,
    component: &crate::netlist::ComponentSpec,
    source_name: &str,
    model_name: &str,
    initially_on: bool,
) -> Checked<()> {
    let name = component.name.as_str();
    let pins = &component.pins;
    let model = model_registry.switch_model(model_name)?;
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let nodes = [node_p, node_n];
    circuit.add_element(model.current_controlled(name, nodes, source_name, initially_on)?);
    Ok(())
}
