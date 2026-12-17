use super::{behavioral, models::ModelRegistry, nodes, subcircuits, transmission};
use crate::circuit::elements::{
    Capacitor, CurrentSource, Diode, Inductor, LosslessTransmissionLine, Mosfet, MutualInductor,
    Resistor, VoltageSource, BJT, CCCS, CCVS, JFET, VCCS, VCVS,
};
use crate::circuit::{Circuit, CurrentControlledSwitch, VoltageControlledSwitch};
use crate::parser::parser::catalog::NetlistCatalog;
use crate::parser::parser::types::*;
use crate::parser::{NetlistParser, ParsedNetlist};
use crate::Result;
use std::collections::HashMap;

impl<'a> NetlistParser<'a> {
    pub(crate) fn parse_executable(&mut self) -> Result<ParsedNetlist> {
        let NetlistCatalog {
            params,
            subcircuit_defs,
            control_block,
            analyses,
            default_ac_source,
            models,
            ..
        } = self.collect_catalog()?;
        let model_registry = ModelRegistry::from_specs(&models);
        let subcircuit_defs = subcircuit_defs
            .into_iter()
            .map(|definition| (definition.name.clone(), definition))
            .collect();

        let mut flattened = Circuit::new("flattened");
        let mut node_map: HashMap<String, usize> = HashMap::new();
        node_map.insert("0".to_string(), 0);
        flattened.get_or_create_node("0");
        let mut default_ac_applied = false;
        let mut voltage_sources: HashMap<String, SenseSourceSpec> = HashMap::new();
        let (_, body) = self.title_and_body(&params);
        let voltage_source_defs = Self::collect_voltage_source_defs(body, &params)?;
        let inductor_values = Self::collect_inductor_values(body, &params);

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
                    &mut flattened,
                );
                continue;
            }

            let parts: Vec<&str> = Self::split_line(trimmed);
            if parts.is_empty() {
                continue;
            }

            let element_id = parts[0].to_uppercase();
            let first_char = element_id.chars().next().unwrap_or(' ');

            match first_char {
                'R' => {
                    if parts.len() >= 4 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let value = Self::parse_passive_value(&parts, &params);

                        let node_p =
                            nodes::get_or_create_node(node_p_name, &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(node_n_name, &mut node_map, &mut flattened);

                        let resistor = Resistor::new(name, node_p, node_n, value);
                        flattened.add_element(Box::new(resistor));
                    }
                }
                'C' => {
                    if parts.len() >= 4 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let value = Self::parse_passive_value(&parts, &params);

                        let node_p =
                            nodes::get_or_create_node(node_p_name, &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(node_n_name, &mut node_map, &mut flattened);

                        let capacitor = Capacitor::new(name, node_p, node_n, value);
                        flattened.add_element(Box::new(capacitor));
                    }
                }
                'L' => {
                    if parts.len() >= 4 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let value = Self::parse_passive_value(&parts, &params);

                        let node_p =
                            nodes::get_or_create_node(node_p_name, &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(node_n_name, &mut node_map, &mut flattened);

                        let inductor = Inductor::new(name, node_p, node_n, value);
                        flattened.add_element(Box::new(inductor));
                    }
                }
                'V' => {
                    if parts.len() >= 4 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let source = Self::parse_independent_source(&parts[3..], &params)?;

                        let node_p =
                            nodes::get_or_create_node(node_p_name, &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(node_n_name, &mut node_map, &mut flattened);

                        let (ac_magnitude, ac_phase) =
                            if source.ac_magnitude == 0.0 && !default_ac_applied {
                                default_ac_applied = default_ac_source.is_some();
                                default_ac_source.unwrap_or((source.ac_magnitude, source.ac_phase))
                            } else {
                                (source.ac_magnitude, source.ac_phase)
                            };
                        let mut vs = VoltageSource::dc(name, node_p, node_n, source.dc_value);
                        vs.ac_magnitude = ac_magnitude;
                        vs.ac_phase = ac_phase;
                        vs.waveform = source.waveform;
                        voltage_sources.insert(
                            name.to_uppercase(),
                            SenseSourceSpec {
                                node_p,
                                node_n,
                                dc_value: source.dc_value,
                                waveform: vs.waveform.clone(),
                                resistance: 1e-6,
                            },
                        );
                        flattened.add_element(Box::new(vs));
                    }
                }
                'I' => {
                    if parts.len() >= 4 {
                        let name = parts[0];
                        let node_p_name = parts[1];
                        let node_n_name = parts[2];
                        let source = Self::parse_independent_source(&parts[3..], &params)?;

                        let node_p =
                            nodes::get_or_create_node(node_p_name, &mut node_map, &mut flattened);
                        let node_n =
                            nodes::get_or_create_node(node_n_name, &mut node_map, &mut flattened);

                        let (ac_magnitude, ac_phase) =
                            if source.ac_magnitude == 0.0 && !default_ac_applied {
                                default_ac_applied = default_ac_source.is_some();
                                default_ac_source.unwrap_or((source.ac_magnitude, source.ac_phase))
                            } else {
                                (source.ac_magnitude, source.ac_phase)
                            };
                        let mut is = CurrentSource::new(name, node_p, node_n, source.dc_value);
                        is.ac_magnitude = ac_magnitude;
                        is.ac_phase = ac_phase;
                        is.waveform = source.waveform;
                        flattened.add_element(Box::new(is));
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

                        let diode = if let Some(model) = model_name
                            .as_ref()
                            .and_then(|model_name| model_registry.diode_model(model_name).ok())
                        {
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
                        };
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
                        let gain = Self::eval_param_value(parts[5], &params);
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
                        let transconductance = Self::eval_param_value(parts[5], &params);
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
                        let current_gain = Self::eval_param_value(parts[4], &params);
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
                            let sense_node_p = nodes::get_or_create_node(
                                &sense_source.node_p_name,
                                &mut node_map,
                                &mut flattened,
                            );
                            let sense_node_n = nodes::get_or_create_node(
                                &sense_source.node_n_name,
                                &mut node_map,
                                &mut flattened,
                            );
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
                        let transresistance = Self::eval_param_value(parts[4], &params);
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
                            let sense_node_p = nodes::get_or_create_node(
                                &sense_source.node_p_name,
                                &mut node_map,
                                &mut flattened,
                            );
                            let sense_node_n = nodes::get_or_create_node(
                                &sense_source.node_n_name,
                                &mut node_map,
                                &mut flattened,
                            );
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
                        if let Ok(model) = model_registry.mosfet_model(&model_name) {
                            mosfet.model = model;
                        }
                        for (key, value) in Self::parse_assignments(&parts[6..], &params) {
                            match key.as_str() {
                                "W" => mosfet.model.width = value,
                                "L" => mosfet.model.length = value,
                                _ => {}
                            }
                        }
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

                        let mut bjt = BJT::new(name, node_c, node_b, node_e, node_s);
                        if let Some(model) =
                            model_name.and_then(|name| model_registry.bjt_model(&name).ok())
                        {
                            bjt.model = model;
                        }
                        flattened.add_element(Box::new(bjt));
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

                        let jfet = JFET::new(name, node_d, node_g, node_s);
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
                        let model_name = parts[5].to_uppercase();

                        if let Ok(model) = model_registry.switch_model(&model_name) {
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
                            flattened.add_element(Box::new(switch));
                        }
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
                        let model_name = parts[4].to_uppercase();

                        if let Ok(model) = model_registry.switch_model(&model_name) {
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
                                let sense_node_p = nodes::get_or_create_node(
                                    &sense_source.node_p_name,
                                    &mut node_map,
                                    &mut flattened,
                                );
                                let sense_node_n = nodes::get_or_create_node(
                                    &sense_source.node_n_name,
                                    &mut node_map,
                                    &mut flattened,
                                );
                                switch = switch.with_sense_source(
                                    sense_node_p,
                                    sense_node_n,
                                    sense_source.source.dc_value,
                                    sense_source.source.waveform.clone(),
                                    1e-6,
                                );
                            }
                            flattened.add_element(Box::new(switch));
                        }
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
                    if parts.len() >= 4 {
                        let coupling_factor = Self::eval_param_value(parts[3], &params);
                        let mut mutual =
                            MutualInductor::new(parts[0], parts[1], parts[2], coupling_factor);
                        let l1 = inductor_values.get(&parts[1].to_uppercase()).copied();
                        let l2 = inductor_values.get(&parts[2].to_uppercase()).copied();
                        if let (Some(l1), Some(l2)) = (l1, l2) {
                            mutual =
                                mutual.with_mutual_inductance(coupling_factor * (l1 * l2).sqrt());
                        }
                        flattened.add_element(Box::new(mutual));
                    }
                }
                _ => {}
            }
        }

        Ok(ParsedNetlist {
            circuit: flattened,
            analyses,
            control_block,
        })
    }
}
