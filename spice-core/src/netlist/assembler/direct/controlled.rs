use super::nodes::{get_or_create_node, two_terminal_nodes};
use crate::{
    circuit::{
        elements::{SourceWaveform, CCCS, CCVS, VCCS, VCVS},
        Circuit,
    },
    Result,
};
use std::collections::HashMap;

pub(super) enum VoltageControlledKind {
    VoltageSource,
    CurrentSource,
}

pub(super) fn add_voltage_controlled_source(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    component: &crate::netlist::ComponentSpec,
    control_positive: &str,
    control_negative: &str,
    gain: f64,
    kind: VoltageControlledKind,
) -> Result<()> {
    let name = component.name.as_str();
    let pins = &component.pins;
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let control_p = get_or_create_node(circuit, node_map, control_positive);
    let control_n = get_or_create_node(circuit, node_map, control_negative);
    match kind {
        VoltageControlledKind::VoltageSource => circuit.add_element(Box::new(VCVS::new(
            name, node_p, node_n, control_p, control_n, gain,
        ))),
        VoltageControlledKind::CurrentSource => circuit.add_element(Box::new(VCCS::new(
            name, node_p, node_n, control_p, control_n, gain,
        ))),
    };
    Ok(())
}

pub(super) enum CurrentControlledKind {
    VoltageSource,
    CurrentSource,
}

#[derive(Clone)]
pub(super) struct CurrentSenseSource {
    pub(super) node_p: usize,
    pub(super) node_n: usize,
    pub(super) dc_value: f64,
    pub(super) waveform: Option<SourceWaveform>,
    pub(super) resistance: f64,
}

pub(super) fn add_current_controlled_source(
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
    component: &crate::netlist::ComponentSpec,
    source_name: &str,
    gain: f64,
    sense_source: Option<CurrentSenseSource>,
    kind: CurrentControlledKind,
) -> Result<()> {
    let name = component.name.as_str();
    let pins = &component.pins;
    let (node_p, node_n) = two_terminal_nodes(circuit, node_map, pins)?;
    let sense_key = source_name.to_uppercase();
    match kind {
        CurrentControlledKind::VoltageSource => {
            let mut source =
                CCVS::new(name, node_p, node_n, 0, gain).with_sense_source_name(&sense_key);
            if let Some(sense_source) = sense_source {
                source = source.with_sense_source(
                    sense_source.node_p,
                    sense_source.node_n,
                    sense_source.dc_value,
                    sense_source.waveform,
                    sense_source.resistance,
                );
            }
            circuit.add_element(Box::new(source));
        }
        CurrentControlledKind::CurrentSource => {
            let mut source =
                CCCS::new(name, node_p, node_n, 0, gain).with_sense_source_name(&sense_key);
            if let Some(sense_source) = sense_source {
                source = source.with_sense_source(
                    sense_source.node_p,
                    sense_source.node_n,
                    sense_source.dc_value,
                    sense_source.waveform,
                    sense_source.resistance,
                );
            }
            circuit.add_element(Box::new(source));
        }
    };
    Ok(())
}
