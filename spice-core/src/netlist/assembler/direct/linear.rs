use super::nodes::two_terminal_nodes;
use crate::{
    circuit::{
        elements::{Capacitor, CurrentSource, Inductor, Resistor, VoltageSource},
        Circuit,
    },
    netlist::SourceSignal,
    Result,
};
use std::collections::HashMap;

pub(super) enum PassiveKind {
    Resistor,
    Capacitor,
    Inductor,
}

pub(super) fn add_two_terminal_passive(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    name: &str,
    pins: &[String],
    value: f64,
    passive_kind: PassiveKind,
) -> Result<()> {
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    match passive_kind {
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
    Ok(())
}

pub(super) fn add_voltage_source(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    name: &str,
    pins: &[String],
    signal: &SourceSignal,
) -> Result<()> {
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let mut source = VoltageSource::dc(name, node_p, node_n, signal.dc_value);
    source.ac_magnitude = signal.ac_magnitude;
    source.ac_phase = signal.ac_phase;
    source.waveform = signal.waveform.clone();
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
    let mut source = CurrentSource::new(name, node_p, node_n, signal.dc_value);
    source.ac_magnitude = signal.ac_magnitude;
    source.ac_phase = signal.ac_phase;
    source.waveform = signal.waveform.clone();
    circuit.add_element(Box::new(source));
    Ok(())
}
