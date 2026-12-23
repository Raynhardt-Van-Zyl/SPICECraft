//! Parameters of one definition and their values in each instance.
//!
//! Names follow ngspice. A call evaluates its values in the caller's scope.
//! Defaults, local `.PARAM` cards and devices see the caller's names unless
//! the definition declares them. A reference to a name that is declared
//! later is an error, never the caller's value of the same name.
use crate::{
    expression::{affine::uses_parameter, EvalContext, Expr},
    netlist::{ModelSpec, SubcircuitBodySpec, SubcircuitSpec},
    parser::{parser::catalog::strip_params_keyword, NetlistParser},
    Result, SpicError,
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

pub(crate) type Parameters = Rc<HashMap<String, f64>>;

/// Name of the body card that holds the defaults of a `.SUBCKT` card.
pub(crate) const HEADER: &str = "PARAMS:";

/// These body cards declare parameters and add no device.
pub(crate) fn is_declaration(card: &SubcircuitBodySpec) -> bool {
    card.name == HEADER || card.name.eq_ignore_ascii_case(".PARAM")
}

struct Declaration {
    name: String,
    operand: String,
    /// A default of the `.SUBCKT` card, which a call can replace.
    formal: bool,
}

/// Model assignments that need parameters, by index of the local model.
type ModelExpressions = Vec<(usize, Vec<(String, Expr)>)>;

pub(crate) struct Definition<'a> {
    pub spec: &'a SubcircuitSpec,
    declarations: Vec<Declaration>,
    models: ModelExpressions,
}

impl<'a> Definition<'a> {
    pub fn new(spec: &'a SubcircuitSpec) -> Result<Self> {
        let invalid =
            |message| SpicError::Circuit(format!("subcircuit '{}': {message}", spec.name));
        let mut declarations = Vec::new();
        let mut names = HashSet::new();
        for card in spec.body.iter().filter(|card| is_declaration(card)) {
            let text = card.fields[1..].join(" ");
            for assignment in NetlistParser::assignments(&text, "parameter") {
                let (name, operand) = assignment.map_err(invalid)?;
                let name = name.to_uppercase();
                if !names.insert(name.clone()) {
                    return Err(invalid(format!("parameter '{name}' is declared twice")));
                }
                declarations.push(Declaration {
                    name,
                    operand: operand.to_owned(),
                    formal: card.name == HEADER,
                });
            }
        }
        let mut models = Vec::new();
        for (index, model) in spec.models.iter().enumerate() {
            // Only a document edited by a caller can hold an unreadable card.
            let expressions =
                NetlistParser::parameterized_model(&model.source_line).unwrap_or_default();
            if !expressions.is_empty() {
                models.push((index, expressions));
            }
        }
        Ok(Self {
            spec,
            declarations,
            models,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = String> + '_ {
        self.declarations.iter().map(|d| d.name.clone())
    }

    /// Other expressions depend on globals only. Their values are already in
    /// the document, where a caller may have edited them.
    pub fn keep_models_using(&mut self, declared: &HashSet<String>) {
        for (_, expressions) in &mut self.models {
            expressions.retain(|(_, expression)| uses_parameter(expression, declared));
        }
        self.models
            .retain(|(_, expressions)| !expressions.is_empty());
    }

    pub fn has_parameters(&self) -> bool {
        !self.declarations.is_empty()
    }

    pub fn accepts(&self, name: &str) -> bool {
        self.declarations
            .iter()
            .any(|d| d.formal && d.name.eq_ignore_ascii_case(name))
    }

    /// Bind the assignments of a call, given as the fields after its name.
    pub fn bind(&self, fields: &[String], caller: &Parameters) -> Result<Parameters> {
        let mut values = HashMap::new();
        let text = fields.join(" ");
        for assignment in NetlistParser::assignments(strip_params_keyword(&text), "parameter") {
            let (name, operand) = assignment.map_err(SpicError::Circuit)?;
            if !self.accepts(name) {
                return Err(SpicError::Circuit(format!(
                    "subcircuit '{}' has no parameter '{name}'",
                    self.spec.name
                )));
            }
            let value = evaluate(name, operand, caller)?;
            if values.insert(name.to_uppercase(), value).is_some() {
                return Err(SpicError::Circuit(format!(
                    "parameter '{name}' is set twice"
                )));
            }
        }
        if !self.has_parameters() {
            return Ok(caller.clone());
        }
        let mut scope = self.outer_scope(caller);
        for declaration in &self.declarations {
            let name = &declaration.name;
            let value = match values.get(name) {
                Some(&value) => value,
                None => evaluate(name, &declaration.operand, &scope)?,
            };
            scope.insert(name.clone(), value);
        }
        Ok(Rc::new(scope))
    }

    /// Default values for checks that run before any call is known. Leave
    /// out those that need a name of the caller.
    pub fn nominal(&self, globals: &HashMap<String, f64>) -> HashMap<String, f64> {
        let mut scope = self.outer_scope(globals);
        for declaration in &self.declarations {
            if let Ok(value) = evaluate(&declaration.name, &declaration.operand, &scope) {
                scope.insert(declaration.name.clone(), value);
            }
        }
        scope
    }

    fn outer_scope(&self, outer: &HashMap<String, f64>) -> HashMap<String, f64> {
        let mut scope = outer.clone();
        for declaration in &self.declarations {
            scope.remove(&declaration.name);
        }
        scope
    }

    /// Local models of one instance, or none if they need no parameters.
    pub fn bind_models(&self, scope: &Parameters) -> Result<Option<Vec<ModelSpec>>> {
        if self.models.is_empty() {
            return Ok(None);
        }
        let context = EvalContext {
            params: HashMap::clone(scope),
            ..EvalContext::default()
        };
        let mut models = self.spec.models.clone();
        for (index, expressions) in &self.models {
            let model = &mut models[*index];
            for (key, expression) in expressions {
                let value = expression.evaluate_constant(&context).map_err(|error| {
                    SpicError::Circuit(format!(".MODEL '{}' parameter {key}: {error}", model.name))
                })?;
                model.parameters.insert(key.clone(), value);
            }
        }
        Ok(Some(models))
    }
}

fn evaluate(name: &str, operand: &str, scope: &HashMap<String, f64>) -> Result<f64> {
    NetlistParser::scalar_value(operand, scope).map_err(|error| {
        SpicError::Circuit(format!("invalid parameter {name}='{operand}': {error}"))
    })
}
