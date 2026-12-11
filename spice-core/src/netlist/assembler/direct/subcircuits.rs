use super::super::{behavioral::assemble_behavioral_source, models::ModelRegistry};
use super::{linear::PassiveKind, nodes, source_signal_from_fields};
use crate::{
    circuit::{
        elements::{Capacitor, CurrentSource, Inductor, Mosfet, Resistor, VoltageSource, BJT},
        Circuit,
    },
    netlist::{
        subcircuit::{ExternalNodeBinding, SubcircuitLibrary},
        ComponentSpec, SubcircuitBodyKind, SubcircuitBodySpec, SubcircuitPassiveKind,
    },
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) fn assemble_typed_subcircuit_instance(
    component: &ComponentSpec,
    subcircuit_library: &SubcircuitLibrary<'_>,
    model_registry: &ModelRegistry<'_>,
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
) -> Result<()> {
    let instance = subcircuit_library.resolve_instance(component)?;

    let mut instance_node_map = HashMap::new();
    instance_node_map.insert("0".to_string(), 0);
    for (index, external_node) in instance.definition.external_nodes.iter().enumerate() {
        let node_index = match instance.external_node_binding(index) {
            ExternalNodeBinding::Scoped => {
                let scoped_name = format!("{}.{}", instance.instance_name, external_node);
                nodes::get_or_create_node(circuit, node_map, &scoped_name)
            }
            ExternalNodeBinding::Connected(instance_node) => {
                nodes::get_or_create_node(circuit, node_map, instance_node)
            }
            ExternalNodeBinding::Unconnected => {
                continue;
            }
        };
        instance_node_map.insert(external_node.clone(), node_index);
    }

    for body_element in &instance.definition.body {
        assemble_subcircuit_body_element(
            instance.instance_name,
            body_element,
            model_registry,
            params,
            circuit,
            node_map,
            &mut instance_node_map,
        )?;
    }
    Ok(())
}

fn assemble_subcircuit_body_element(
    instance_name: &str,
    body_element: &SubcircuitBodySpec,
    model_registry: &ModelRegistry<'_>,
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    instance_node_map: &mut HashMap<String, usize>,
) -> Result<()> {
    let fields = body_element
        .fields
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    match body_element.kind {
        SubcircuitBodyKind::Passive(kind) => add_subcircuit_passive(
            instance_name,
            &format!("{instance_name}.{}", body_element.name),
            &fields,
            params,
            circuit,
            node_map,
            instance_node_map,
            match kind {
                SubcircuitPassiveKind::Resistor => PassiveKind::Resistor,
                SubcircuitPassiveKind::Capacitor => PassiveKind::Capacitor,
                SubcircuitPassiveKind::Inductor => PassiveKind::Inductor,
            },
        ),
        SubcircuitBodyKind::VoltageSource => {
            let prefixed_name = format!("{instance_name}.{}", body_element.name);
            let node_p = subcircuit_node(
                fields[1],
                instance_name,
                circuit,
                node_map,
                instance_node_map,
            );
            let node_n = subcircuit_node(
                fields[2],
                instance_name,
                circuit,
                node_map,
                instance_node_map,
            );
            let source = source_signal_from_fields(&fields[3..], params);
            let mut voltage_source =
                VoltageSource::dc(&prefixed_name, node_p, node_n, source.dc_value);
            voltage_source.ac_magnitude = source.ac_magnitude;
            voltage_source.ac_phase = source.ac_phase;
            voltage_source.waveform = source.waveform;
            circuit.add_element(Box::new(voltage_source));
        }
        SubcircuitBodyKind::CurrentSource => {
            let prefixed_name = format!("{instance_name}.{}", body_element.name);
            let node_p = subcircuit_node(
                fields[1],
                instance_name,
                circuit,
                node_map,
                instance_node_map,
            );
            let node_n = subcircuit_node(
                fields[2],
                instance_name,
                circuit,
                node_map,
                instance_node_map,
            );
            let source = source_signal_from_fields(&fields[3..], params);
            let mut current_source =
                CurrentSource::new(&prefixed_name, node_p, node_n, source.dc_value);
            current_source.ac_magnitude = source.ac_magnitude;
            current_source.ac_phase = source.ac_phase;
            current_source.waveform = source.waveform;
            circuit.add_element(Box::new(current_source));
        }
        SubcircuitBodyKind::BehavioralSource => {
            let prefixed_name = format!("{instance_name}.{}", body_element.name);
            let prefixed_fields = std::iter::once(prefixed_name.as_str())
                .chain(fields.iter().skip(1).copied())
                .collect::<Vec<_>>();
            let _ = assemble_behavioral_source(&prefixed_fields, params, circuit, node_map);
        }
        SubcircuitBodyKind::Bjt => add_subcircuit_bjt(
            instance_name,
            &format!("{instance_name}.{}", body_element.name),
            &fields,
            model_registry,
            circuit,
            node_map,
            instance_node_map,
        )?,
        SubcircuitBodyKind::Mosfet => add_subcircuit_mosfet(
            instance_name,
            &format!("{instance_name}.{}", body_element.name),
            &fields,
            model_registry,
            params,
            circuit,
            node_map,
            instance_node_map,
        )?,
        SubcircuitBodyKind::Unsupported { designator } => {
            return Err(SpicError::Circuit(format!(
                "subcircuit element '{}' with designator '{designator}' is not directly assembled yet",
                body_element.name
            )));
        }
    }
    Ok(())
}

fn add_subcircuit_passive(
    instance_name: &str,
    name: &str,
    fields: &[&str],
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    instance_node_map: &mut HashMap<String, usize>,
    kind: PassiveKind,
) {
    let node_p = subcircuit_node(
        fields[1],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let node_n = subcircuit_node(
        fields[2],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let value = crate::parser::NetlistParser::parse_passive_value(fields, params);
    match kind {
        PassiveKind::Resistor => {
            circuit.add_element(Box::new(Resistor::new(name, node_p, node_n, value)))
        }
        PassiveKind::Capacitor => {
            circuit.add_element(Box::new(Capacitor::new(name, node_p, node_n, value)))
        }
        PassiveKind::Inductor => {
            circuit.add_element(Box::new(Inductor::new(name, node_p, node_n, value)))
        }
    };
}

fn add_subcircuit_bjt(
    instance_name: &str,
    name: &str,
    fields: &[&str],
    model_registry: &ModelRegistry<'_>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    instance_node_map: &mut HashMap<String, usize>,
) -> Result<()> {
    let node_c = subcircuit_node(
        fields[1],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let node_b = subcircuit_node(
        fields[2],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let node_e = subcircuit_node(
        fields[3],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let (substrate_name, model_name) = if fields.len() >= 6 {
        (fields[4], fields[5])
    } else {
        ("0", fields[4])
    };
    let node_substrate = subcircuit_node(
        substrate_name,
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let mut bjt = BJT::new(name, node_c, node_b, node_e, node_substrate);
    if let Ok(model) = model_registry.bjt_model(model_name) {
        bjt.model = model;
    }
    circuit.add_element(Box::new(bjt));
    Ok(())
}

fn add_subcircuit_mosfet(
    instance_name: &str,
    name: &str,
    fields: &[&str],
    model_registry: &ModelRegistry<'_>,
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    instance_node_map: &mut HashMap<String, usize>,
) -> Result<()> {
    let node_d = subcircuit_node(
        fields[1],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let node_g = subcircuit_node(
        fields[2],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let node_s = subcircuit_node(
        fields[3],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let node_b = subcircuit_node(
        fields[4],
        instance_name,
        circuit,
        node_map,
        instance_node_map,
    );
    let model_name = fields[5];
    let mut mosfet = Mosfet::new(name, node_d, node_g, node_s, node_b);
    if let Ok(model) = model_registry.mosfet_model(model_name) {
        mosfet.model = model;
    }
    for (parameter, value) in crate::parser::NetlistParser::parse_assignments(&fields[6..], params)
    {
        match parameter.as_str() {
            "W" => mosfet.model.width = value,
            "L" => mosfet.model.length = value,
            _ => {}
        }
    }
    circuit.add_element(Box::new(mosfet));
    Ok(())
}

fn subcircuit_node(
    name: &str,
    instance_name: &str,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    instance_node_map: &mut HashMap<String, usize>,
) -> usize {
    if let Some(node_index) = instance_node_map.get(name) {
        return *node_index;
    }
    let scoped_name = format!("{instance_name}.{name}");
    let node_index = nodes::get_or_create_node(circuit, node_map, &scoped_name);
    instance_node_map.insert(name.to_string(), node_index);
    node_index
}
