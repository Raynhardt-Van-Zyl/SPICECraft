use super::super::{behavioral::BehavioralSignal, models::ModelRegistry};
use crate::{
    circuit::{
        elements::{
            Capacitor, CurrentSource, Inductor, Mosfet, Resistor, VoltageSource, BJT, CCCS, CCVS,
            JFET, VCCS, VCVS,
        },
        Circuit,
    },
    netlist::{
        subcircuit::{InstanceScope, ScopeNames, SubcircuitLibrary},
        ComponentSpec, SubcircuitBodyKind, SubcircuitBodySpec, SubcircuitPassiveKind,
    },
    parser::{parser::types::SourceSpec, NetlistParser},
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) fn assemble_typed_subcircuit_instance(
    component: &ComponentSpec,
    subcircuit_library: &SubcircuitLibrary<'_>,
    model_registry: &ModelRegistry<'_>,
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    names: &mut ScopeNames,
) -> Result<()> {
    let mut assembler = SubcircuitAssembler {
        model_registry,
        params,
        circuit,
    };
    subcircuit_library.expand_instance(component, names, |scope, element| {
        assembler.add_element(scope, element)
    })
}

struct SubcircuitAssembler<'a, 'document> {
    model_registry: &'a ModelRegistry<'document>,
    params: &'a HashMap<String, f64>,
    circuit: &'a mut Circuit,
}

impl SubcircuitAssembler<'_, '_> {
    fn add_element(
        &mut self,
        scope: &mut InstanceScope,
        element: &SubcircuitBodySpec,
    ) -> Result<()> {
        let name = scope.element_name(&element.name);
        let fields = element
            .fields
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();

        match element.kind {
            SubcircuitBodyKind::Passive(kind) => {
                let [node_p, node_n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                let value =
                    NetlistParser::parse_passive_value(&fields, self.params).map_err(|err| {
                        SpicError::Circuit(format!("subcircuit element '{name}': {err}"))
                    })?;
                let passive: Box<dyn crate::circuit::Element> = match kind {
                    SubcircuitPassiveKind::Resistor => {
                        Box::new(Resistor::new(&name, node_p, node_n, value))
                    }
                    SubcircuitPassiveKind::Capacitor => {
                        Box::new(Capacitor::new(&name, node_p, node_n, value))
                    }
                    SubcircuitPassiveKind::Inductor => {
                        Box::new(Inductor::new(&name, node_p, node_n, value))
                    }
                };
                self.circuit.add_element(passive);
            }
            SubcircuitBodyKind::VoltageSource => {
                let [p, n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                let signal = self.independent_signal(&name, &fields[3..])?;
                let mut source = VoltageSource::dc(name, p, n, signal.dc_value);
                source.ac_magnitude = signal.ac_magnitude;
                source.ac_phase = signal.ac_phase;
                source.waveform = signal.waveform;
                self.circuit.add_element(Box::new(source));
            }
            SubcircuitBodyKind::VoltageControlledVoltageSource
            | SubcircuitBodyKind::VoltageControlledCurrentSource => {
                let gain = NetlistParser::parse_controlled_gain(&fields, 5, self.params).map_err(
                    |err| SpicError::Circuit(format!("subcircuit element '{name}': {err}")),
                )?;
                let [p, n, cp, cn] =
                    self.bind_nodes(scope, [fields[1], fields[2], fields[3], fields[4]]);
                if element.kind == SubcircuitBodyKind::VoltageControlledVoltageSource {
                    self.circuit
                        .add_element(Box::new(VCVS::new(name, p, n, cp, cn, gain)));
                } else {
                    self.circuit
                        .add_element(Box::new(VCCS::new(name, p, n, cp, cn, gain)));
                }
            }
            SubcircuitBodyKind::CurrentControlledCurrentSource
            | SubcircuitBodyKind::CurrentControlledVoltageSource => {
                let gain = NetlistParser::parse_controlled_gain(&fields, 4, self.params).map_err(
                    |err| SpicError::Circuit(format!("subcircuit element '{name}': {err}")),
                )?;
                let [p, n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                let sense = scope.control_branch(fields[3], &name)?;
                let branch = scope.element_name(&sense.name);
                let [cp, cn] = self.bind_nodes(scope, [&sense.fields[1], &sense.fields[2]]);
                // MNA resolves named E/H branches simultaneously, so do not
                // follow an H chain here. Only a V card has an independent signal.
                let signal = if sense.kind == SubcircuitBodyKind::VoltageSource {
                    let operands = sense.fields[3..]
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>();
                    Some(self.independent_signal(&branch, &operands)?)
                } else {
                    None
                };
                if element.kind == SubcircuitBodyKind::CurrentControlledCurrentSource {
                    let mut controlled =
                        CCCS::new(name, p, n, cp, gain).with_sense_source_name(branch);
                    controlled.sense_node_n = cn;
                    if let Some(signal) = signal {
                        controlled.sense_voltage = signal.dc_value;
                        controlled.sense_waveform = signal.waveform;
                    }
                    self.circuit.add_element(Box::new(controlled));
                } else {
                    let mut controlled =
                        CCVS::new(name, p, n, cp, gain).with_sense_source_name(branch);
                    controlled.sense_node_n = cn;
                    if let Some(signal) = signal {
                        controlled.sense_voltage = signal.dc_value;
                        controlled.sense_waveform = signal.waveform;
                    }
                    self.circuit.add_element(Box::new(controlled));
                }
            }
            SubcircuitBodyKind::CurrentSource => {
                let [node_p, node_n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                let source = self.independent_signal(&name, &fields[3..])?;
                let mut current_source = CurrentSource::new(&name, node_p, node_n, source.dc_value);
                current_source.ac_magnitude = source.ac_magnitude;
                current_source.ac_phase = source.ac_phase;
                current_source.waveform = source.waveform;
                self.circuit.add_element(Box::new(current_source));
            }
            SubcircuitBodyKind::BehavioralSource => {
                let mut signal =
                    BehavioralSignal::parse(&fields[3..], self.params).map_err(|error| {
                        SpicError::Circuit(format!("subcircuit element '{name}': {error}"))
                    })?;
                let nodes = self.bind_nodes(scope, [fields[1], fields[2]]);
                let branch_prefix = scope.element_name("");
                signal.bind_references(
                    |node| scope.node_name(node),
                    |branch| format!("{branch_prefix}{branch}"),
                );
                signal.add_to_circuit(&name, nodes, self.params, self.circuit);
            }
            SubcircuitBodyKind::Diode => {
                let [p, n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                let model = self.model_registry.diode_instance_model_name(&fields[3..]);
                let diode = self.model_registry.diode(&name, p, n, model.as_deref())?;
                self.circuit.add_element(Box::new(diode));
            }
            SubcircuitBodyKind::Jfet => {
                let model = NetlistParser::jfet_instance_model(&name, &fields[4..], self.params)
                    .map_err(|err| SpicError::Circuit(err.to_string()))?;
                let [d, g, s] = self.bind_nodes(scope, [fields[1], fields[2], fields[3]]);
                let mut jfet = JFET::new(&name, d, g, s);
                jfet.model = self.model_registry.jfet_model(&name, model.as_deref())?;
                self.circuit.add_element(Box::new(jfet));
            }
            SubcircuitBodyKind::Bjt => self.add_bjt(scope, &name, &fields)?,
            SubcircuitBodyKind::Mosfet => self.add_mosfet(scope, &name, &fields)?,
            SubcircuitBodyKind::SubcircuitInstance => {
                unreachable!("the library expands subcircuit calls before emitting elements");
            }
            SubcircuitBodyKind::Unsupported { designator } => {
                return Err(SpicError::Circuit(format!(
                    "subcircuit element '{name}' with designator '{designator}' is not directly assembled yet"
                )));
            }
        }
        Ok(())
    }

    fn independent_signal(&self, name: &str, operands: &[&str]) -> Result<SourceSpec> {
        NetlistParser::parse_independent_source(operands, self.params)
            .map_err(|err| SpicError::Circuit(format!("subcircuit element '{name}': {err}")))
    }

    fn bind_nodes<const N: usize>(
        &mut self,
        scope: &mut InstanceScope,
        names: [&str; N],
    ) -> [usize; N] {
        names.map(|name| {
            let bound_name = scope.node_name(name);
            self.circuit.get_or_create_node(&bound_name)
        })
    }

    fn add_bjt(&mut self, scope: &mut InstanceScope, name: &str, fields: &[&str]) -> Result<()> {
        let (substrate, model_name) = if fields.len() >= 6 {
            (fields[4], fields[5])
        } else {
            ("0", fields[4])
        };
        let [collector, base, emitter, substrate] =
            self.bind_nodes(scope, [fields[1], fields[2], fields[3], substrate]);
        let mut bjt = BJT::new(name, collector, base, emitter, substrate);
        bjt.model = self.model_registry.bjt_model(model_name)?;
        self.circuit.add_element(Box::new(bjt));
        Ok(())
    }

    fn add_mosfet(&mut self, scope: &mut InstanceScope, name: &str, fields: &[&str]) -> Result<()> {
        let [drain, gate, source, body] =
            self.bind_nodes(scope, [fields[1], fields[2], fields[3], fields[4]]);
        let mut mosfet = Mosfet::new(name, drain, gate, source, body);
        let parameters = NetlistParser::parse_assignments(&fields[6..], self.params)
            .into_iter()
            .collect();
        mosfet.model = self
            .model_registry
            .mosfet_model(name, fields[5], &parameters)?;
        self.circuit.add_element(Box::new(mosfet));
        Ok(())
    }
}
