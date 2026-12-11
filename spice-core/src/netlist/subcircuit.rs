use super::{ComponentSpec, SubcircuitSpec};
use crate::{Result, SpicError};
use std::collections::HashMap;

pub(crate) struct SubcircuitLibrary<'a> {
    definitions: HashMap<String, &'a SubcircuitSpec>,
}

impl<'a> SubcircuitLibrary<'a> {
    pub(crate) fn from_specs(subcircuits: &'a [SubcircuitSpec]) -> Self {
        let definitions = subcircuits
            .iter()
            .map(|subcircuit| (subcircuit.name.to_uppercase(), subcircuit))
            .collect();
        Self { definitions }
    }

    pub(crate) fn resolve_instance(
        &self,
        component: &'a ComponentSpec,
    ) -> Result<SubcircuitInstance<'a>> {
        let Some(first_arg) = component.raw_fields.get(1) else {
            return Err(SpicError::Circuit(format!(
                "subcircuit instance '{}' has no subcircuit name or pins",
                component.name
            )));
        };

        let first_arg_is_subcircuit = self.contains(first_arg);
        let subcircuit_name = if first_arg_is_subcircuit {
            first_arg.as_str()
        } else if let Some(last_arg) = component.raw_fields.last() {
            last_arg.as_str()
        } else {
            return Err(SpicError::Circuit(format!(
                "subcircuit instance '{}' has no subcircuit name",
                component.name
            )));
        };

        let Some(definition) = self.get(subcircuit_name) else {
            return Err(SpicError::Circuit(format!(
                "subcircuit '{subcircuit_name}' referenced by '{}' is not defined",
                component.name
            )));
        };

        Ok(SubcircuitInstance {
            instance_name: &component.name,
            definition,
            pins: component.pins.iter().map(String::as_str).collect(),
            external_nodes_are_scoped: first_arg_is_subcircuit,
        })
    }

    fn contains(&self, subcircuit_name: &str) -> bool {
        self.definitions
            .contains_key(&subcircuit_name.to_uppercase())
    }

    fn get(&self, subcircuit_name: &str) -> Option<&'a SubcircuitSpec> {
        self.definitions
            .get(&subcircuit_name.to_uppercase())
            .copied()
    }
}

pub(crate) struct SubcircuitInstance<'a> {
    pub(crate) instance_name: &'a str,
    pub(crate) definition: &'a SubcircuitSpec,
    pub(crate) pins: Vec<&'a str>,
    pub(crate) external_nodes_are_scoped: bool,
}

impl<'a> SubcircuitInstance<'a> {
    pub(crate) fn external_node_binding(&self, index: usize) -> ExternalNodeBinding<'a> {
        if self.external_nodes_are_scoped {
            ExternalNodeBinding::Scoped
        } else if let Some(pin) = self.pins.get(index) {
            ExternalNodeBinding::Connected(pin)
        } else {
            ExternalNodeBinding::Unconnected
        }
    }
}

pub(crate) enum ExternalNodeBinding<'a> {
    Connected(&'a str),
    Scoped,
    Unconnected,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::{
        ComponentKind, ComponentPayload, SubcircuitBodyKind, SubcircuitBodySpec,
        SubcircuitPassiveKind,
    };

    #[test]
    fn library_resolves_standard_instance_name_pins_and_definition() {
        let subcircuit = SubcircuitSpec {
            name: "NOR".to_string(),
            external_nodes: vec!["a".to_string(), "b".to_string(), "y".to_string()],
            body: vec![SubcircuitBodySpec::parse("R1 y 0 1k").expect("body element")],
        };
        let library = SubcircuitLibrary::from_specs(std::slice::from_ref(&subcircuit));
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
                "NOR".to_string(),
            ],
            source_line: "X1 in_a in_b out NOR".to_string(),
        };

        let instance = library
            .resolve_instance(&component)
            .expect("subcircuit should resolve");

        assert_eq!(instance.instance_name, "X1");
        assert_eq!(instance.definition.name, "NOR");
        assert!(matches!(
            instance.external_node_binding(0),
            ExternalNodeBinding::Connected("in_a")
        ));
        assert!(matches!(
            instance.external_node_binding(3),
            ExternalNodeBinding::Unconnected
        ));
    }

    #[test]
    fn library_reports_undefined_subcircuit_with_instance_owner() {
        let library = SubcircuitLibrary::from_specs(&[]);
        let component = ComponentSpec {
            name: "X1".to_string(),
            kind: ComponentKind::SubcircuitInstance,
            pins: vec!["a".to_string()],
            payload: ComponentPayload::Raw,
            raw_fields: vec!["X1".to_string(), "a".to_string(), "MISSING".to_string()],
            source_line: "X1 a MISSING".to_string(),
        };

        let error = match library.resolve_instance(&component) {
            Ok(_) => panic!("undefined subcircuit should be explicit"),
            Err(error) => error,
        };

        assert!(error.to_string().contains("subcircuit 'MISSING'"));
        assert!(error.to_string().contains("'X1'"));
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
