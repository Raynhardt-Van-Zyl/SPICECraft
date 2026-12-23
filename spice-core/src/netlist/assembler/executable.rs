use super::{
    behavioral, models::ModelRegistry, mutual::Couplings, nodes, subcircuits, transmission,
};
use crate::circuit::elements::{
    LosslessTransmissionLine, Mosfet, Resistor, CCCS, CCVS, VCCS, VCVS,
};
use crate::circuit::{Circuit, CurrentControlledSwitch, VoltageControlledSwitch};
use crate::netlist::{
    subcircuit::parameters::is_declaration, NetlistDocument, SubcircuitPassiveKind as PassiveKind,
};
use crate::parser::parser::catalog::NetlistCatalog;
use crate::parser::parser::types::*;
use crate::parser::{NetlistParser, ParsedNetlist};
use crate::Result;
use std::collections::HashMap;

impl<'a> NetlistParser<'a> {
    pub(crate) fn parse_executable(&mut self, source: &NetlistDocument) -> Result<ParsedNetlist> {
        let temperature_c = source.temperature_c;
        let NetlistCatalog {
            params,
            subcircuit_defs,
            control_block,
            analyses,
            default_ac_source,
            models,
            ..
        } = self.collect_catalog()?;
        // This last-resort parser scans the flat source. It cannot
        // reconstruct lexical model bindings for a subcircuit body.
        if let Some(definition) = subcircuit_defs.iter().find(|def| !def.models.is_empty()) {
            return Err(crate::SpicError::Circuit(format!(
                "legacy assembly cannot preserve local models in subcircuit '{}'",
                definition.name
            )));
        }
        let mut declarations = subcircuit_defs
            .iter()
            .filter(|def| def.body.iter().any(is_declaration));
        if let Some(definition) = declarations.next() {
            return Err(crate::SpicError::Circuit(format!(
                "legacy assembly cannot bind the parameters of subcircuit '{}'",
                definition.name
            )));
        }
        let model_registry = ModelRegistry::from_specs(&models, temperature_c);
        let subcircuit_defs = subcircuit_defs
            .into_iter()
            .map(|definition| (definition.name.clone(), definition))
            .collect();

        let mut flattened = Circuit::for_netlist("flattened");
        let mut node_map: HashMap<String, usize> = HashMap::new();
        node_map.insert("0".to_string(), 0);
        flattened.get_or_create_node("0");
        let mut default_ac_applied = false;
        let mut voltage_sources: HashMap<String, SenseSourceSpec> = HashMap::new();
        let is_model = |name: &str| {
            let mut models = models.iter();
            models.any(|model| model.name.eq_ignore_ascii_case(name))
        };
        let (_, body) = self.title_and_body(&params, &is_model)?;
        let voltage_source_defs = Self::collect_voltage_source_defs(body, &params)?;
        let mut couplings = Couplings::new(
            source
                .components
                .iter()
                .map(|component| (component, &component.payload)),
        );

        for line in body {
            let trimmed = line.trim();
            if Self::should_skip_assembly_line(trimmed, &params) {
                continue;
            }

            if trimmed.starts_with('X') {
                subcircuits::assemble_subcircuit_instance(
                    trimmed,
                    &subcircuit_defs,
                    &params,
                    &model_registry,
                    &mut flattened,
                )?;
                continue;
            }

            let parts: Vec<&str> = Self::split_card_before_comment(trimmed);
            if parts.is_empty() {
                continue;
            }
            if Self::is_polynomial(&parts) {
                behavioral::assemble_behavioral_source(
                    &parts,
                    &params,
                    &mut flattened,
                    &mut node_map,
                )?;
                continue;
            }

            let element_id = parts[0].to_uppercase();
            let first_char = element_id.chars().next().unwrap_or(' ');

            match first_char {
                'R' | 'C' | 'L' if parts.len() >= 4 => {
                    let kind = match first_char {
                        'R' => PassiveKind::Resistor,
                        'C' => PassiveKind::Capacitor,
                        _ => PassiveKind::Inductor,
                    };
                    let p = nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                    let n = nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                    kind.add_card(
                        &mut flattened,
                        parts[0],
                        (p, n),
                        &parts,
                        &params,
                        &model_registry,
                    )?;
                }
                'V' | 'I' if parts.len() >= 4 => {
                    let name = parts[0];
                    let mut signal = Self::parse_independent_source(&parts[3..], &params)?;
                    let node_p = nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                    let node_n = nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                    if signal.ac_magnitude == 0.0 && !default_ac_applied {
                        if let Some((magnitude, phase)) = default_ac_source {
                            signal.ac_magnitude = magnitude;
                            signal.ac_phase = phase;
                            default_ac_applied = true;
                        }
                    }
                    if first_char == 'V' {
                        let source = signal.into_voltage_source(name, node_p, node_n)?;
                        voltage_sources.insert(
                            name.to_uppercase(),
                            SenseSourceSpec {
                                node_p,
                                node_n,
                                dc_value: source.value,
                                waveform: source.waveform.clone(),
                                resistance: 1e-6,
                            },
                        );
                        flattened.add_element(Box::new(source));
                    } else {
                        let source = signal.into_current_source(name, node_p, node_n)?;
                        flattened.add_element(Box::new(source));
                    }
                }
                'D' => {
                    if parts.len() >= 3 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let model_name = model_registry.diode_instance_model_name(&parts[3..]);

                        let node_p =
                            nodes::get_or_create_node(node_p_name, &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(node_n_name, &mut node_map, &mut flattened);

                        let diode =
                            model_registry.diode(name, node_p, node_n, model_name.as_deref())?;
                        flattened.add_element(Box::new(diode));
                    }
                }
                'E' => {
                    if parts.len() >= 6 {
                        let name = parts[0];
                        let node_p =
                            nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                        let ctrl_p =
                            nodes::get_or_create_node(parts[3], &mut node_map, &mut flattened);
                        let ctrl_n =
                            nodes::get_or_create_node(parts[4], &mut node_map, &mut flattened);
                        let gain = Self::parse_controlled_gain(&parts, 5, &params)?;
                        flattened.add_element(Box::new(VCVS::new(
                            name, node_p, node_n, ctrl_p, ctrl_n, gain,
                        )));
                    }
                }
                'G' => {
                    if parts.len() >= 6 {
                        let name = parts[0];
                        let node_p =
                            nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                        let ctrl_p =
                            nodes::get_or_create_node(parts[3], &mut node_map, &mut flattened);
                        let ctrl_n =
                            nodes::get_or_create_node(parts[4], &mut node_map, &mut flattened);
                        let transconductance = Self::parse_controlled_gain(&parts, 5, &params)?;
                        flattened.add_element(Box::new(VCCS::new(
                            name,
                            node_p,
                            node_n,
                            ctrl_p,
                            ctrl_n,
                            transconductance,
                        )));
                    }
                }
                'F' => {
                    if parts.len() >= 5 {
                        let name = parts[0];
                        let node_p =
                            nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                        let current_gain = Self::parse_controlled_gain(&parts, 4, &params)?;
                        let mut source = CCCS::new(name, node_p, node_n, 0, current_gain);
                        let sense_key = parts[3].to_uppercase();
                        if let Some(sense_source) = voltage_sources.get(&sense_key) {
                            source = source
                                .with_sense_source(
                                    sense_source.node_p,
                                    sense_source.node_n,
                                    sense_source.dc_value,
                                    sense_source.waveform.clone(),
                                    sense_source.resistance,
                                )
                                .with_sense_source_name(&sense_key);
                        } else if let Some(sense_source) = voltage_source_defs.get(&sense_key) {
                            let sense_node_p =
                                flattened.reserve_node_index(&sense_source.node_p_name);
                            let sense_node_n =
                                flattened.reserve_node_index(&sense_source.node_n_name);
                            source = source
                                .with_sense_source(
                                    sense_node_p,
                                    sense_node_n,
                                    sense_source.source.dc_value,
                                    sense_source.source.waveform.clone(),
                                    1e-6,
                                )
                                .with_sense_source_name(&sense_key);
                        }
                        flattened.add_element(Box::new(source));
                    }
                }
                'H' => {
                    if parts.len() >= 5 {
                        let name = parts[0];
                        let node_p =
                            nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                        let transresistance = Self::parse_controlled_gain(&parts, 4, &params)?;
                        let mut source = CCVS::new(name, node_p, node_n, 0, transresistance);
                        let sense_key = parts[3].to_uppercase();
                        if let Some(sense_source) = voltage_sources.get(&sense_key) {
                            source = source
                                .with_sense_source(
                                    sense_source.node_p,
                                    sense_source.node_n,
                                    sense_source.dc_value,
                                    sense_source.waveform.clone(),
                                    sense_source.resistance,
                                )
                                .with_sense_source_name(&sense_key);
                        } else if let Some(sense_source) = voltage_source_defs.get(&sense_key) {
                            let sense_node_p =
                                flattened.reserve_node_index(&sense_source.node_p_name);
                            let sense_node_n =
                                flattened.reserve_node_index(&sense_source.node_n_name);
                            source = source
                                .with_sense_source(
                                    sense_node_p,
                                    sense_node_n,
                                    sense_source.source.dc_value,
                                    sense_source.source.waveform.clone(),
                                    1e-6,
                                )
                                .with_sense_source_name(&sense_key);
                        }
                        flattened.add_element(Box::new(source));
                    }
                }
                'B' => {
                    if parts.len() >= 4 {
                        behavioral::assemble_behavioral_source(
                            &parts,
                            &params,
                            &mut flattened,
                            &mut node_map,
                        )?;
                    }
                }
                'M' => {
                    if parts.len() >= 6 {
                        let name = parts[0];
                        let node_d_name = parts[1];
                        let node_g_name = parts[2];
                        let node_s_name = parts[3];
                        let node_b_name = parts[4];
                        let model_name = parts[5].to_uppercase();

                        let node_d =
                            nodes::get_or_create_node(node_d_name, &mut node_map, &mut flattened);
                        let node_g =
                            nodes::get_or_create_node(node_g_name, &mut node_map, &mut flattened);
                        let node_s =
                            nodes::get_or_create_node(node_s_name, &mut node_map, &mut flattened);
                        let node_b =
                            nodes::get_or_create_node(node_b_name, &mut node_map, &mut flattened);

                        let mut mosfet = Mosfet::new(name, node_d, node_g, node_s, node_b);
                        let parameters = Self::mosfet_instance(name, &parts[6..], &params)?;
                        mosfet.model =
                            model_registry.mosfet_model(name, &model_name, &parameters)?;
                        flattened.add_element(Box::new(mosfet));
                    }
                }
                'Q' => {
                    if parts.len() >= 5 {
                        let name = parts[0];
                        let node_c_name = parts[1];
                        let node_b_name = parts[2];
                        let node_e_name = parts[3];
                        let (node_s_name, model_name) = model_registry.bjt_nodes_and_model(&parts);

                        let node_c =
                            nodes::get_or_create_node(node_c_name, &mut node_map, &mut flattened);
                        let node_b =
                            nodes::get_or_create_node(node_b_name, &mut node_map, &mut flattened);
                        let node_e =
                            nodes::get_or_create_node(node_e_name, &mut node_map, &mut flattened);

                        let node_s =
                            nodes::get_or_create_node(node_s_name, &mut node_map, &mut flattened);

                        let nodes = [node_c, node_b, node_e, node_s];
                        let bjt = model_registry.bipolar(name, nodes, model_name.as_deref())?;
                        flattened.add_element(bjt);
                    }
                }
                'J' => {
                    if parts.len() >= 4 {
                        let name = parts[0];
                        let node_d_name = parts[1];
                        let node_g_name = parts[2];
                        let node_s_name = parts[3];

                        let node_d =
                            nodes::get_or_create_node(node_d_name, &mut node_map, &mut flattened);
                        let node_g =
                            nodes::get_or_create_node(node_g_name, &mut node_map, &mut flattened);
                        let node_s =
                            nodes::get_or_create_node(node_s_name, &mut node_map, &mut flattened);

                        let payload = Self::jfet_instance(name, &parts[4..], &params)?;
                        let jfet = model_registry.jfet(name, [node_d, node_g, node_s], &payload)?;
                        flattened.add_element(Box::new(jfet));
                    }
                }
                'S' => {
                    if parts.len() >= 6 {
                        let name = parts[0];
                        let node_p =
                            nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                        let control_p =
                            nodes::get_or_create_node(parts[3], &mut node_map, &mut flattened);
                        let control_n =
                            nodes::get_or_create_node(parts[4], &mut node_map, &mut flattened);
                        let model = model_registry.switch_model(&parts[5].to_uppercase())?;
                        let switch = VoltageControlledSwitch::new(
                            name,
                            node_p,
                            node_n,
                            control_p,
                            control_n,
                            model.on_resistance,
                            model.off_resistance,
                            model.threshold,
                        );
                        let initially_on = Self::switch_starts_on(&parts, 6);
                        flattened.add_element(model.voltage_switch(switch, initially_on)?);
                    } else if parts.len() >= 4 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let model_name = parts[3].to_uppercase();

                        if let Ok(model) = model_registry.switch_model(&model_name) {
                            let node_p = nodes::get_or_create_node(
                                node_p_name,
                                &mut node_map,
                                &mut flattened,
                            );
                            let node_n = nodes::get_or_create_node(
                                node_n_name,
                                &mut node_map,
                                &mut flattened,
                            );
                            let switch_resistor =
                                Resistor::new(name, node_p, node_n, model.on_resistance);
                            flattened.add_element(Box::new(switch_resistor));
                        }
                    }
                }
                'W' => {
                    if parts.len() >= 5 {
                        let name = parts[0];
                        let node_p =
                            nodes::get_or_create_node(parts[1], &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(parts[2], &mut node_map, &mut flattened);
                        let sense_key = parts[3].to_uppercase();
                        let model = model_registry.switch_model(&parts[4].to_uppercase())?;
                        let mut switch = CurrentControlledSwitch::new(
                            name,
                            node_p,
                            node_n,
                            parts[3],
                            model.on_resistance,
                            model.off_resistance,
                            model.threshold,
                        );
                        if let Some(sense_source) = voltage_sources.get(&sense_key) {
                            switch = switch.with_sense_source(
                                sense_source.node_p,
                                sense_source.node_n,
                                sense_source.dc_value,
                                sense_source.waveform.clone(),
                                sense_source.resistance,
                            );
                        } else if let Some(sense_source) = voltage_source_defs.get(&sense_key) {
                            let sense_node_p =
                                flattened.reserve_node_index(&sense_source.node_p_name);
                            let sense_node_n =
                                flattened.reserve_node_index(&sense_source.node_n_name);
                            switch = switch.with_sense_source(
                                sense_node_p,
                                sense_node_n,
                                sense_source.source.dc_value,
                                sense_source.source.waveform.clone(),
                                1e-6,
                            );
                        }
                        let initially_on = Self::switch_starts_on(&parts, 5);
                        flattened.add_element(model.current_switch(switch, initially_on)?);
                    }
                }
                'T' => {
                    if parts.len() >= 6 {
                        let name = parts[0];
                        let node_p1_name = parts[1];
                        let node_n1_name = parts[2];
                        let node_p2_name = parts[3];
                        let node_n2_name = parts[4];
                        let z0 = Self::eval_param_value(parts[5], &params);
                        let td = if parts.len() > 6 {
                            Self::eval_param_value(parts[6], &params)
                        } else {
                            1e-9
                        };

                        let node_p1 =
                            nodes::get_or_create_node(node_p1_name, &mut node_map, &mut flattened);
                        let node_n1 =
                            nodes::get_or_create_node(node_n1_name, &mut node_map, &mut flattened);
                        let node_p2 =
                            nodes::get_or_create_node(node_p2_name, &mut node_map, &mut flattened);
                        let node_n2 =
                            nodes::get_or_create_node(node_n2_name, &mut node_map, &mut flattened);

                        let tline = LosslessTransmissionLine::new(
                            name, node_p1, node_n1, node_p2, node_n2, z0, td,
                        );
                        flattened.add_element(Box::new(tline));
                    }
                }
                'O' => {
                    if parts.len() >= 6 {
                        let name = parts[0];
                        let node_p1_name = parts[1];
                        let node_n1_name = parts[2];
                        let node_p2_name = parts[3];
                        let node_n2_name = parts[4];

                        let line_params = Self::parse_lossy_line_params(&parts[5..], &params);

                        let node_p1 =
                            nodes::get_or_create_node(node_p1_name, &mut node_map, &mut flattened);
                        let node_n1 =
                            nodes::get_or_create_node(node_n1_name, &mut node_map, &mut flattened);
                        let node_p2 =
                            nodes::get_or_create_node(node_p2_name, &mut node_map, &mut flattened);
                        let node_n2 =
                            nodes::get_or_create_node(node_n2_name, &mut node_map, &mut flattened);

                        let ltra = transmission::build_lossy_transmission_line(
                            name,
                            [node_p1, node_n1, node_p2, node_n2],
                            line_params,
                        );
                        flattened.add_element(Box::new(ltra));
                    }
                }
                'K' => {
                    let coupling = Self::parse_coupling(&parts, &params)?;
                    couplings.add(&mut flattened, parts[0], parts[1], parts[2], coupling)?;
                }
                _ => {}
            }
        }

        if let Some(celsius) = temperature_c {
            flattened.set_temperature(celsius)?;
        }
        flattened.set_initial_voltages(&source.initial_voltages)?;
        flattened.set_parameters(params);
        Ok(ParsedNetlist {
            circuit: flattened,
            analyses,
            control_block,
        })
    }
}
