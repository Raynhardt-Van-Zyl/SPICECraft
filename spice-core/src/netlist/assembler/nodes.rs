use crate::circuit::Circuit;
use std::collections::HashMap;

pub(super) fn get_or_create_node(
    name: &str,
    node_map: &mut HashMap<String, usize>,
    circuit: &mut Circuit,
) -> usize {
    if let Some(&node_index) = node_map.get(name) {
        return node_index;
    }
    let node_index = circuit.get_or_create_node(name);
    node_map.insert(name.to_string(), node_index);
    node_index
}
