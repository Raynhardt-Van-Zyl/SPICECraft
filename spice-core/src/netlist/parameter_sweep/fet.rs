use super::{finite_value, parameter_names, trial_error};
use crate::{
    expression::{EvalContext, Expr},
    netlist::{
        fault::{Checked, Fault, Place},
        ComponentKind, ComponentPayload, ComponentSpec,
    },
    parser::NetlistParser,
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug)]
pub(super) struct FetBinding {
    index: usize,
    name: String,
    instance: Instance,
}

#[derive(Clone, Debug)]
enum Instance {
    Mosfet {
        model: String,
        geometry: BTreeMap<String, Expr>,
    },
    Jfet {
        model: Option<String>,
        area: Option<Expr>,
        multiplier: Option<Expr>,
    },
}

impl FetBinding {
    pub(super) fn compile(
        index: usize,
        component: &ComponentSpec,
        fields: &[&str],
        context: &EvalContext,
        targets: &mut HashSet<String>,
    ) -> Result<Self, String> {
        let name = &component.name;
        let mut compile = |key: &str, operand: &str| -> Result<Expr, String> {
            let expr = NetlistParser::constant_expression(operand)
                .map_err(|error| format!("parameter sweep '{name}' {key}: {error}"))?;
            parameter_names(&expr, targets);
            Ok(expr)
        };
        let instance = match (&component.kind, fields) {
            (ComponentKind::Mosfet, [_, _, _, _, _, model, options @ ..]) => {
                let operands = NetlistParser::mosfet_geometry(name, options)
                    .map_err(|error| error.to_string())?;
                let mut geometry = BTreeMap::new();
                for (key, operand) in operands {
                    let expr = compile(&key, &operand)?;
                    geometry.insert(key, expr);
                }
                Instance::Mosfet {
                    model: model.to_uppercase(),
                    geometry,
                }
            }
            (ComponentKind::Jfet, [_, _, _, _, options @ ..]) => {
                // AREA and M can both equal one at the nominal bias. The
                // compact Jfet payload then omits both instance expressions.
                let (model, area, multiplier) = NetlistParser::jfet_operands(name, options)
                    .map_err(|error| error.to_string())?;
                Instance::Jfet {
                    model,
                    area: area.as_deref().map(|v| compile("AREA", v)).transpose()?,
                    multiplier: multiplier.as_deref().map(|v| compile("M", v)).transpose()?,
                }
            }
            _ => return Err(format!("invalid FET instance '{name}' in parameter sweep")),
        };
        let binding = Self {
            index,
            name: name.clone(),
            instance,
        };
        // Check for time or circuit references once, and verify that the
        // retained operands reproduce exactly the original typed instance.
        let nominal = binding
            .payload(|expr| expr.evaluate_constant(context).ok())
            .map_err(|error| error.to_string())?;
        if nominal != component.payload {
            return Err(format!(
                "parameter sweep cannot reproduce nominal FET '{name}'"
            ));
        }
        Ok(binding)
    }

    pub(super) fn evaluate(
        &self,
        context: &EvalContext,
        overrides: &mut HashMap<usize, ComponentPayload>,
    ) -> Checked<()> {
        let payload = self
            .payload(|expr| finite_value(expr, context))
            .map_err(|error| Fault::from(error).at(|| Some(Place::Component(self.index))))?;
        overrides.insert(self.index, payload);
        Ok(())
    }

    fn payload(&self, evaluate: impl Fn(&Expr) -> Option<f64>) -> crate::Result<ComponentPayload> {
        let scalar = |key: &str, expr: &Expr| {
            NetlistParser::fet_geometry_value(key, evaluate(expr))
                .map_err(|range| trial_error(&self.name, &format!("{key} must be {range}")))
        };
        match &self.instance {
            Instance::Mosfet { model, geometry } => {
                // Preserve explicit zero geometry and leave model defaults to assembly.
                let mut parameters = HashMap::new();
                for (key, expr) in geometry {
                    parameters.insert(key.clone(), scalar(key, expr)?);
                }
                Ok(ComponentPayload::Mosfet {
                    model: model.clone(),
                    parameters,
                })
            }
            Instance::Jfet {
                model,
                area,
                multiplier,
            } => {
                let area = area.as_ref().map_or(Ok(1.), |expr| scalar("AREA", expr))?;
                let multiplier = multiplier
                    .as_ref()
                    .map_or(Ok(1.), |expr| scalar("M", expr))?;
                if area == 1. && multiplier == 1. {
                    Ok(ComponentPayload::Jfet {
                        model: model.clone(),
                    })
                } else {
                    Ok(ComponentPayload::ScaledJfet {
                        model: model
                            .clone()
                            .ok_or_else(|| trial_error(&self.name, "missing JFET model"))?,
                        area,
                        multiplier,
                    })
                }
            }
        }
    }
}
