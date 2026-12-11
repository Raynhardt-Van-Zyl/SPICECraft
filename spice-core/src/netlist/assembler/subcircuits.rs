use crate::{
    circuit::{
        elements::{Capacitor, Inductor, Resistor, VoltageSource},
        Circuit,
    },
    netlist::{SubcircuitBodyKind, SubcircuitPassiveKind, SubcircuitSpec},
    parser::NetlistParser,
};
use std::collections::HashMap;

pub(super) fn assemble_subcircuit_instance(
    line: &str,
    subcircuit_defs: &HashMap<String, SubcircuitSpec>,
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
) {
    let parts: Vec<&str> = NetlistParser::split_line(line);
    if parts.len() < 2 {
        return;
    }

    let instance_name = parts[0].to_string();
    let subckt_name = parts[1].to_uppercase();

    let subckt = match subcircuit_defs.get(&subckt_name) {
        Some(subckt) => subckt,
        None => {
            log::warn!("Subcircuit {} not found", subckt_name);
            return;
        }
    };

    let mut instance_node_map: HashMap<String, usize> = HashMap::new();
    instance_node_map.insert("0".to_string(), 0);

    for (index, ext_node) in subckt.external_nodes.iter().enumerate() {
        if index + 2 < parts.len() {
            let node_name = format!("{}.{}", instance_name, ext_node);
            let node_index = circuit.get_or_create_node(&node_name);
            instance_node_map.insert(ext_node.clone(), node_index);
        }
    }

    for body_element in &subckt.body {
        let sub_parts = body_element
            .fields
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let prefixed_name = format!("{}.{}", instance_name, body_element.name);

        match body_element.kind {
            SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Resistor) => {
                assemble_subcircuit_passive(
                    &sub_parts,
                    &prefixed_name,
                    &instance_name,
                    params,
                    &mut instance_node_map,
                    circuit,
                    SubcircuitPassiveKind::Resistor,
                )
            }
            SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Capacitor) => {
                assemble_subcircuit_passive(
                    &sub_parts,
                    &prefixed_name,
                    &instance_name,
                    params,
                    &mut instance_node_map,
                    circuit,
                    SubcircuitPassiveKind::Capacitor,
                )
            }
            SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Inductor) => {
                assemble_subcircuit_passive(
                    &sub_parts,
                    &prefixed_name,
                    &instance_name,
                    params,
                    &mut instance_node_map,
                    circuit,
                    SubcircuitPassiveKind::Inductor,
                )
            }
            SubcircuitBodyKind::VoltageSource => assemble_subcircuit_voltage_source(
                &sub_parts,
                &prefixed_name,
                &instance_name,
                params,
                &mut instance_node_map,
                circuit,
            ),
            _ => {}
        }
    }
}

fn assemble_subcircuit_passive(
    sub_parts: &[&str],
    prefixed_name: &str,
    instance_name: &str,
    params: &HashMap<String, f64>,
    instance_node_map: &mut HashMap<String, usize>,
    circuit: &mut Circuit,
    kind: SubcircuitPassiveKind,
) {
    if sub_parts.len() < 4 {
        return;
    }

    let node_p =
        get_or_create_subcircuit_node(sub_parts[1], instance_node_map, circuit, instance_name);
    let node_n =
        get_or_create_subcircuit_node(sub_parts[2], instance_node_map, circuit, instance_name);
    let value = NetlistParser::eval_param_value(sub_parts[3], params);

    match kind {
        SubcircuitPassiveKind::Resistor => circuit.add_element(Box::new(Resistor::new(
            prefixed_name,
            node_p,
            node_n,
            value,
        ))),
        SubcircuitPassiveKind::Capacitor => circuit.add_element(Box::new(Capacitor::new(
            prefixed_name,
            node_p,
            node_n,
            value,
        ))),
        SubcircuitPassiveKind::Inductor => circuit.add_element(Box::new(Inductor::new(
            prefixed_name,
            node_p,
            node_n,
            value,
        ))),
    };
}

fn assemble_subcircuit_voltage_source(
    sub_parts: &[&str],
    prefixed_name: &str,
    instance_name: &str,
    params: &HashMap<String, f64>,
    instance_node_map: &mut HashMap<String, usize>,
    circuit: &mut Circuit,
) {
    if sub_parts.len() < 4 {
        return;
    }

    let mut value_index = 3;
    if sub_parts[value_index].eq_ignore_ascii_case("DC") && sub_parts.len() > value_index + 1 {
        value_index += 1;
    }

    let node_p =
        get_or_create_subcircuit_node(sub_parts[1], instance_node_map, circuit, instance_name);
    let node_n =
        get_or_create_subcircuit_node(sub_parts[2], instance_node_map, circuit, instance_name);
    let value = NetlistParser::eval_param_value(sub_parts[value_index], params);

    circuit.add_element(Box::new(VoltageSource::dc(
        prefixed_name,
        node_p,
        node_n,
        value,
    )));
}

fn get_or_create_subcircuit_node(
    name: &str,
    node_map: &mut HashMap<String, usize>,
    circuit: &mut Circuit,
    instance_name: &str,
) -> usize {
    if let Some(&node_index) = node_map.get(name) {
        return node_index;
    }
    let node_name = format!("{}.{}", instance_name, name);
    let node_index = circuit.get_or_create_node(&node_name);
    node_map.insert(name.to_string(), node_index);
    node_index
}
