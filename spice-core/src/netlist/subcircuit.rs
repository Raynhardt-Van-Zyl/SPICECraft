pub(crate) mod parameters;

use super::fault::{Checked, Fault, Place};
use super::{ComponentSpec, ModelSpec, SubcircuitBodyKind, SubcircuitBodySpec, SubcircuitSpec};
use crate::{
    circuit::is_ground,
    parser::{parser::node_fields, NetlistParser},
    Result, SpicError,
};
use parameters::{is_declaration, Definition, Hidden, Scope};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::slice;

/// Nested calls can multiply a short deck into any number of devices.
const MAX_NESTED_COMPONENTS: usize = 1_000_000;

/// The flattened names used by the circuit and behavioral references.
#[derive(Default)]
pub(crate) struct ScopeNames {
    components: HashMap<String, ComponentOrigin>,
    nested_components: usize,
    private_nodes: HashSet<String>,
    top_level_pins: HashMap<String, String>,
}

#[derive(PartialEq, Eq)]
pub(crate) enum ComponentOrigin {
    Native,
    Expanded,
}

impl ScopeNames {
    pub(crate) fn claim_component(&mut self, name: &str, origin: ComponentOrigin) -> Result<()> {
        // Preserve the native assembler's existing policy for pairs of native devices.
        let expanded = origin == ComponentOrigin::Expanded;
        let previous = self.components.insert(name.to_uppercase(), origin);
        if previous.is_some_and(|previous| expanded || previous == ComponentOrigin::Expanded) {
            return Err(SpicError::Circuit(format!(
                "duplicate or colliding subcircuit component name '{name}'"
            )));
        }
        Ok(())
    }

    /// Count the components below the first level of calls.
    fn count_nested(&mut self, name: &str) -> Result<()> {
        self.nested_components += 1;
        if self.nested_components > MAX_NESTED_COMPONENTS {
            return Err(SpicError::Circuit(format!(
                "nested subcircuit calls expand to more than {MAX_NESTED_COMPONENTS} components at '{name}'"
            )));
        }
        Ok(())
    }

    pub(crate) fn check_native_nodes<'a>(
        &'a self,
        native: impl Iterator<Item = &'a String>,
    ) -> Result<()> {
        if self.private_nodes.is_empty() {
            return Ok(());
        }
        let collision = native
            .chain(self.top_level_pins.values())
            .filter(|name| self.private_nodes.contains(&name.to_ascii_uppercase()))
            .min();
        if let Some(name) = collision {
            return Err(SpicError::Circuit(format!(
                "subcircuit node name '{name}' collides with a top-level node"
            )));
        }
        Ok(())
    }

    fn claim_private_nodes(&mut self, scope: &InstanceScope) -> Result<()> {
        // Report the lowest conflicting name regardless of map iteration order.
        let mut collision = None;
        let private_nodes = scope.nodes.values().filter_map(|node| match node {
            ScopedNode::Private { name, used: true } => Some(name),
            _ => None,
        });
        for name in private_nodes {
            if !self.private_nodes.insert(name.to_ascii_uppercase())
                && collision.is_none_or(|earlier| name < earlier)
            {
                collision = Some(name);
            }
        }
        if let Some(name) = collision {
            return Err(SpicError::Circuit(format!(
                "subcircuit node name '{name}' collides with a private node in another scope"
            )));
        }
        Ok(())
    }
}

pub(crate) struct SubcircuitLibrary<'a> {
    definitions: HashMap<String, Definition<'a>>,
}

impl<'a> SubcircuitLibrary<'a> {
    pub(crate) fn from_specs(subcircuits: &'a [SubcircuitSpec]) -> Checked<Self> {
        let mut definitions = HashMap::new();
        for definition in subcircuits {
            if definitions
                .insert(definition.name.to_uppercase(), Definition::new(definition)?)
                .is_some()
            {
                return Err(Fault::from(SpicError::Circuit(format!(
                    "subcircuit '{}' is defined more than once",
                    definition.name
                )))
                .at(|| {
                    Some(Place::Definition {
                        name: definition.name.clone(),
                        card: None,
                        instance: None,
                    })
                }));
            }
        }
        let declared: HashSet<_> = definitions.values().flat_map(Definition::names).collect();
        for definition in definitions.values_mut() {
            definition.keep_models_using(&declared);
        }
        Ok(Self { definitions })
    }

    pub(crate) fn expand_instance(
        &self,
        component: &ComponentSpec,
        parameters: &mut Scope,
        names: &mut ScopeNames,
        emit: impl FnMut(&mut InstanceScope, &Scope, &SubcircuitBodySpec) -> Checked<()>,
    ) -> Checked<()> {
        self.walk_instance(component, parameters, names, |_| Ok(()), emit)
    }

    /// Like [`Self::expand_instance`], and also visit each call before its body.
    /// An error without a place is about the call itself.
    pub(crate) fn walk_instance(
        &self,
        component: &ComponentSpec,
        parameters: &mut Scope,
        names: &mut ScopeNames,
        enter: impl FnMut(&InstanceScope) -> Checked<()>,
        emit: impl FnMut(&mut InstanceScope, &Scope, &SubcircuitBodySpec) -> Checked<()>,
    ) -> Checked<()> {
        let mut frames = Vec::new();
        self.walk_frames(component, parameters, names, enter, emit, &mut frames)
            .map_err(|fault| fault.at(|| frames.last()?.current()))
    }

    fn walk_frames<'s>(
        &'s self,
        component: &ComponentSpec,
        parameters: &mut Scope,
        names: &mut ScopeNames,
        mut enter: impl FnMut(&InstanceScope) -> Checked<()>,
        mut emit: impl FnMut(&mut InstanceScope, &Scope, &SubcircuitBodySpec) -> Checked<()>,
        frames: &mut Vec<ExpansionFrame<'a>>,
    ) -> Checked<()> {
        names.claim_component(&component.name, ComponentOrigin::Expanded)?;
        let fields = component.raw_fields.get(1..).unwrap_or_default();
        let call = self.resolve_call(&component.name, fields, Some(&component.pins))?;
        // A body may use its pins in reverse order. Keep the first spelling
        // from the instance call when multiple pins connect to the same net.
        let scope = InstanceScope::new(component.name.clone(), &call, parameters, |pin| {
            names
                .top_level_pins
                .entry(pin.to_ascii_uppercase())
                .or_insert_with(|| pin.to_owned())
                .clone()
        })?;
        enter(&scope)?;
        frames.push(ExpansionFrame::new(scope));
        let mut active_definitions = HashSet::from([call.definition.spec.name.as_str()]);

        // The frame stack limits the active call path to one instance per definition
        // while allowing repeated instances in sibling branches.
        while !frames.is_empty() {
            let nested = frames.len() > 1;
            let Some(frame) = frames.last_mut() else {
                break;
            };
            let Some(body_element) = frame.body.next() else {
                // Nothing is left to read, so an error is about the call.
                if let Some(frame) = frames.pop() {
                    names.claim_private_nodes(&frame.scope)?;
                    active_definitions.remove(frame.scope.definition.name.as_str());
                    parameters.leave(frame.scope.hidden);
                }
                continue;
            };

            if is_declaration(body_element) {
                continue;
            }
            let element_name = frame.scope.element_name(&body_element.name);
            validate_fields(body_element, &element_name)?;
            if nested {
                names.count_nested(&element_name)?;
            }
            names.claim_component(&element_name, ComponentOrigin::Expanded)?;
            if body_element.kind != SubcircuitBodyKind::SubcircuitInstance {
                emit(&mut frame.scope, parameters, body_element)?;
                continue;
            }

            let call = self.resolve_call(&element_name, &body_element.fields[1..], None)?;
            if !active_definitions.insert(&call.definition.spec.name) {
                let cycle = frames
                    .iter()
                    .map(|frame| frame.scope.definition.name.as_str())
                    .chain(std::iter::once(call.definition.spec.name.as_str()))
                    .collect::<Vec<_>>()
                    .join(" -> ");
                return Err(SpicError::Circuit(format!(
                    "recursive subcircuit instance '{element_name}' ({cycle})"
                ))
                .into());
            }

            let scope = InstanceScope::new(element_name, &call, parameters, |pin| {
                frame.scope.node_name(pin)
            })?;
            enter(&scope)?;
            frames.push(ExpansionFrame::new(scope));
        }
        Ok(())
    }

    fn resolve_call<'call>(
        &'call self,
        instance_name: &str,
        fields: &'call [String],
        top_level_pins: Option<&'call [String]>,
    ) -> Result<SubcircuitCall<'call, 'a>> {
        let (fields, parameters) = fields.split_at(NetlistParser::port_count(fields));
        let Some((definition_name, actual_pins)) = fields.split_last() else {
            return Err(SpicError::Circuit(format!(
                "subcircuit instance '{instance_name}' has no subcircuit name"
            )));
        };

        if let Some(definition) = self.get(definition_name) {
            let pins = top_level_pins.unwrap_or(actual_pins);
            let expected = definition.spec.external_nodes.len();
            if pins.len() != expected {
                return Err(SpicError::Circuit(format!(
                    "subcircuit '{}' instance '{instance_name}' expects {expected} pins, got {}",
                    definition.spec.name,
                    pins.len()
                )));
            }
            return Ok(SubcircuitCall {
                definition,
                connected_pins: Some(pins),
                parameters,
            });
        }

        // Older top-level decks put the definition first and used instance-local
        // nodes for the formal pins. A resolved standard name-last call takes precedence.
        if top_level_pins.is_some() {
            if let Some(definition) = self.get(&fields[0]) {
                return Ok(SubcircuitCall {
                    definition,
                    connected_pins: None,
                    parameters,
                });
            }
        }

        Err(SpicError::Circuit(format!(
            "subcircuit '{definition_name}' referenced by '{instance_name}' is not defined"
        )))
    }

    fn get(&self, name: &str) -> Option<&Definition<'a>> {
        self.definitions.get(&name.to_uppercase())
    }
}

fn validate_fields(element: &SubcircuitBodySpec, element_name: &str) -> Result<()> {
    let fields: Vec<&str> = element.fields.iter().map(String::as_str).collect();
    if let Some(model) = node_fields::joined_model(&fields) {
        return Err(SpicError::Circuit(node_fields::grouping_message(
            element_name,
            model,
        )));
    }
    if let Some(control) = node_fields::expression_control(&fields) {
        let message = node_fields::expression_message(element_name, control);
        return Err(SpicError::Circuit(message));
    }
    let expected = element.kind.minimum_fields();
    let actual = element.fields.len();
    if actual < expected {
        return Err(SpicError::Circuit(format!(
            "subcircuit element '{element_name}' expects at least {expected} fields, got {actual}"
        )));
    }
    Ok(())
}

struct SubcircuitCall<'call, 'a> {
    definition: &'call Definition<'a>,
    connected_pins: Option<&'call [String]>,
    parameters: &'call [String],
}

struct ExpansionFrame<'a> {
    scope: InstanceScope<'a>,
    body: slice::Iter<'a, SubcircuitBodySpec>,
}

impl<'a> ExpansionFrame<'a> {
    fn new(scope: InstanceScope<'a>) -> Self {
        Self {
            body: scope.definition.body.iter(),
            scope,
        }
    }

    /// The card read last.
    fn current(&self) -> Option<Place> {
        let read = self.scope.definition.body.len() - self.body.len();
        let card = read.checked_sub(1)?;
        let name = &self.scope.definition.body[card].name;
        Some(Place::Definition {
            name: self.scope.definition.name.clone(),
            card: Some(card),
            instance: Some(self.scope.element_name(name)),
        })
    }
}

pub(crate) struct InstanceScope<'a> {
    pub(crate) definition: &'a SubcircuitSpec,
    /// Local models, if they depend on the parameters of this instance.
    pub(crate) models: Option<Rc<Vec<ModelSpec>>>,
    /// Parameters of the caller to restore at the end.
    hidden: Hidden,
    control_branches: HashMap<String, &'a SubcircuitBodySpec>,
    path: String,
    nodes: HashMap<String, ScopedNode>,
}

enum ScopedNode {
    Bound(String),
    Private { name: String, used: bool },
}

impl<'a> InstanceScope<'a> {
    fn new(
        path: String,
        call: &SubcircuitCall<'_, 'a>,
        parameters: &mut Scope,
        mut parent_node_name: impl FnMut(&str) -> String,
    ) -> Checked<Self> {
        // F and H may precede their controlling voltage source. Resolve only
        // against this definition, even when an outer scope has the same name.
        // The assembler checks a B card's output kind with its normal parser.
        let definition = call.definition.spec;
        let control_branches = definition
            .body
            .iter()
            .filter(|element| {
                matches!(
                    element.kind,
                    SubcircuitBodyKind::VoltageSource
                        | SubcircuitBodyKind::VoltageControlledVoltageSource
                        | SubcircuitBodyKind::CurrentControlledVoltageSource
                        | SubcircuitBodyKind::BehavioralSource
                )
            })
            .map(|element| (element.name.to_ascii_lowercase(), element))
            .collect();
        let located = |mut fault: Fault| {
            if let SpicError::Circuit(message) = &mut fault.error {
                *message = format!("subcircuit instance '{path}': {message}");
            }
            fault
        };
        let hidden = parameters
            .enter(call.definition, call.parameters)
            .map_err(located)?;
        let models = call.definition.bind_models(parameters).map_err(located)?;
        let mut scope = Self {
            definition,
            hidden,
            models: models.map(Rc::new),
            path,
            control_branches,
            nodes: HashMap::from([("0".to_string(), ScopedNode::Bound("0".to_string()))]),
        };
        for (index, formal_pin) in definition.external_nodes.iter().enumerate() {
            let bound_node = match call.connected_pins {
                Some(pins) => ScopedNode::Bound(parent_node_name(&pins[index])),
                None => ScopedNode::Private {
                    name: scope.element_name(formal_pin),
                    used: false,
                },
            };
            if scope
                .nodes
                .insert(formal_pin.to_ascii_uppercase(), bound_node)
                .is_some()
            {
                return Err(Fault::from(SpicError::Circuit(format!(
                    "subcircuit '{}' instance '{}' repeats formal pin '{formal_pin}' or uses ground as a formal pin",
                    definition.name, scope.path
                )))
                .at(|| {
                    Some(Place::Definition {
                        name: definition.name.clone(),
                        card: None,
                        instance: Some(scope.path.clone()),
                    })
                }));
            }
        }
        // A pin called GND keeps the net of the caller.
        scope
            .nodes
            .entry("GND".to_string())
            .or_insert_with(|| ScopedNode::Bound("0".to_string()));
        Ok(scope)
    }

    /// The net of a pin called GND that the call does not tie to ground.
    pub(crate) fn floating_ground(&self) -> Option<&str> {
        match self.nodes.get("GND")? {
            ScopedNode::Bound(name) if is_ground(name) => None,
            ScopedNode::Bound(name) | ScopedNode::Private { name, .. } => Some(name),
        }
    }

    pub(crate) fn element_name(&self, name: &str) -> String {
        format!("{}.{name}", self.path)
    }

    pub(crate) fn control_branch(&self, name: &str, owner: &str) -> Result<&'a SubcircuitBodySpec> {
        let source = self
            .control_branches
            .get(&name.to_ascii_lowercase())
            .copied()
            .ok_or_else(|| {
                SpicError::Circuit(format!(
                    "subcircuit element '{owner}' requires a local independent voltage source or E/H/B voltage branch '{}'",
                    self.element_name(name)
                ))
            })?;
        validate_fields(source, &self.element_name(&source.name))?;
        Ok(source)
    }

    // Looking ahead to a controlling branch must not declare its private
    // terminals before a preceding element supplies their spelling.
    pub(crate) fn sense_node_name(&self, name: &str) -> String {
        match self.nodes.get(&name.to_ascii_uppercase()) {
            Some(ScopedNode::Bound(bound) | ScopedNode::Private { name: bound, .. }) => {
                bound.clone()
            }
            None => self.element_name(name),
        }
    }

    pub(crate) fn node_name(&mut self, name: &str) -> String {
        let path = &self.path;
        match self
            .nodes
            .entry(name.to_ascii_uppercase())
            .or_insert_with(|| ScopedNode::Private {
                name: format!("{path}.{name}"),
                used: true,
            }) {
            ScopedNode::Bound(name) => name.clone(),
            ScopedNode::Private { name, used } => {
                *used = true;
                name.clone()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::{ComponentKind, ComponentPayload, SubcircuitPassiveKind};

    #[test]
    fn library_expands_standard_instance_with_case_insensitive_formal_bindings() {
        let subcircuit = SubcircuitSpec {
            name: "NOR".to_string(),
            models: Vec::new(),
            external_nodes: vec!["a".to_string(), "b".to_string(), "y".to_string()],
            body: vec![SubcircuitBodySpec::parse("R1 Y 0 1k").expect("body element")],
        };
        let library = SubcircuitLibrary::from_specs(std::slice::from_ref(&subcircuit)).unwrap();
        let component = ComponentSpec {
            name: "X1".to_string(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec!["in_a".to_string(), "in_b".to_string(), "out".to_string()],
            payload: ComponentPayload::Raw,
            raw_fields: vec![
                "X1".to_string(),
                "in_a".to_string(),
                "in_b".to_string(),
                "out".to_string(),
                "nor".to_string(),
            ],
            source_line: String::new(),
        };

        let mut expanded = Vec::new();
        library
            .expand_instance(
                &component,
                &mut Scope::default(),
                &mut ScopeNames::default(),
                |scope, _, body| {
                    expanded.push((
                        scope.element_name(&body.name),
                        scope.node_name(&body.fields[1]),
                        scope.node_name(&body.fields[2]),
                    ));
                    Ok(())
                },
            )
            .expect("subcircuit should resolve");

        assert_eq!(
            expanded,
            [("X1.R1".to_string(), "out".to_string(), "0".to_string())]
        );
    }

    #[test]
    fn library_expands_deep_calls_with_an_explicit_stack() {
        let depth = 1024;
        let mut definitions = (0..depth)
            .map(|index| {
                SubcircuitSpec::from_body_lines(
                    format!("LEVEL{index}"),
                    vec!["p".into()],
                    vec![format!("Xnext p LEVEL{}", index + 1)],
                )
            })
            .collect::<Vec<_>>();
        definitions.push(SubcircuitSpec::from_body_lines(
            format!("LEVEL{depth}"),
            vec!["p".into()],
            vec!["R1 p 0 1k".into()],
        ));
        let library = SubcircuitLibrary::from_specs(&definitions).unwrap();
        let component = ComponentSpec {
            name: "Xroot".into(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec!["input".into()],
            payload: ComponentPayload::Raw,
            raw_fields: vec!["Xroot".into(), "input".into(), "LEVEL0".into()],
            source_line: String::new(),
        };
        let mut leaf_count = 0;

        library
            .expand_instance(
                &component,
                &mut Scope::default(),
                &mut ScopeNames::default(),
                |scope, _, element| {
                    leaf_count += 1;
                    let element_path = scope.element_name(&element.name);
                    assert_eq!(element_path.split('.').count(), depth + 2);
                    assert_eq!(scope.node_name("p"), "input");
                    assert_eq!(scope.node_name("0"), "0");
                    Ok(())
                },
            )
            .expect("acyclic calls should expand without recursive stack use");

        assert_eq!(leaf_count, 1);
    }

    #[test]
    fn only_components_below_the_first_level_count_towards_the_limit() {
        let definitions = [
            ("outer", vec!["R1 p 0 1k", "X1 p inner"]),
            ("inner", vec!["R1 p 0 1k", "R2 p 0 1k"]),
        ]
        .map(|(name, body)| {
            let body = body.into_iter().map(str::to_owned).collect();
            SubcircuitSpec::from_body_lines(name, vec!["p".into()], body)
        });
        let library = SubcircuitLibrary::from_specs(&definitions).unwrap();
        let component = ComponentSpec {
            name: "X1".into(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec!["a".into()],
            payload: ComponentPayload::Raw,
            raw_fields: ["X1", "a", "outer"].map(str::to_owned).to_vec(),
            source_line: String::new(),
        };
        let expand = |used: usize| {
            let mut names = ScopeNames {
                nested_components: used,
                ..ScopeNames::default()
            };
            library.expand_instance(&component, &mut Scope::default(), &mut names, |_, _, _| {
                Ok(())
            })
        };
        expand(MAX_NESTED_COMPONENTS - 2).unwrap();
        let error = expand(MAX_NESTED_COMPONENTS - 1)
            .unwrap_err()
            .error
            .to_string();
        assert!(
            error.contains("1000000 components at 'X1.X1.R2'"),
            "{error}"
        );
    }

    #[test]
    fn body_element_parser_classifies_supported_subcircuit_lines() {
        assert!(matches!(
            SubcircuitBodySpec::parse("R1 a b 1k"),
            Some(SubcircuitBodySpec {
                kind: SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Resistor),
                ref name,
                ..
            }) if name == "R1"
        ));
        assert!(matches!(
            SubcircuitBodySpec::parse("M1 y a 0 0 CMOSN W=5u L=1u"),
            Some(SubcircuitBodySpec {
                kind: SubcircuitBodyKind::Mosfet,
                ref name,
                ..
            }) if name == "M1"
        ));
        assert!(matches!(
            SubcircuitBodySpec::parse("X1 y a leaf"),
            Some(SubcircuitBodySpec {
                kind: SubcircuitBodyKind::SubcircuitInstance,
                ref name,
                ..
            }) if name == "X1"
        ));
        assert!(matches!(
            SubcircuitBodySpec::parse("Z1 a b 1"),
            Some(SubcircuitBodySpec {
                kind: SubcircuitBodyKind::Unsupported { designator: 'Z' },
                ref name,
                ..
            }) if name == "Z1"
        ));
        assert!(SubcircuitBodySpec::parse("* ignored").is_none());
    }
}
