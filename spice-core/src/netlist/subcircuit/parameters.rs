//! Parameters of one definition and their values in each instance.
//!
//! A call evaluates its values in the caller's scope. Defaults, local
//! `.PARAM` cards, models and devices see the caller's names unless the
//! definition declares them. A reference to a name that is declared later is
//! an error, never the caller's value of the same name.
use crate::{
    expression::{affine::uses_parameter, EvalContext, Expr},
    netlist::{
        fault::{Checked, Fault, Place},
        ModelSpec, SubcircuitBodySpec, SubcircuitSpec,
    },
    parser::{parser::catalog::strip_params_keyword, NetlistParser},
    Result, SpicError,
};
use std::collections::{HashMap, HashSet};

/// Name of the body card that holds the defaults of a `.SUBCKT` card. No
/// authored card can have this name, since definitions cannot nest.
pub(crate) const HEADER: &str = ".SUBCKT";

/// These body cards declare parameters and add no device.
pub(crate) fn is_declaration(card: &SubcircuitBodySpec) -> bool {
    card.name == HEADER || card.name.eq_ignore_ascii_case(".PARAM")
}

struct Declaration {
    /// Position of its card in the body.
    card: usize,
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
    pub fn new(spec: &'a SubcircuitSpec) -> Checked<Self> {
        let mut declarations = Vec::new();
        let mut names = HashSet::new();
        let cards = spec.body.iter().enumerate();
        for (index, card) in cards.filter(|(_, card)| is_declaration(card)) {
            let invalid = |message| {
                let message = format!("subcircuit '{}': {message}", spec.name);
                Fault::from(SpicError::Circuit(message)).at(|| Some(own_card(spec, index)))
            };
            let text = card.fields.get(1..).unwrap_or_default().join(" ");
            for assignment in NetlistParser::assignments(&text, "parameter") {
                let (name, operand) = assignment.map_err(invalid)?;
                let name = name.to_uppercase();
                if !names.insert(name.clone()) {
                    return Err(invalid(format!("parameter '{name}' is declared twice")));
                }
                declarations.push(Declaration {
                    card: index,
                    name,
                    operand: operand.to_owned(),
                    formal: card.name == HEADER,
                });
            }
        }
        let mut models = Vec::new();
        for (index, model) in spec.models.iter().enumerate() {
            // Only a document edited by a caller can hold an unreadable card.
            let mut expressions =
                NetlistParser::parameterized_model(&model.source_line).unwrap_or_default();
            // A value in the document comes from the globals or from a
            // caller of this library, and stays.
            expressions.retain(|(key, _)| !model.parameters.contains_key(key));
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

    /// Other expressions depend on globals only. If the document lacks their
    /// value, a caller of this library has removed it.
    pub fn keep_models_using(&mut self, declared: &HashSet<String>) {
        for (_, expressions) in &mut self.models {
            expressions.retain(|(_, expression)| uses_parameter(expression, declared));
        }
        self.models
            .retain(|(_, expressions)| !expressions.is_empty());
    }

    pub fn accepts(&self, name: &str) -> bool {
        self.declarations
            .iter()
            .any(|d| d.formal && d.name.eq_ignore_ascii_case(name))
    }

    /// Local models of one instance, or none if they need no parameters.
    pub fn bind_models(&self, scope: &Scope) -> Checked<Option<Vec<ModelSpec>>> {
        if self.models.is_empty() {
            return Ok(None);
        }
        let mut models = self.spec.models.clone();
        for (index, expressions) in &self.models {
            let model = &mut models[*index];
            for (key, expression) in expressions {
                let value = expression
                    .evaluate_constant(&scope.context)
                    .map_err(|error| {
                        let name = &model.name;
                        let message = format!(".MODEL '{name}' parameter {key}: {error}");
                        Fault {
                            model: Some((name.clone(), key.clone())),
                            ..SpicError::Circuit(message).into()
                        }
                        .at(|| Some(own_card(self.spec, None)))
                    })?;
                model.parameters.insert(key.clone(), value);
            }
        }
        Ok(Some(models))
    }
}

/// A card of a definition, whatever instance reads it.
fn own_card(spec: &SubcircuitSpec, card: impl Into<Option<usize>>) -> Place {
    Place::Definition {
        name: spec.name.clone(),
        card: card.into(),
        instance: None,
    }
}

/// All names that any definition declares.
pub(crate) fn declared_names(specs: &[SubcircuitSpec]) -> Checked<HashSet<String>> {
    let mut names = HashSet::new();
    for spec in specs {
        names.extend(Definition::new(spec)?.names());
    }
    Ok(names)
}

/// The names that the current card sees. Only one path of nested calls is
/// open at a time, so change a single table and restore it after each call.
#[derive(Default)]
pub(crate) struct Scope {
    context: EvalContext,
}

/// Values that a call has hidden.
pub(crate) type Hidden = Vec<(String, Option<f64>)>;

impl Scope {
    pub fn new(globals: HashMap<String, f64>) -> Self {
        Self {
            context: EvalContext {
                params: globals,
                ..EvalContext::default()
            },
        }
    }

    pub fn values(&self) -> &HashMap<String, f64> {
        &self.context.params
    }

    /// Enter a definition with the fields of a call after its name.
    pub fn enter(&mut self, definition: &Definition<'_>, fields: &[String]) -> Checked<Hidden> {
        let mut values = HashMap::new();
        let text = fields.join(" ");
        for assignment in NetlistParser::assignments(strip_params_keyword(&text), "parameter") {
            let (name, operand) = assignment.map_err(SpicError::Circuit)?;
            if !definition.accepts(name) {
                return Err(SpicError::Circuit(format!(
                    "subcircuit '{}' has no parameter '{name}'",
                    definition.spec.name
                ))
                .into());
            }
            let value = self.evaluate(name, operand)?;
            if values.insert(name.to_uppercase(), value).is_some() {
                return Err(SpicError::Circuit(format!("parameter '{name}' is set twice")).into());
            }
        }
        let params = &mut self.context.params;
        let hidden = definition
            .declarations
            .iter()
            .map(|d| (d.name.clone(), params.remove(&d.name)))
            .collect();
        for declaration in &definition.declarations {
            let name = &declaration.name;
            let value = match values.get(name) {
                Some(&value) => value,
                None => self.evaluate(name, &declaration.operand).map_err(|error| {
                    let card = own_card(definition.spec, declaration.card);
                    Fault::from(error).at(|| Some(card))
                })?,
            };
            self.context.params.insert(name.clone(), value);
        }
        Ok(hidden)
    }

    pub fn leave(&mut self, hidden: Hidden) {
        for (name, value) in hidden {
            match value {
                Some(value) => self.context.params.insert(name, value),
                None => self.context.params.remove(&name),
            };
        }
    }

    fn evaluate(&self, name: &str, operand: &str) -> Result<f64> {
        NetlistParser::constant_expression(operand)
            .and_then(|expression| expression.evaluate_constant(&self.context))
            .map_err(|error| {
                SpicError::Circuit(format!("invalid parameter {name}='{operand}': {error}"))
            })
    }
}
