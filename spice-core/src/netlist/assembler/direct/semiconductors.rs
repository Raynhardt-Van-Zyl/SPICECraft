use super::nodes::{get_or_create_node, two_terminal_nodes};
use crate::{
    circuit::{
        elements::{Diode, Mosfet, BJT, JFET},
        Circuit,
    },
    netlist::assembler::models::ModelRegistry,
    Result,
};
use std::collections::HashMap;

pub(super) fn add_diode(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    model_registry: &ModelRegistry<'_>,
    name: &str,
    pins: &[String],
    model_name: Option<&str>,
) -> Result<()> {
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let diode = if let Some(model_name) = model_name {
        if let Ok(model) = model_registry.diode_model(model_name) {
            Diode::with_params(
                name,
                node_p,
                node_n,
                model.saturation_current,
                model.thermal_voltage,
                model.emission_coefficient,
                model.series_resistance,
            )
        } else {
            Diode::new(name, node_p, node_n)
        }
    } else {
        Diode::new(name, node_p, node_n)
    };
    circuit.add_element(Box::new(diode));
    Ok(())
}

pub(super) fn add_mosfet(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    model_registry: &ModelRegistry<'_>,
    name: &str,
    pins: &[String],
    model_name: &str,
    parameters: &HashMap<String, f64>,
) -> Result<()> {
    if pins.len() < 4 {
        return Err(crate::SpicError::Circuit(
            "MOSFET component requires four pins".to_string(),
        ));
    }
    let node_d = get_or_create_node(circuit, node_map, &pins[0]);
    let node_g = get_or_create_node(circuit, node_map, &pins[1]);
    let node_s = get_or_create_node(circuit, node_map, &pins[2]);
    let node_b = get_or_create_node(circuit, node_map, &pins[3]);
    let mut mosfet = Mosfet::new(name, node_d, node_g, node_s, node_b);
    if let Ok(model) = model_registry.mosfet_model(model_name) {
        mosfet.model = model;
    }
    if let Some(width) = model_parameter(parameters, "W") {
        mosfet.model.width = width;
    }
    if let Some(length) = model_parameter(parameters, "L") {
        mosfet.model.length = length;
    }
    circuit.add_element(Box::new(mosfet));
    Ok(())
}

pub(super) fn add_bjt(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    model_registry: &ModelRegistry<'_>,
    name: &str,
    pins: &[String],
    substrate: &str,
    model_name: Option<&str>,
) -> Result<()> {
    if pins.len() < 3 {
        return Err(crate::SpicError::Circuit(
            "BJT component requires collector, base, and emitter pins".to_string(),
        ));
    }
    let node_c = get_or_create_node(circuit, node_map, &pins[0]);
    let node_b = get_or_create_node(circuit, node_map, &pins[1]);
    let node_e = get_or_create_node(circuit, node_map, &pins[2]);
    let node_substrate = get_or_create_node(circuit, node_map, substrate);
    let mut bjt = BJT::new(name, node_c, node_b, node_e, node_substrate);
    if let Some(model_name) = model_name {
        if let Ok(model) = model_registry.bjt_model(model_name) {
            bjt.model = model;
        }
    }
    circuit.add_element(Box::new(bjt));
    Ok(())
}

pub(super) fn add_jfet(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    model_registry: &ModelRegistry<'_>,
    name: &str,
    pins: &[String],
    model_name: Option<&str>,
) -> Result<()> {
    if pins.len() < 3 {
        return Err(crate::SpicError::Circuit(
            "JFET component requires drain, gate, and source pins".to_string(),
        ));
    }
    let node_d = get_or_create_node(circuit, node_map, &pins[0]);
    let node_g = get_or_create_node(circuit, node_map, &pins[1]);
    let node_s = get_or_create_node(circuit, node_map, &pins[2]);
    let mut jfet = JFET::new(name, node_d, node_g, node_s);
    if let Some(model_name) = model_name {
        if let Ok(model) = model_registry.jfet_model(model_name) {
            jfet.model = model;
        }
    }
    circuit.add_element(Box::new(jfet));
    Ok(())
}

fn model_parameter(parameters: &HashMap<String, f64>, name: &str) -> Option<f64> {
    parameters
        .get(name)
        .or_else(|| parameters.get(&name.to_ascii_lowercase()))
        .copied()
}
