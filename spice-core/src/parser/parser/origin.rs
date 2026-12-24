//! The cards behind each part of a document. A document can lose its source
//! text, so keep only positions here and read each card from the document.
use super::{
    source::{assignment_offset, contains_field, message_of, quoted_parts, CardText, Source},
    NetlistParser,
};
use crate::{
    netlist::{
        fault::{Fault, Place},
        subcircuit::parameters::HEADER,
        ComponentKind, ModelSpec, NetlistDocument, SubcircuitBodyKind,
    },
    SpicError,
};
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Origin {
    source: Arc<Source>,
    /// Card of each top-level device.
    pub(super) components: Vec<usize>,
    pub(super) definitions: Vec<DefinitionOrigin>,
    pub(super) models: Vec<usize>,
    /// The cards that the document does not keep as they are.
    pub(super) directives: Vec<(usize, String)>,
}

#[derive(Debug, Default)]
pub(super) struct DefinitionOrigin {
    pub(super) header: (usize, String),
    pub(super) body: Vec<usize>,
    pub(super) models: Vec<usize>,
}

impl Origin {
    pub(super) fn new(source: Arc<Source>) -> Self {
        Self {
            source,
            components: Vec::new(),
            definitions: Vec::new(),
            models: Vec::new(),
            directives: Vec::new(),
        }
    }

    /// Say where the card at fault was written.
    pub(crate) fn locate(&self, document: &NetlistDocument, fault: Fault) -> SpicError {
        let Fault {
            error,
            place,
            model,
        } = fault;
        let place = place.as_deref();
        if let Some((name, key)) = &model {
            if let Some(card) = self.model_card(document, place, name) {
                let offset = assignment_offset(card.text, key);
                return self.source.locate(&card, offset, error);
            }
        }
        match place.and_then(|place| self.card(document, place, &error)) {
            Some(card) => self.source.locate(&card, None, error),
            None => error,
        }
    }

    fn card<'a>(
        &'a self,
        document: &'a NetlistDocument,
        place: &'a Place,
        error: &SpicError,
    ) -> Option<CardText<'a>> {
        match place {
            Place::Component(index) => Some(CardText {
                card: *self.components.get(*index)?,
                text: &document.components.get(*index)?.source_line,
                scope: None,
                instance: None,
            }),
            Place::Definition {
                name,
                card,
                instance,
            } => {
                let index = definition_index(document, name)?;
                let (spec, origin) = (&document.subcircuits[index], self.definitions.get(index)?);
                let body = card.and_then(|card| Some((spec.body.get(card)?, card)));
                let (card, text) = match body.filter(|(body, _)| body.name != HEADER) {
                    Some((body, card)) => (*origin.body.get(card)?, body.source_line.as_str()),
                    None => (origin.header.0, origin.header.1.as_str()),
                };
                Some(CardText {
                    card,
                    text,
                    scope: Some(&spec.name),
                    instance: instance.as_deref(),
                })
            }
            Place::InitialConditions => {
                let message = message_of(error);
                let cards = || self.cards(&[".IC"]);
                let quoted = cards().find(|card| contains_field(card.text, &message));
                quoted.or_else(|| cards().next())
            }
            Place::Temperature => self.cards(&[".TEMP"]).next(),
        }
    }

    fn model_card<'a>(
        &'a self,
        document: &'a NetlistDocument,
        place: Option<&'a Place>,
        name: &str,
    ) -> Option<CardText<'a>> {
        // The last of two models with one name is in use.
        let find = |models: &'a [ModelSpec], cards: &[usize]| {
            let index = models
                .iter()
                .rposition(|model| model.name.eq_ignore_ascii_case(name))?;
            Some((*cards.get(index)?, models[index].source_line.as_str()))
        };
        let instance = match place {
            Some(Place::Definition { name, instance, .. }) => {
                let index = definition_index(document, name)?;
                let (spec, origin) = (&document.subcircuits[index], self.definitions.get(index)?);
                if let Some((card, text)) = find(&spec.models, &origin.models) {
                    return Some(CardText {
                        card,
                        text,
                        scope: Some(&spec.name),
                        instance: instance.as_deref(),
                    });
                }
                instance.as_deref()
            }
            _ => None,
        };
        let (card, text) = find(&document.models, &self.models)?;
        Some(CardText {
            card,
            text,
            scope: None,
            instance,
        })
    }

    /// Find the card of an error that a run reports. A run only knows the
    /// names of devices and what the analysis cards ask for.
    pub(crate) fn locate_run(&self, document: &NetlistDocument, error: SpicError) -> SpicError {
        let message = message_of(&error);
        let words: Vec<_> = message
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .collect();
        let names_directive = |card: &CardText<'_>| {
            let keyword = keyword(card.text);
            words.iter().any(|word| word.eq_ignore_ascii_case(keyword))
        };
        let is_run_error = matches!(
            error,
            SpicError::Parse(_)
                | SpicError::Circuit(_)
                | SpicError::Analysis(_)
                | SpicError::NodeNotFound(_)
        );
        if !is_run_error || self.source.is_located(&message) {
            return error;
        }
        let cards = || self.cards(&[]);
        let quoted = cards().find(|card| contains_field(card.text, &message));
        if let Some(card) = quoted.or_else(|| cards().find(names_directive)) {
            return self.source.locate(&card, None, error);
        }
        let devices = quoted_parts(&message);
        let place = devices
            .into_iter()
            .find_map(|(_, path)| device_place(document, path));
        let fault = Fault::from(error).at(|| place);
        self.locate(document, fault)
    }

    /// The directives with one of these keywords, or all.
    fn cards<'a>(&'a self, keywords: &'a [&str]) -> impl Iterator<Item = CardText<'a>> {
        self.directives
            .iter()
            .filter(|(_, text)| {
                let keyword = keyword(text);
                keywords.is_empty() || keywords.iter().any(|k| k.eq_ignore_ascii_case(keyword))
            })
            .map(|(card, text)| CardText {
                card: *card,
                text,
                scope: None,
                instance: None,
            })
    }
}

fn keyword(card: &str) -> &str {
    let words = NetlistParser::split_line_before_comment(card);
    words.first().copied().unwrap_or_default()
}

fn definition_index(document: &NetlistDocument, name: &str) -> Option<usize> {
    // If two definitions share a name, the second one is the mistake.
    let mut definitions = document.subcircuits.iter();
    definitions.rposition(|spec| spec.name.eq_ignore_ascii_case(name))
}

/// The card of a device from its flattened name. A name may contain a dot.
fn device_place(document: &NetlistDocument, path: &str) -> Option<Place> {
    let tail = |name: &str, rest: &str| -> Option<usize> {
        let (start, tail) = rest.split_at_checked(name.len())?;
        let matches =
            start.eq_ignore_ascii_case(name) && (tail.is_empty() || tail.starts_with('.'));
        matches.then_some(tail.len())
    };
    let (index, mut left) = document
        .components
        .iter()
        .enumerate()
        .filter_map(|(index, component)| Some((index, tail(&component.name, path)?)))
        .min_by_key(|(_, left)| *left)?;
    let component = &document.components[index];
    let mut place = Place::Component(index);
    let mut call =
        (component.kind == ComponentKind::SubcircuitInstance).then_some(&component.raw_fields);
    while left > 0 {
        let fields = call?.get(1..)?;
        let target = fields[..NetlistParser::port_count(fields)].last()?;
        let spec = &document.subcircuits[definition_index(document, target)?];
        let rest = &path[path.len() - left + 1..];
        let (card, next) = spec
            .body
            .iter()
            .enumerate()
            .filter_map(|(card, body)| Some((card, tail(&body.name, rest)?)))
            .min_by_key(|(_, left)| *left)?;
        let body = &spec.body[card];
        call = (body.kind == SubcircuitBodyKind::SubcircuitInstance).then_some(&body.fields);
        place = Place::Definition {
            name: spec.name.clone(),
            card: Some(card),
            instance: Some(path.to_owned()),
        };
        left = next;
    }
    Some(place)
}
