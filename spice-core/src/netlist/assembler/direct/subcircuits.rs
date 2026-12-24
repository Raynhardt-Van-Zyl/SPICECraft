use super::super::{
    behavioral::BehavioralSignal, models::ModelRegistry, unsupported_transmission_line,
};
use crate::{
    circuit::{
        elements::{Mosfet, CCCS, CCVS, VCCS, VCVS},
        Circuit,
    },
    netlist::{
        fault::Checked,
        subcircuit::{parameters::Scope, InstanceScope, ScopeNames, SubcircuitLibrary},
        ComponentSpec, SubcircuitBodyKind, SubcircuitBodySpec,
    },
    parser::{parser::types::SourceSpec, NetlistParser},
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) fn assemble_typed_subcircuit_instance(
    component: &ComponentSpec,
    subcircuit_library: &SubcircuitLibrary<'_>,
    globals: &ModelRegistry<'_>,
    locals: &HashMap<&str, ModelRegistry<'_>>,
    parameters: &mut Scope,
    circuit: &mut Circuit,
    names: &mut ScopeNames,
) -> Checked<()> {
    subcircuit_library.expand_instance(
        component,
        parameters,
        names,
        |scope, parameters, element| {
            let models = scope.models.clone();
            let instance = models.as_ref().map(|models| globals.with_locals(models));
            let model_registry = instance
                .as_ref()
                .or_else(|| locals.get(scope.definition.name.as_str()))
                .unwrap_or(globals);
            SubcircuitAssembler {
                model_registry,
                params: parameters.values(),
                circuit,
            }
            .add_element(scope, element)
        },
    )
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
    ) -> Checked<()> {
        let name = scope.element_name(&element.name);
        let fields = element
            .fields
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();

        if let Some(signal) = BehavioralSignal::polynomial(&fields, self.params) {
            return Ok(self.add_polynomial(scope, &name, &fields, signal?)?);
        }
        match element.kind {
            SubcircuitBodyKind::Passive(kind) => {
                let [node_p, node_n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                kind.add_card(
                    self.circuit,
                    &name,
                    (node_p, node_n),
                    &fields,
                    self.params,
                    self.model_registry,
                )?;
            }
            SubcircuitBodyKind::VoltageSource => {
                let [p, n] = self.bind_nodes(scope, [fields[1], fields[2]]);
                let signal = self.independent_signal(&name, &fields[3..])?;
                let source = signal.into_voltage_source(&name, p, n)?;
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
                let [cp, cn] = [&sense.fields[1], &sense.fields[2]]
                    .map(|pin| self.circuit.reserve_node_index(&scope.sense_node_name(pin)));
                // MNA resolves named branches simultaneously. Check only the B
                // output kind here, leaving its expression to normal assembly.
                if sense.kind == SubcircuitBodyKind::BehavioralSource {
                    let (is_current, _) =
                        BehavioralSignal::split_assignment(&sense.fields[3..].join(" "));
                    if is_current {
                        return Err(SpicError::Circuit(format!(
                            "subcircuit element '{name}' cannot sense behavioral current source '{branch}'"
                        ))
                        .into());
                    }
                }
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
                let current_source = source.into_current_source(&name, node_p, node_n)?;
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
                let payload = NetlistParser::jfet_instance(&name, &fields[4..], self.params)
                    .map_err(|err| SpicError::Circuit(err.to_string()))?;
                let nodes = self.bind_nodes(scope, [fields[1], fields[2], fields[3]]);
                let jfet = self.model_registry.jfet(&name, nodes, &payload)?;
                self.circuit.add_element(Box::new(jfet));
            }
            SubcircuitBodyKind::Bjt => self.add_bjt(scope, &name, &fields)?,
            SubcircuitBodyKind::Mosfet => self.add_mosfet(scope, &name, &fields)?,
            SubcircuitBodyKind::SubcircuitInstance => {
                unreachable!("the library expands subcircuit calls before emitting elements");
            }
            SubcircuitBodyKind::Unsupported { designator: 'S' } => {
                let nodes = self.bind_nodes(scope, [fields[1], fields[2], fields[3], fields[4]]);
                let model = self.model_registry.switch_model(fields[5])?;
                let initially_on = NetlistParser::switch_starts_on(&fields, 6);
                self.circuit
                    .add_element(model.voltage_controlled(&name, nodes, initially_on)?);
            }
            SubcircuitBodyKind::Unsupported { designator: 'W' } => {
                let nodes = self.bind_nodes(scope, [fields[1], fields[2]]);
                let sense = scope.control_branch(fields[3], &name)?;
                let branch = scope.element_name(&sense.name);
                let model = self.model_registry.switch_model(fields[4])?;
                let initially_on = NetlistParser::switch_starts_on(&fields, 5);
                self.circuit.add_element(model.current_controlled(
                    &name,
                    nodes,
                    &branch,
                    initially_on,
                )?);
            }
            SubcircuitBodyKind::Unsupported {
                designator: 'T' | 'O',
            } => return Err(unsupported_transmission_line(&name).into()),
            SubcircuitBodyKind::Unsupported { designator } => {
                return Err(SpicError::Circuit(format!(
                    "subcircuit element '{name}' with designator '{designator}' is not directly assembled yet"
                ))
                .into());
            }
        }
        Ok(())
    }

    fn add_polynomial(
        &mut self,
        scope: &mut InstanceScope,
        name: &str,
        fields: &[&str],
        mut signal: BehavioralSignal,
    ) -> Result<()> {
        let nodes = self.bind_nodes(scope, [fields[1], fields[2]]);
        for branch in signal.branches() {
            scope.control_branch(&branch, name)?;
        }
        let branch_prefix = scope.element_name("");
        signal.bind_references(
            |node| scope.node_name(node),
            |branch| format!("{branch_prefix}{branch}"),
        );
        signal.add_to_circuit(name, nodes, self.params, self.circuit);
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

    fn add_bjt(&mut self, scope: &mut InstanceScope, name: &str, fields: &[&str]) -> Checked<()> {
        let (substrate, model_name) = if fields.len() >= 6 {
            (fields[4], fields[5])
        } else {
            ("0", fields[4])
        };
        let nodes = self.bind_nodes(scope, [fields[1], fields[2], fields[3], substrate]);
        let bjt = self.model_registry.bipolar(name, nodes, Some(model_name))?;
        self.circuit.add_element(bjt);
        Ok(())
    }

    fn add_mosfet(
        &mut self,
        scope: &mut InstanceScope,
        name: &str,
        fields: &[&str],
    ) -> Checked<()> {
        let [drain, gate, source, body] =
            self.bind_nodes(scope, [fields[1], fields[2], fields[3], fields[4]]);
        let mut mosfet = Mosfet::new(name, drain, gate, source, body);
        let parameters = NetlistParser::mosfet_instance(name, &fields[6..], self.params)
            .map_err(|err| SpicError::Circuit(err.to_string()))?;
        mosfet.model = self
            .model_registry
            .mosfet_model(name, fields[5], &parameters)?;
        self.circuit.add_element(Box::new(mosfet));
        Ok(())
    }
}
