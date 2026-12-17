use super::{finite_value, parameter_names, trial_error};
use crate::{
    expression::{EvalContext, Expr},
    netlist::{ComponentKind, ComponentPayload, ComponentSpec},
    parser::NetlistParser,
};
use std::collections::{HashMap, HashSet};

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
        width: Option<Expr>,
        length: Option<Expr>,
        multiplier: Option<Expr>,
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
        let mut compile = |key: &str, text: Option<String>| -> Result<Option<Expr>, String> {
            text.map(|operand| {
                let expr = NetlistParser::constant_expression(&operand)
                    .map_err(|error| format!("parameter sweep '{name}' {key}: {error}"))?;
                parameter_names(&expr, targets);
                Ok(expr)
            })
            .transpose()
        };
        let instance = match (&component.kind, fields) {
            (ComponentKind::Mosfet, [_, _, _, _, _, model, options @ ..]) => {
                let geometry = NetlistParser::mosfet_geometry(name, options)
                    .map_err(|error| error.to_string())?;
                Instance::Mosfet {
                    model: model.to_uppercase(),
                    width: compile("W", geometry.width)?,
                    length: compile("L", geometry.length)?,
                    multiplier: compile("M", geometry.multiplier)?,
                }
            }
            (ComponentKind::Jfet, [_, _, _, _, options @ ..]) => {
                // AREA and M can both equal one at the nominal bias. The
                // compact Jfet payload then omits both instance expressions.
                let (model, area, multiplier) = NetlistParser::jfet_operands(name, options)
                    .map_err(|error| error.to_string())?;
                Instance::Jfet {
                    model,
                    area: compile("AREA", area)?,
                    multiplier: compile("M", multiplier)?,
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
    ) -> crate::Result<()> {
        let payload = self.payload(|expr| finite_value(expr, context))?;
        overrides.insert(self.index, payload);
        Ok(())
    }

    fn payload(&self, evaluate: impl Fn(&Expr) -> Option<f64>) -> crate::Result<ComponentPayload> {
        let positive = |key: &str, expr: &Expr| {
            evaluate(expr).filter(|v| *v > 0.).ok_or_else(|| {
                trial_error(&self.name, &format!("{key} must be finite and positive"))
            })
        };
        match &self.instance {
            Instance::Mosfet {
                model,
                width,
                length,
                multiplier,
            } => {
                // Omitted dimensions inherit the model values. Omitted M defaults to one.
                let mut parameters = HashMap::new();
                for (key, operand) in [("W", width), ("L", length), ("M", multiplier)] {
                    if let Some(expr) = operand {
                        parameters.insert(key.to_string(), positive(key, expr)?);
                    }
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
                let area = area
                    .as_ref()
                    .map_or(Ok(1.), |expr| positive("AREA", expr))?;
                let multiplier = multiplier
                    .as_ref()
                    .map_or(Ok(1.), |expr| positive("M", expr))?;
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
