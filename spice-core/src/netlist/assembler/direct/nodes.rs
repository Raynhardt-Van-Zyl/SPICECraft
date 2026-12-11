use crate::{circuit::Circuit, Result};
use std::collections::HashMap;

pub(super) fn two_terminal_nodes(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    pins: &[String],
) -> Result<(usize, usize)> {
    if pins.len() < 2 {
        return Err(crate::SpicError::Circuit(
            "two-terminal component requires two pins".to_string(),
        ));
    }
    Ok((
        get_or_create_node(circuit, node_map, &pins[0]),
        get_or_create_node(circuit, node_map, &pins[1]),
    ))
}

pub(super) fn four_terminal_nodes(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    pins: &[String],
    component_label: &str,
) -> Result<[usize; 4]> {
    if pins.len() < 4 {
        return Err(crate::SpicError::Circuit(format!(
            "{component_label} requires four pins"
        )));
    }
    Ok([
        get_or_create_node(circuit, node_map, &pins[0]),
        get_or_create_node(circuit, node_map, &pins[1]),
        get_or_create_node(circuit, node_map, &pins[2]),
        get_or_create_node(circuit, node_map, &pins[3]),
    ])
}

pub(super) fn get_or_create_node(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    node_name: &str,
) -> usize {
    if let Some(node_index) = node_map.get(node_name) {
        return *node_index;
    }
    let node_index = circuit.get_or_create_node(node_name);
    node_map.insert(node_name.to_string(), node_index);
    node_index
}
