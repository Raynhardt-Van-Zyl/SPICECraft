mod controlled;
mod linear;
mod nodes;
mod semiconductors;
mod subcircuits;
mod switches;
mod transmission;

use self::{
    controlled::{
        add_current_controlled_source, add_voltage_controlled_source, CurrentControlledKind,
        CurrentSenseSource, VoltageControlledKind,
    },
    linear::{add_current_source, add_voltage_source},
    semiconductors::{add_bjt, add_diode, add_jfet, add_mosfet},
    switches::{add_current_controlled_switch, add_voltage_controlled_switch},
    transmission::{add_lossless_transmission_line, add_lossy_transmission_line},
};
use super::{
    behavioral::assemble_behavioral_source, models::ModelRegistry, mutual::Couplings,
    AssemblyResult,
};
use crate::{
    circuit::{elements::Resistor, Circuit},
    netlist::{
        parameter_sweep::TrialValues,
        subcircuit::{parameters::Scope, ComponentOrigin, ScopeNames, SubcircuitLibrary},
        ComponentKind, ComponentPayload, ComponentSpec, ControlSpec, LossyLineParams,
        NetlistDocument, SubcircuitPassiveKind as PassiveKind, SwitchControlSpec,
    },
    parser::NetlistParser,
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) fn assemble_typed_document(
    document: &NetlistDocument,
    trial: Option<&TrialValues>,
) -> Option<Result<AssemblyResult>> {
    if document.components.is_empty() {
        return None;
    }
    let mut circuit = Circuit::for_netlist(if document.title.is_empty() {
        "flattened"
    } else {
        &document.title
    });
    let mut node_map = HashMap::new();
    node_map.insert("0".to_string(), 0);
    circuit.get_or_create_node("0");
    let temperature_c = trial.map_or(document.temperature_c, |values| values.temperature_c);
    let models = trial
        .and_then(|values| values.models.as_deref())
        .unwrap_or(&document.models);
    let model_registry = ModelRegistry::from_specs(models, temperature_c);
    let subcircuit_library = match SubcircuitLibrary::from_specs(&document.subcircuits) {
        Ok(library) => library,
        Err(error) => return Some(Err(error)),
    };
    let local_models = document
        .subcircuits
        .iter()
        .filter(|definition| !definition.models.is_empty())
        .map(|definition| {
            (
                definition.name.as_str(),
                model_registry.with_locals(&definition.models),
            )
        })
        .collect();
    // Forward references and device construction must see the same trial
    // values. Keep document indices stable for prepared behavioral sources.
    let components = || {
        document
            .components
            .iter()
            .enumerate()
            .map(|(index, component)| {
                let payload = trial
                    .and_then(|values| values.overrides.get(&index))
                    .unwrap_or(&component.payload);
                (index, component, payload)
            })
    };
    let mut couplings =
        Couplings::new(components().map(|(_, component, payload)| (component, payload)));
    let voltage_sources = collect_voltage_sources(components(), &mut circuit);
    let has_instances = document
        .components
        .iter()
        .any(|component| component.kind == ComponentKind::SubcircuitInstance);
    let mut scope_names = ScopeNames::default();
    let params = trial.map_or(&document.parameters.scalars, |values| &values.params);
    let mut shared_params = Scope::new(if has_instances {
        params.clone()
    } else {
        HashMap::new()
    });

    for (index, component, payload) in components() {
        let first_element = circuit.elements().len();
        // Edited typed documents can bypass the netlist scalar parser.
        if let ComponentPayload::ControlledSource { gain: value, .. } = payload {
            if !value.is_finite() {
                return Some(Err(SpicError::Circuit(format!(
                    "component '{}' requires a finite value",
                    component.name
                ))));
            }
        }
        let result = match (&component.kind, payload) {
            (ComponentKind::Resistor, ComponentPayload::TemperatureResistor(spec)) => {
                nodes::two_terminal_nodes(&mut circuit, &mut node_map, &component.pins)
                    .and_then(|nodes| model_registry.resistor(&component.name, nodes, spec))
                    .map(|resistor| {
                        circuit.add_element(Box::new(resistor));
                    })
            }
            (
                ComponentKind::Resistor | ComponentKind::Capacitor | ComponentKind::Inductor,
                ComponentPayload::Passive { value }
                | ComponentPayload::InitializedPassive { value, .. },
            ) => {
                let kind = match component.kind {
                    ComponentKind::Resistor => PassiveKind::Resistor,
                    ComponentKind::Capacitor => PassiveKind::Capacitor,
                    _ => PassiveKind::Inductor,
                };
                let initial = match payload {
                    ComponentPayload::InitializedPassive {
                        initial_condition, ..
                    } => Some(*initial_condition),
                    _ => None,
                };
                nodes::two_terminal_nodes(&mut circuit, &mut node_map, &component.pins).and_then(
                    |nodes| {
                        kind.add_to_circuit(&mut circuit, &component.name, nodes, (*value, initial))
                    },
                )
            }
            (ComponentKind::VoltageSource, ComponentPayload::IndependentSource { signal }) => {
                add_voltage_source(
                    &mut circuit,
                    &mut node_map,
                    &component.name,
                    &component.pins,
                    signal,
                )
            }
            (ComponentKind::CurrentSource, ComponentPayload::IndependentSource { signal }) => {
                add_current_source(
                    &mut circuit,
                    &mut node_map,
                    &component.name,
                    &component.pins,
                    signal,
                )
            }
            (
                ComponentKind::VoltageControlledVoltageSource,
                ComponentPayload::ControlledSource {
                    control: ControlSpec::Voltage { positive, negative },
                    gain,
                },
            ) => add_voltage_controlled_source(
                &mut circuit,
                &mut node_map,
                component,
                positive,
                negative,
                *gain,
                VoltageControlledKind::VoltageSource,
            ),
            (
                ComponentKind::VoltageControlledCurrentSource,
                ComponentPayload::ControlledSource {
                    control: ControlSpec::Voltage { positive, negative },
                    gain,
                },
            ) => add_voltage_controlled_source(
                &mut circuit,
                &mut node_map,
                component,
                positive,
                negative,
                *gain,
                VoltageControlledKind::CurrentSource,
            ),
            (
                ComponentKind::CurrentControlledCurrentSource,
                ComponentPayload::ControlledSource {
                    control: ControlSpec::Current { source },
                    gain,
                },
            ) => add_current_controlled_source(
                &mut circuit,
                &mut node_map,
                component,
                source,
                *gain,
                voltage_sources.get(&source.to_uppercase()).cloned(),
                CurrentControlledKind::CurrentSource,
            ),
            (
                ComponentKind::CurrentControlledVoltageSource,
                ComponentPayload::ControlledSource {
                    control: ControlSpec::Current { source },
                    gain,
                },
            ) => add_current_controlled_source(
                &mut circuit,
                &mut node_map,
                component,
                source,
                *gain,
                voltage_sources.get(&source.to_uppercase()).cloned(),
                CurrentControlledKind::VoltageSource,
            ),
            (
                ComponentKind::VoltageControlledSwitch,
                ComponentPayload::Switch {
                    model,
                    control: SwitchControlSpec::Voltage { positive, negative },
                }
                | ComponentPayload::InitiallyOnSwitch {
                    model,
                    control: SwitchControlSpec::Voltage { positive, negative },
                },
            ) => add_voltage_controlled_switch(
                &mut circuit,
                &mut node_map,
                &model_registry,
                component,
                [positive, negative],
                model,
                matches!(payload, ComponentPayload::InitiallyOnSwitch { .. }),
            ),
            (
                ComponentKind::CurrentControlledSwitch,
                ComponentPayload::Switch {
                    model,
                    control: SwitchControlSpec::Current { source },
                }
                | ComponentPayload::InitiallyOnSwitch {
                    model,
                    control: SwitchControlSpec::Current { source },
                },
            ) => add_current_controlled_switch(
                &mut circuit,
                &mut node_map,
                &model_registry,
                component,
                source,
                model,
                matches!(payload, ComponentPayload::InitiallyOnSwitch { .. }),
            ),
            (ComponentKind::Diode, ComponentPayload::Diode { model }) => add_diode(
                &mut circuit,
                &mut node_map,
                &model_registry,
                &component.name,
                &component.pins,
                model.as_deref(),
            ),
            (ComponentKind::Mosfet, ComponentPayload::Mosfet { model, parameters }) => add_mosfet(
                &mut circuit,
                &mut node_map,
                &model_registry,
                &component.name,
                &component.pins,
                model,
                parameters,
            ),
            (ComponentKind::Bjt, ComponentPayload::Bjt { substrate, model }) => add_bjt(
                &mut circuit,
                &mut node_map,
                &model_registry,
                &component.name,
                &component.pins,
                substrate,
                model.as_deref(),
            ),
            (
                ComponentKind::Jfet,
                payload @ (ComponentPayload::Jfet { .. } | ComponentPayload::ScaledJfet { .. }),
            ) => add_jfet(
                &mut circuit,
                &mut node_map,
                &model_registry,
                &component.name,
                &component.pins,
                payload,
            ),
            (
                ComponentKind::LosslessTransmissionLine,
                ComponentPayload::TransmissionLine {
                    characteristic_impedance: Some(characteristic_impedance),
                    delay,
                },
            ) => add_lossless_transmission_line(
                &mut circuit,
                &mut node_map,
                &component.name,
                &component.pins,
                *characteristic_impedance,
                delay.unwrap_or(1e-9),
            ),
            (
                ComponentKind::LossyTransmissionLine,
                ComponentPayload::LossyTransmissionLine {
                    resistance,
                    inductance,
                    conductance,
                    capacitance,
                    delay,
                    length,
                },
            ) => add_lossy_transmission_line(
                &mut circuit,
                &mut node_map,
                &component.name,
                &component.pins,
                LossyLineParams {
                    resistance: *resistance,
                    inductance: *inductance,
                    conductance: *conductance,
                    capacitance: *capacitance,
                    delay: *delay,
                    length: *length,
                },
            ),
            (
                ComponentKind::MutualInductor,
                ComponentPayload::MutualInductor {
                    primary,
                    secondary,
                    coupling,
                },
            ) => couplings.add(&mut circuit, &component.name, primary, secondary, *coupling),
            (
                ComponentKind::BehavioralSource
                | ComponentKind::VoltageControlledVoltageSource
                | ComponentKind::VoltageControlledCurrentSource
                | ComponentKind::CurrentControlledCurrentSource
                | ComponentKind::CurrentControlledVoltageSource,
                ComponentPayload::Raw,
            ) if is_expression_source(component) => {
                if let Some(values) = trial {
                    let Some(signal) = values.behavioral.get(&index) else {
                        return Some(Err(SpicError::Circuit(format!(
                            "missing prepared behavioral source '{}'",
                            component.name
                        ))));
                    };
                    nodes::two_terminal_nodes(&mut circuit, &mut node_map, &component.pins).map(
                        |(positive, negative)| {
                            signal.clone().add_to_circuit(
                                &component.name,
                                [positive, negative],
                                params,
                                &mut circuit,
                            );
                        },
                    )
                } else {
                    assemble_behavioral_source(
                        &raw_fields(component),
                        params,
                        &mut circuit,
                        &mut node_map,
                    )
                }
            }
            (ComponentKind::SubcircuitInstance, ComponentPayload::Raw) => {
                subcircuits::assemble_typed_subcircuit_instance(
                    component,
                    &subcircuit_library,
                    &model_registry,
                    &local_models,
                    &mut shared_params,
                    &mut circuit,
                    &mut scope_names,
                )
            }
            (ComponentKind::VoltageControlledSwitch, ComponentPayload::Raw)
                if component.raw_fields.len() >= 4 =>
            {
                model_registry
                    .switch_model(&component.raw_fields[3])
                    .and_then(|model| {
                        let (node_p, node_n) = nodes::two_terminal_nodes(
                            &mut circuit,
                            &mut node_map,
                            &component.pins,
                        )?;
                        circuit.add_element(Box::new(Resistor::new(
                            &component.name,
                            node_p,
                            node_n,
                            model.on_resistance,
                        )));
                        Ok(())
                    })
            }
            (
                ComponentKind::VoltageControlledSwitch | ComponentKind::CurrentControlledSwitch,
                ComponentPayload::Raw,
            ) => Err(SpicError::Circuit(format!(
                "incomplete switch '{}'",
                component.name
            ))),
            _ => Ok(()),
        };
        if let Err(err) = result {
            return Some(Err(err));
        }
        if has_instances && component.kind != ComponentKind::SubcircuitInstance {
            for element in &circuit.elements()[first_element..] {
                if let Err(err) =
                    scope_names.claim_component(element.get_name(), ComponentOrigin::Native)
                {
                    return Some(Err(err));
                }
            }
        }
    }
    // Subcircuit creation uses the circuit's interner directly. This map records the
    // separate set of names requested by native top-level devices, in either source order.
    if let Err(err) = scope_names.check_native_nodes(node_map.keys()) {
        return Some(Err(err));
    }

    // A legacy-only card must not hide an invalid typed device or hierarchy.
    if !components().all(|(_, component, payload)| supports_direct_assembly(component, payload)) {
        return None;
    }

    if let Some(celsius) = temperature_c {
        if let Err(error) = circuit.set_temperature(celsius) {
            return Some(Err(error));
        }
    }
    if let Err(error) = circuit.set_initial_voltages(&document.initial_voltages) {
        return Some(Err(error));
    }

    circuit.set_parameters(params.clone());
    Some(Ok(AssemblyResult {
        circuit,
        analyses: document.analyses.clone(),
        control_block: document.control_block.clone(),
    }))
}

fn collect_voltage_sources<'a>(
    components: impl Iterator<Item = (usize, &'a ComponentSpec, &'a ComponentPayload)>,
    circuit: &mut Circuit,
) -> HashMap<String, CurrentSenseSource> {
    components
        .filter_map(|(_, component, payload)| match (&component.kind, payload) {
            (ComponentKind::VoltageSource, ComponentPayload::IndependentSource { signal })
                if component.pins.len() >= 2 =>
            {
                let node_p = circuit.reserve_node_index(&component.pins[0]);
                let node_n = circuit.reserve_node_index(&component.pins[1]);
                Some((
                    component.name.to_uppercase(),
                    CurrentSenseSource {
                        node_p,
                        node_n,
                        dc_value: signal.dc_value,
                        waveform: signal.waveform.clone(),
                        resistance: 1e-6,
                    },
                ))
            }
            _ => None,
        })
        .collect()
}

/// A card whose value is an expression: a B source, or a `POLY` form of the
/// linear controlled sources.
fn is_expression_source(component: &ComponentSpec) -> bool {
    component.payload == ComponentPayload::Raw
        && (component.kind == ComponentKind::BehavioralSource
            || NetlistParser::is_polynomial(&raw_fields(component)))
}

fn raw_fields(component: &ComponentSpec) -> Vec<&str> {
    component.raw_fields.iter().map(String::as_str).collect()
}

pub(super) fn supports_direct_assembly(
    component: &ComponentSpec,
    payload: &ComponentPayload,
) -> bool {
    is_expression_source(component)
        || matches!(
            (&component.kind, payload),
            (
                ComponentKind::Resistor | ComponentKind::Capacitor | ComponentKind::Inductor,
                ComponentPayload::Passive { .. }
            ) | (
                ComponentKind::Resistor,
                ComponentPayload::TemperatureResistor(_)
            ) | (
                ComponentKind::Capacitor | ComponentKind::Inductor,
                ComponentPayload::InitializedPassive { .. }
            ) | (
                ComponentKind::VoltageSource | ComponentKind::CurrentSource,
                ComponentPayload::IndependentSource { .. }
            ) | (
                ComponentKind::VoltageControlledVoltageSource
                    | ComponentKind::VoltageControlledCurrentSource,
                ComponentPayload::ControlledSource {
                    control: ControlSpec::Voltage { .. },
                    ..
                }
            ) | (
                ComponentKind::CurrentControlledCurrentSource
                    | ComponentKind::CurrentControlledVoltageSource,
                ComponentPayload::ControlledSource {
                    control: ControlSpec::Current { .. },
                    ..
                }
            ) | (
                ComponentKind::VoltageControlledSwitch,
                ComponentPayload::Switch {
                    control: SwitchControlSpec::Voltage { .. },
                    ..
                } | ComponentPayload::InitiallyOnSwitch {
                    control: SwitchControlSpec::Voltage { .. },
                    ..
                }
            ) | (
                ComponentKind::CurrentControlledSwitch,
                ComponentPayload::Switch {
                    control: SwitchControlSpec::Current { .. },
                    ..
                } | ComponentPayload::InitiallyOnSwitch {
                    control: SwitchControlSpec::Current { .. },
                    ..
                }
            ) | (ComponentKind::Diode, ComponentPayload::Diode { .. })
                | (ComponentKind::Mosfet, ComponentPayload::Mosfet { .. })
                | (ComponentKind::Bjt, ComponentPayload::Bjt { .. })
                | (
                    ComponentKind::Jfet,
                    ComponentPayload::Jfet { .. } | ComponentPayload::ScaledJfet { .. }
                )
                | (
                    ComponentKind::LosslessTransmissionLine,
                    ComponentPayload::TransmissionLine {
                        characteristic_impedance: Some(_),
                        ..
                    }
                )
                | (
                    ComponentKind::LossyTransmissionLine,
                    ComponentPayload::LossyTransmissionLine { .. }
                )
                | (
                    ComponentKind::MutualInductor,
                    ComponentPayload::MutualInductor { .. }
                )
                | (ComponentKind::SubcircuitInstance, ComponentPayload::Raw)
                | (
                    ComponentKind::VoltageControlledSwitch | ComponentKind::CurrentControlledSwitch,
                    ComponentPayload::Raw
                )
        )
}
