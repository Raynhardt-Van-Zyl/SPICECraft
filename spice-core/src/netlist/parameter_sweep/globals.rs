//! Retain dependencies in declaration order. The nominal parser already
//! requires each referenced global to be defined before its use.

use super::{finite_value, parameter_names, EvalContext, Expr, NetlistDocument, NetlistParser};
use crate::{
    expression::parse_behavioral_expr,
    netlist::fault::{Checked, Fault, Place},
    SpicError,
};
use std::collections::HashSet;

#[derive(Clone, Debug, Default)]
pub(super) struct GlobalBindings {
    derived: Vec<(String, Expr)>,
}

impl GlobalBindings {
    pub(super) fn compile(
        document: &NetlistDocument,
        declarations: Vec<Vec<String>>,
        place: &mut Option<Place>,
    ) -> Result<Self, String> {
        let mut derived = Vec::new();
        let mut context = EvalContext::default();
        for line in declarations {
            for assignment in line {
                let (name, operand) = assignment.split_once('=').ok_or_else(|| {
                    format!("parameter sweep does not support .PARAM operand '{assignment}'")
                })?;
                let name = name.to_uppercase();
                *place = Some(Place::Parameter(name.clone()));
                if name == "TIME"
                    || !matches!(parse_behavioral_expr(&name), Some(Expr::Parameter(ref id)) if id == &name)
                {
                    return Err(format!(
                        "parameter sweep does not support .PARAM name '{name}'"
                    ));
                }
                if context.params.contains_key(&name) {
                    return Err(format!(
                        "parameter sweep does not support repeated .PARAM '{name}'"
                    ));
                }
                let expression = NetlistParser::constant_expression(operand)
                    .map_err(|error| format!("parameter sweep .PARAM '{name}': {error}"))?;
                let value = expression
                    .evaluate_constant(&context)
                    .map_err(|error| format!("parameter sweep .PARAM '{name}': {error}"))?;
                context.params.insert(name.clone(), value);
                let mut dependencies = HashSet::new();
                parameter_names(&expression, &mut dependencies);
                if !dependencies.is_empty() {
                    derived.push((name, expression));
                }
            }
        }
        *place = None;
        if context.params.len() != document.parameters.scalars.len() {
            return Err("parameter sweep requires declarations for all global parameters".into());
        }
        for (name, value) in &context.params {
            if document.parameters.scalars.get(name) != Some(value) {
                *place = Some(Place::Parameter(name.clone()));
                return Err(format!(
                    "parameter sweep cannot reproduce the nominal value of .PARAM '{name}'"
                ));
            }
        }
        Ok(Self { derived })
    }

    /// Walk backwards once to include parameters used indirectly by a
    /// component or the ambient temperature. Unused chains stay ineligible.
    pub(super) fn include_dependencies(&self, targets: &mut HashSet<String>) {
        for (name, expression) in self.derived.iter().rev() {
            if targets.contains(name) {
                parameter_names(expression, targets);
            }
        }
    }

    pub(super) fn trial_context(
        &self,
        document: &NetlistDocument,
        target: &str,
        value: f64,
    ) -> Checked<EvalContext> {
        let target = target.to_uppercase();
        let mut context = EvalContext {
            params: document.parameters.scalars.clone(),
            ..EvalContext::default()
        };
        context.params.insert(target.clone(), value);
        for (name, expression) in &self.derived {
            // A direct sweep of a derived global overrides its own formula
            // and still drives every downstream declaration.
            if name != &target {
                let trial = finite_value(expression, &context).ok_or_else(|| {
                    Fault::from(SpicError::Analysis(format!(
                        "parameter sweep .PARAM '{name}' has no finite result at {target}={value}"
                    )))
                    .at(|| Some(Place::Parameter(name.clone())))
                })?;
                context.params.insert(name.clone(), trial);
            }
        }
        Ok(context)
    }
}
