//! The cards behind each part of a document. A document can lose its source
//! text, so keep only positions here and read each card from the document.
use super::{
    source::{
        assignment_offset, contains_field, message_of, occurrences, quoted_parts, CardText, Source,
    },
    NetlistParser,
};
use crate::{
    netlist::{
        fault::{Fault, Place},
        subcircuit::parameters::HEADER,
        AnalysisSpec, ComponentKind, ModelSpec, NetlistDocument, SubcircuitBodyKind,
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
    /// The document does not keep the following cards as they are.
    /// This has one for each analysis of the document.
    pub(super) analyses: Vec<(usize, String)>,
    /// The `.PRINT DISTO` card.
    pub(super) disto_output: Option<(usize, String)>,
    pub(super) temperature: Option<(usize, String)>,
    pub(super) initial_cards: Vec<(usize, String)>,
    /// Position in `initial_cards` and offset of each `.IC` voltage.
    pub(super) initial_voltages: Vec<(usize, usize)>,
    /// The `.PARAM` cards.
    pub(super) parameters: Vec<(usize, String)>,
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
            analyses: Vec::new(),
            disto_output: None,
            temperature: None,
            initial_cards: Vec::new(),
            initial_voltages: Vec::new(),
            parameters: Vec::new(),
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
            Some((card, offset)) => self.source.locate(&card, offset, error),
            // Such as a deck without devices.
            None => self.source.in_deck(error),
        }
    }

    /// The card of a place, and the offset of the field if it is known.
    fn card<'a>(
        &'a self,
        document: &'a NetlistDocument,
        place: &'a Place,
        error: &SpicError,
    ) -> Option<(CardText<'a>, Option<usize>)> {
        let card = match place {
            Place::Component(index) => self.component(document, *index)?,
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
                CardText {
                    card,
                    text,
                    scope: Some(&spec.name),
                    instance: instance.as_deref(),
                }
            }
            Place::InitialVoltage(entry) => {
                let (card, offset) = *self.initial_voltages.get(*entry)?;
                return Some((directive(self.initial_cards.get(card)?), Some(offset)));
            }
            Place::Parameter(name) => {
                let cards = self.parameters.iter().rev().map(directive);
                let mut found = cards.map(|card| {
                    let offset = assignment_offset(card.text, name);
                    (card, offset)
                });
                return found.find(|(_, offset)| offset.is_some());
            }
            Place::Temperature => directive(self.temperature.as_ref()?),
            Place::UserOfQuoted => {
                let index = user_of_quoted(document, &message_of(error))?;
                self.component(document, index)?
            }
        };
        Some((card, None))
    }

    fn component<'a>(&self, document: &'a NetlistDocument, index: usize) -> Option<CardText<'a>> {
        Some(CardText {
            card: *self.components.get(index)?,
            text: &document.components.get(index)?.source_line,
            scope: None,
            instance: None,
        })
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

    /// Say where an analysis or a report of the document was written.
    pub(crate) fn locate_analysis(&self, analysis: usize, error: SpicError) -> SpicError {
        match self.analyses.get(analysis).filter(|_| is_run_error(&error)) {
            Some(card) => self.source.locate(&directive(card), None, error),
            None => error,
        }
    }

    /// Find the card of an error that the run of an analysis reports. The
    /// solvers only know the names of devices and nodes. Leave the error as
    /// it is if they do not lead to one card.
    pub(crate) fn locate_run(
        &self,
        document: &NetlistDocument,
        analysis: Option<usize>,
        error: SpicError,
    ) -> SpicError {
        if !is_run_error(&error) {
            return error;
        }
        match self.blame(document, analysis, &error) {
            Some(Blame::Analysis) => match analysis {
                Some(analysis) => self.locate_analysis(analysis, error),
                None => error,
            },
            Some(Blame::Output) => match &self.disto_output {
                Some(card) => self.source.locate(&directive(card), None, error),
                None => error,
            },
            Some(Blame::Place(place)) => {
                self.locate(document, Fault::from(error).at(|| Some(place)))
            }
            None => error,
        }
    }

    fn blame(
        &self,
        document: &NetlistDocument,
        analysis: Option<usize>,
        error: &SpicError,
    ) -> Option<Blame> {
        let message = message_of(error);
        let spec = analysis.and_then(|index| document.analyses.get(index));
        let is_node = matches!(error, SpicError::NodeNotFound(_));
        if let Some(AnalysisSpec::DistortionSweep(_)) = spec {
            if is_node || message.starts_with("distortion reference") {
                let is_printed = self.disto_output.is_some();
                return Some(if is_printed {
                    Blame::Output
                } else {
                    Blame::Analysis
                });
            }
        }
        // The device is right at other temperatures.
        if message.contains("°C") && spec.is_some_and(sweeps_temperature) {
            return Some(Blame::Analysis);
        }
        // A run only parses the card of its analysis.
        let names = quoted_parts(&message);
        if names.is_empty() || matches!(error, SpicError::Parse(_)) {
            return Some(Blame::Analysis);
        }
        // The first name is the subject of a message.
        for (_, name) in names {
            if message.contains(".IC voltage for") {
                // The last of several voltages of one node is in use.
                let mut entries = document.initial_voltages.iter();
                let entry = entries.rposition(|(node, _)| node.eq_ignore_ascii_case(name));
                return entry.map(|entry| Blame::Place(Place::InitialVoltage(entry)));
            }
            let start = message.substr_range(name).map_or(0, |range| range.start);
            let before = message[..start].trim_end_matches(['\'', '(']).trim_end();
            let role = before.rsplit(char::is_whitespace).next().unwrap_or(before);
            let roles = ["node", "output", "V"];
            let is_node = is_node || roles.iter().any(|node| role.eq_ignore_ascii_case(node));
            let device = match is_node {
                true => Device::None,
                false => device_place(document, name),
            };
            if spec.is_some_and(|spec| asks_for(spec, name, !matches!(device, Device::None))) {
                return Some(Blame::Analysis);
            }
            match device {
                Device::One(place) => return Some(Blame::Place(place)),
                // The second one is too many.
                Device::Last(place) if message.contains("duplicate") => {
                    return Some(Blame::Place(place))
                }
                Device::Last(_) => return None,
                Device::None => {}
            }
        }
        None
    }
}

/// The card that a failed run is about.
enum Blame {
    /// The card of the analysis itself.
    Analysis,
    /// The card that names the output of a distortion analysis.
    Output,
    Place(Place),
}

/// The other errors describe the state of the solver.
fn is_run_error(error: &SpicError) -> bool {
    matches!(
        error,
        SpicError::Parse(_)
            | SpicError::Circuit(_)
            | SpicError::Analysis(_)
            | SpicError::NodeNotFound(_)
    )
}

fn sweeps_temperature(spec: &AnalysisSpec) -> bool {
    let is_temperature = |target: &str| target.eq_ignore_ascii_case("TEMP");
    match spec {
        AnalysisSpec::DcSweep { source, .. } => is_temperature(source),
        AnalysisSpec::NestedDcSweep { inner, outer } => {
            is_temperature(&inner.target) || is_temperature(&outer.target)
        }
        AnalysisSpec::Step(line) => {
            let words = NetlistParser::split_line_before_comment(line);
            words.get(1).is_some_and(|word| is_temperature(word))
        }
        _ => false,
    }
}

/// Whether the card of an analysis contains this name. A node can have the
/// name of a device, so a device only counts where the card asks for one.
fn asks_for(spec: &AnalysisSpec, name: &str, is_device: bool) -> bool {
    let is = |field: &str| field.eq_ignore_ascii_case(name);
    let (devices, nodes): (&[&str], &[&str]) = match spec {
        AnalysisSpec::DcSweep { source, .. } => (&[source], &[]),
        AnalysisSpec::NestedDcSweep { inner, outer } => (&[&inner.target, &outer.target], &[]),
        AnalysisSpec::TransferFunction {
            output_node,
            input_source,
        } => (&[input_source], &[output_node]),
        AnalysisSpec::DifferentialTransfer {
            output_positive,
            output_negative,
            input_source,
        } => (&[input_source], &[output_positive, output_negative]),
        AnalysisSpec::CurrentTransfer {
            output_source,
            input_source,
        } => (&[output_source, input_source], &[]),
        AnalysisSpec::NoiseSweep(sweep) => (
            &[&sweep.input_source],
            &[&sweep.output_node, &sweep.ref_node],
        ),
        AnalysisSpec::Sensitivity(line) | AnalysisSpec::PoleZero(line) => {
            let words = NetlistParser::split_line_before_comment(line);
            let output = words.get(1..).unwrap_or_default().join(" ");
            let source = NetlistParser::current_probe(&output);
            let is_node = || !occurrences(&output, name).is_empty();
            return source.map_or_else(|| !is_device && is_node(), is);
        }
        _ => return false,
    };
    devices.iter().any(|field| is(field)) || !is_device && nodes.iter().any(|field| is(field))
}

fn directive((card, text): &(usize, String)) -> CardText<'_> {
    CardText {
        card: *card,
        text,
        scope: None,
        instance: None,
    }
}

fn definition_index(document: &NetlistDocument, name: &str) -> Option<usize> {
    // If two definitions share a name, the second one is the mistake.
    let mut definitions = document.subcircuits.iter();
    definitions.rposition(|spec| spec.name.eq_ignore_ascii_case(name))
}

fn user_of_quoted(document: &NetlistDocument, message: &str) -> Option<usize> {
    document
        .components
        .iter()
        .position(|component| contains_field(&component.raw_fields[1..].join(" "), message))
}

/// The cards of the devices with one name.
enum Device {
    None,
    One(Place),
    /// The last one of several.
    Last(Place),
}

/// The card of a device from its flattened name. A name may contain a dot.
fn device_place(document: &NetlistDocument, path: &str) -> Device {
    let mut is_repeated = false;
    match last_device(document, path, &mut is_repeated) {
        None => Device::None,
        Some(place) if is_repeated => Device::Last(place),
        Some(place) => Device::One(place),
    }
}

fn last_device(document: &NetlistDocument, path: &str, is_repeated: &mut bool) -> Option<Place> {
    // The longest name that starts the path, and what follows it.
    let mut longest = |found: &mut dyn Iterator<Item = (usize, usize)>| {
        let mut best: Option<(usize, usize)> = None;
        let mut count = 0;
        for (index, left) in found {
            match best {
                Some((_, least)) if left > least => continue,
                Some((_, least)) if left == least => count += 1,
                _ => count = 1,
            }
            best = Some((index, left));
        }
        *is_repeated |= count > 1;
        best
    };
    let tail = |name: &str, rest: &str| -> Option<usize> {
        let (start, tail) = rest.split_at_checked(name.len())?;
        let matches =
            start.eq_ignore_ascii_case(name) && (tail.is_empty() || tail.starts_with('.'));
        matches.then_some(tail.len())
    };
    let devices = document.components.iter().enumerate();
    let (index, mut left) = longest(
        &mut devices.filter_map(|(index, device)| Some((index, tail(&device.name, path)?))),
    )?;
    let component = &document.components[index];
    let mut place = Place::Component(index);
    let mut call =
        (component.kind == ComponentKind::SubcircuitInstance).then_some(&component.raw_fields);
    while left > 0 {
        let fields = call?.get(1..)?;
        let target = fields[..NetlistParser::port_count(fields)].last()?;
        let spec = &document.subcircuits[definition_index(document, target)?];
        let rest = &path[path.len() - left + 1..];
        let cards = spec.body.iter().enumerate();
        let (card, next) =
            longest(&mut cards.filter_map(|(card, body)| Some((card, tail(&body.name, rest)?))))?;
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
