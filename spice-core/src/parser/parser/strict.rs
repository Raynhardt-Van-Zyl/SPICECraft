//! Fail closed on unsupported deck structure and model bindings before
//! preparing a document. No external files or command interpreters here.
mod include;
mod model_fields;

pub use include::IncludeSources;

use super::{
    catalog::strip_params_keyword,
    lines, node_fields,
    value_table::{check_calls, is_value_or_table, Form, Refusal},
    ComponentKind, NetlistParser, PreparedNetlist,
};
use crate::{
    circuit::is_ground,
    expression::parse_behavioral_checked,
    netlist::subcircuit::{parameters::Scope, InstanceScope, ScopeNames, SubcircuitLibrary},
    netlist::{NetlistDocument, SubcircuitSpec},
    Result, SpicError,
};
use include::SourceMap;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};

// A scope borrows its name from the opening .SUBCKT card. None is global.
type ModelKinds<'a> = HashMap<Option<&'a str>, HashMap<String, String>>;

struct Declared {
    line: usize,
    /// Parameters of the definition, true for those that a call can set.
    parameters: HashMap<String, bool>,
}

// Lines of the expanded deck. SourceMap translates them for diagnostics.
struct Location {
    first: usize,
    continuations: Vec<(usize, usize)>,
}

impl Location {
    fn line_at(&self, offset: usize) -> usize {
        self.continuations
            .iter()
            .rev()
            .find(|(start, _)| *start <= offset)
            .map_or(self.first, |&(_, line)| line)
    }
}

struct Card<'a> {
    sources: &'a SourceMap<'a>,
    text: &'a str,
    location: &'a Location,
    scope: Option<&'a str>,
}

impl Card<'_> {
    fn error(&self, message: impl std::fmt::Display) -> SpicError {
        self.at(0, message)
    }

    // Fields borrow slices of the card. Use the exact occurrence even
    // if a node shares the same spelling as the offending operand.
    fn field_error(&self, field: &str, message: impl std::fmt::Display) -> SpicError {
        let offset = self.text.substr_range(field).map_or(0, |range| range.start);
        self.at(offset, message)
    }

    fn at(&self, offset: usize, message: impl std::fmt::Display) -> SpicError {
        let scope = self
            .scope
            .map(|name| format!(".SUBCKT {name}: "))
            .unwrap_or_default();
        self.sources.error(
            self.location.line_at(offset),
            format_args!("{scope}{message}"),
        )
    }

    /// Whether this is the .MODEL card behind a model of an instance.
    fn is_model(&self, instance: &InstanceScope<'_>, name: &str) -> bool {
        let own = NetlistParser::split_card_before_comment(self.text);
        self.scope
            .is_some_and(|scope| scope.eq_ignore_ascii_case(&instance.definition.name))
            && own.get(1).is_some_and(|own| own.eq_ignore_ascii_case(name))
    }

    /// Look for a name outside its possible use as a parameter too. That
    /// only delays a report until an instance is built.
    fn mentions(&self, names: &HashSet<String>) -> bool {
        let separator = |c: char| c.is_whitespace() || "{}()'\"=+-*/^,<>!&|?:%~".contains(c);
        !names.is_empty()
            && self
                .text
                .split(separator)
                .any(|word| names.contains(&word.to_uppercase()))
    }

    /// Check the assignments from a field to the end of the card. A value
    /// may refer to a name that only a caller declares.
    fn parameters(
        &self,
        first: &str,
        label: &str,
        mut declare: impl FnMut(&str) -> std::result::Result<(), String>,
    ) -> Result<()> {
        let start = self.text.substr_range(first).map_or(0, |range| range.start);
        let text = strip_params_keyword(&self.text[start..]);
        for assignment in NetlistParser::assignments(text, label) {
            let (name, operand) = assignment.map_err(|message| self.at(start, message))?;
            NetlistParser::constant_expression(operand)
                .map(|_| ())
                .map_err(|error| format!("invalid {label} {name}='{operand}': {error}"))
                .and_then(|()| declare(name))
                .map_err(|message| self.field_error(name, message))?;
        }
        Ok(())
    }

    fn model_error(&self, name: &str, key: &str, reason: &str) -> SpicError {
        // Resolve a final assignment back to its actual continuation, even
        // when earlier lines contain the same key or its name as a substring.
        let upper = self.text.to_ascii_uppercase();
        let offset = upper
            .match_indices(&key.to_ascii_uppercase())
            .filter(|(i, _)| {
                upper[..*i].ends_with(|ch: char| ch.is_whitespace() || ch == '(' || ch == ',')
                    && upper[*i + key.len()..].trim_start().starts_with('=')
            })
            .last()
            .map_or(0, |(i, _)| i);
        self.at(offset, format!(".MODEL '{name}': {reason}"))
    }
}

/// Strict import fails at the first problem. The default mode collects them all.
#[derive(Default)]
struct Problems {
    collect: bool,
    found: Vec<SpicError>,
}

impl Problems {
    fn add(&mut self, error: SpicError) -> Result<()> {
        if !self.collect {
            return Err(error);
        }
        self.found.push(error);
        Ok(())
    }

    fn check(&mut self, result: Result<()>) -> Result<()> {
        result.or_else(|error| self.add(error))
    }

    fn has(&self, message: &str) -> bool {
        self.found.iter().any(|error| error.to_string() == message)
    }
}

fn in_instance(error: SpicError, path: &str) -> SpicError {
    match error {
        SpicError::Parse(message) => SpicError::Parse(format!("{message} (instance {path})")),
        other => other,
    }
}

// Bound the source *before* continuation handling, parameter/model collection,
// or the source replay path. Even malformed trailing input is outside the deck.
fn deck(input: &str) -> &str {
    let mut end = 0;
    for raw in input.split_inclusive('\n') {
        end += raw.len();
        let keyword = lines::before_dollar(raw)
            .trim_start()
            .split(|c: char| c == ';' || c.is_whitespace())
            .next();
        if keyword.is_some_and(|k| k.eq_ignore_ascii_case(".end")) {
            break;
        }
    }
    &input[..end]
}

/// Without `includes`, any include card is an error at its original location.
pub(in crate::parser) fn prepare(
    input: &str,
    label: &str,
    includes: Option<&IncludeSources>,
) -> Result<PreparedNetlist> {
    review(input, label, includes, &mut Problems::default())
}

/// Every reason why strict import refuses a deck that the default mode reads.
pub(in crate::parser) fn warnings(input: &str, label: &str) -> Vec<String> {
    let mut problems = Problems {
        collect: true,
        ..Problems::default()
    };
    // An error here also stops the default mode, or no later check can run.
    let failure = review(input, label, None, &mut problems).err();
    let all = problems.found.into_iter().chain(failure);
    all.map(|error| match error {
        SpicError::Parse(message) => message,
        other => other.to_string(),
    })
    .collect()
}

/// The place of a call of table() among numbers and parameters.
const TABLE_REFUSAL: &str = "the function table() is only available in behavioral sources";

/// Say in an error of the default mode, which has no line, where the deck has
/// a transmission line of the same name, a table with the same fault, or else
/// calls of the function table() in a parameter or a value. No mode accepts
/// them. The deck can also have another fault.
pub(crate) fn locate_refusal(input: &str, error: SpicError) -> SpicError {
    let (SpicError::Circuit(text) | SpicError::Parse(text)) = &error else {
        return error;
    };
    const LINE: &str = "': transmission lines (T and O cards)";
    let path = text
        .split_once(LINE)
        .map(|(path, _)| path.trim_start_matches('\''));
    // A strict error about a table ends with the same reason.
    let has_table_fault = text.contains(" table ") && text.contains("': ");
    let is_table = !has_table_fault && input.to_ascii_uppercase().contains("TABLE");
    if path.is_none() && !has_table_fault && !is_table {
        return error;
    }
    // The error names a path such as X1.T7, and a warning the card alone.
    let is_same = |message: &str| match path {
        Some(path) => message.split_once(LINE).is_some_and(|(start, _)| {
            let name = start.rsplit_once(": '").map_or(start, |(_, name)| name);
            let name = name.strip_prefix('\'').unwrap_or(name);
            let above = path.len().checked_sub(name.len());
            above.is_some_and(|above| {
                path.get(above..)
                    .is_some_and(|end| end.eq_ignore_ascii_case(name))
                    && (above == 0 || path[..above].ends_with('.'))
            })
        }),
        None if has_table_fault => {
            let message = message
                .split_once(" (instance ")
                .map_or(message, |(start, _)| start);
            let reason = message.split_once("': ").map(|(_, reason)| reason);
            reason.is_some_and(|reason| reason.contains(" table ") && text.ends_with(reason))
        }
        None => message.contains(TABLE_REFUSAL),
    };
    let warnings = warnings(input, "line");
    let mut lines: Vec<usize> = warnings
        .iter()
        .filter_map(|warning| warning.strip_prefix("line:")?.split_once(": "))
        .filter(|(_, message)| is_same(message))
        .filter_map(|(line, _)| line.parse().ok())
        .collect();
    // The checks do not see a call without braces, but the error can quote it.
    let quoted = table_call(text).and_then(|call| call.split(['\'', '}']).next());
    if let (true, None, Some(call)) = (is_table, path, quoted) {
        let cards = input.lines().enumerate().filter(|(_, line)| {
            !lines::is_comment(line.trim_start())
                && lines::before_dollar(line)
                    .split(';')
                    .next()
                    .is_some_and(|card| card.contains(call))
        });
        lines.extend(cards.map(|(index, _)| index + 1));
    }
    lines.sort_unstable();
    lines.dedup();
    const SHOWN: usize = 10;
    let mut names: Vec<_> = lines.iter().take(SHOWN).map(usize::to_string).collect();
    let last = match lines.len() {
        0 => return error,
        1..=SHOWN => names.pop().unwrap_or_default(),
        all => format!("{} more", all - SHOWN),
    };
    let place = if names.is_empty() {
        format!("line {last}")
    } else {
        format!("lines {} and {last}", names.join(", "))
    };
    let note = if path.is_some() || has_table_fault {
        format!("{text} ({place})")
    } else {
        let reason = &TABLE_REFUSAL["the ".len()..];
        format!("{text}. The {reason} ({place})")
    };
    match error {
        SpicError::Circuit(_) => SpicError::Circuit(note),
        _ => SpicError::Parse(note),
    }
}

fn review(
    input: &str,
    label: &str,
    includes: Option<&IncludeSources>,
    problems: &mut Problems,
) -> Result<PreparedNetlist> {
    let input = lines::without_byte_order_mark(input);
    // The default mode reads on after .END.
    let input = if problems.collect { input } else { deck(input) };
    let first_authored = input.lines().position(|line| !line.trim().is_empty());
    let (input, sources) = match includes {
        Some(includes) => {
            let (text, sources) = include::expand(input, label, includes)?;
            (Cow::Owned(text), sources)
        }
        None => (Cow::Borrowed(input), SourceMap::single(label)),
    };
    let input = input.as_ref();
    let mut locations: Vec<Location> = Vec::new();
    let joined = lines::located_lines(input, |index, start, line| {
        if start == 0 {
            locations.push(Location {
                first: line,
                continuations: Vec::new(),
            });
        } else {
            locations[index].continuations.push((start, line));
        }
    })
    .map_err(|(line, error)| sources.error(line, error.on_line(sources.authored_line(line))))?;
    let parser = NetlistParser {
        input,
        lines: Ok(joined),
    };
    let lines = parser.logical_lines()?;
    let mut scope = None;
    let mut models = Vec::new();
    let mut is_nameless = false;
    let mut definitions: HashMap<String, Declared> = HashMap::new();
    let mut devices = Vec::new();
    let mut device_names = HashMap::new();
    let mut analysis: Option<(&str, usize)> = None;
    let mut in_control = false;
    let mut after_end = false;
    for (index, (raw, location)) in lines.iter().zip(&locations).enumerate() {
        let text = raw.split_once(';').map_or(raw.as_ref(), |(s, _)| s);
        let mut parts = text.split_whitespace();
        let Some(name) = parts.next() else { continue };
        if name.starts_with('*') {
            continue;
        }
        let card = Card {
            sources: &sources,
            text,
            location,
            scope,
        };
        let keyword = name.to_ascii_uppercase();
        if after_end {
            after_end = false;
            problems.add(card.error("the default mode reads the cards after .END"))?;
        }
        if in_control {
            // Report the block once, not each command in it.
            in_control = !keyword.starts_with(".ENDC");
            if keyword == ".MODEL" {
                // The default mode reads this card.
                if card.is_bare() {
                    is_nameless = true;
                } else {
                    models.push(card);
                }
            }
            continue;
        }
        if !name.starts_with('.') {
            // The scope is borrowed from the opening .SUBCKT card, so
            // repeated instances share one definition and one name table.
            if let Some(first) = device_names.insert((scope, name.to_uppercase()), location.first) {
                problems.add(card.error(format!(
                    "duplicate device '{name}' first declared {}",
                    sources.reference(first, location.first)
                )))?;
            }
            devices.push((index, card));
            continue;
        }
        problems.check(card.check_values(card.directive_values(&keyword), true))?;
        match keyword.as_str() {
            ".ENDS" | ".ENDE" => {
                let Some(open) = scope else {
                    problems.add(card.error(format!("unmatched '{name}'")))?;
                    continue;
                };
                if let Some(close) = parts.next() {
                    if !close.eq_ignore_ascii_case(open) || parts.next().is_some() {
                        problems.add(card.error(format!("mismatched '{text}'")))?;
                    }
                }
                let opened = definitions[&open.to_uppercase()].line;
                if !sources.same_source(opened, location.first) {
                    return Err(card.error(format!(
                        "'{name}' cannot close a definition opened {}",
                        sources.reference(opened, location.first)
                    )));
                }
                scope = None;
            }
            ".MODEL" => {
                if card.is_bare() {
                    problems.add(card.error(".MODEL needs a name and device type"))?;
                    is_nameless = true;
                    continue;
                }
                models.push(card);
            }
            ".PARAM" if scope.is_some() => {
                let owner = scope.map(str::to_uppercase).unwrap_or_default();
                if let (Some(first), Some(owner)) = (parts.next(), definitions.get_mut(&owner)) {
                    let checked =
                        card.parameters(first, ".PARAM", |name| owner.declare(name, false));
                    problems.check(checked)?;
                }
            }
            _ if scope.is_some() => {
                let message = format!("unsupported directive '{name}' inside a subcircuit");
                problems.add(card.error(message))?;
            }
            ".SUBCKT" => {
                let Some(sub) = parts.next() else {
                    problems.add(card.error("missing .SUBCKT name"))?;
                    continue;
                };
                let fields: Vec<&str> = parts.collect();
                let count = NetlistParser::port_count(&fields);
                if let Err(node) = node_fields::split_ports(&fields[..count]) {
                    let message = node_fields::grouping_message(&format!(".SUBCKT {sub}"), node);
                    problems.add(card.field_error(node, message))?;
                }
                let mut declared = Declared {
                    line: location.first,
                    parameters: HashMap::new(),
                };
                if let Some(first) = fields.get(count) {
                    let checked =
                        card.parameters(first, "parameter", |name| declared.declare(name, true));
                    problems.check(checked)?;
                }
                if definitions.insert(sub.to_uppercase(), declared).is_some() {
                    problems.add(card.error(format!("duplicate .SUBCKT '{sub}'")))?;
                }
                scope = Some(sub);
            }
            ".END" if parts.next().is_none() => after_end = problems.collect,
            ".TITLE" | ".PARAM" | ".IC" | ".TEMP" => {}
            ".PRINT"
                if parts
                    .next()
                    .is_some_and(|p| p.eq_ignore_ascii_case("DISTO")) => {}
            ".INC" | ".INCLUDE" | ".LIB" => {
                problems.add(card.error(format!(
                    "external file access disabled for '{}'",
                    text.trim()
                )))?;
            }
            _ if !keyword.starts_with("..") && NetlistParser::is_analysis_directive(name) => {
                if keyword == ".OP" {
                    if let Some(extra) = parts.next() {
                        let message = format!("unsupported operand '{extra}' on '{name}'");
                        problems.add(card.field_error(extra, message))?;
                    }
                }
                // These cards belong to another analysis. Only one of the
                // others would run.
                if !matches!(keyword.as_str(), ".STEP" | ".MEAS" | ".MEASURE" | ".FOUR") {
                    if let Some((first, line)) = analysis {
                        problems.add(card.error(format!(
                            "only one analysis can run, '{name}' follows '{first}' {}",
                            sources.reference(line, location.first)
                        )))?;
                    } else {
                        analysis = Some((name, location.first));
                    }
                }
            }
            _ => {
                in_control = keyword.starts_with(".CONTROL");
                problems.add(card.error(format!("unsupported directive '{name}'")))?;
            }
        }
    }
    if let Some(sub) = scope {
        problems.add(sources.error(
            definitions[&sub.to_uppercase()].line,
            format_args!(".SUBCKT {sub} missing .ENDS"),
        ))?;
    }

    // Keep the source of each model through evaluation of forward parameter
    // references. The legacy prepared parser can discard bare .MODEL cards
    // in parameter sweeps, so reject them above before indexing this table.
    let mut kinds = ModelKinds::new();
    let catalog = parser.collect_catalog_impl(true, |index, parsed| {
        let model = parsed.map_err(|(fragment, error)| match error {
            // A card without a name is not in the table, so an index can be wrong.
            SpicError::Parse(message) if !is_nameless => match models.get(index) {
                Some(card) => card.field_error(fragment, message),
                None => SpicError::Parse(message),
            },
            other => other,
        })?;
        let Some(card) = models.get(index) else {
            return Ok(model);
        };
        let key = model.name.to_uppercase();
        let scope = kinds.entry(card.scope).or_default();
        if scope.insert(key, model.kind.to_ascii_uppercase()).is_some() {
            problems.add(card.error(format!("duplicate .MODEL '{}'", model.name)))?;
        }
        // Values that use a parameter are missing until an instance binds
        // them. Then check combinations with the values of each call.
        let complete = NetlistParser::parameterized_model(&model.source_line)?
            .iter()
            .all(|(key, _)| model.parameters.contains_key(key));
        for (token, reason) in model_fields::problems(&model.kind, &model.parameters, complete) {
            problems.add(card.model_error(&model.name, &token, &reason))?;
        }
        Ok(model)
    })?;
    // Resolve forward references only after all scopes have been collected.
    let is_model = |name: &str| {
        let models = kinds.get(&None);
        models.is_some_and(|models| models.contains_key(&name.to_uppercase()))
    };
    let (_, body) = parser.title_and_body(&catalog.params, &is_model)?;
    let start = lines.len() - body.len();
    let declared: HashSet<_> = definitions
        .values()
        .flat_map(|definition| definition.parameters.keys().cloned())
        .collect();
    let first = super::first_line(lines);
    let mut paths = HashMap::new();
    for (index, card) in &devices {
        let is_first = first == Some(*index);
        // Only the line that ngspice takes as the title, no included card.
        let line = card.location.first;
        let is_title_line =
            sources.is_in_deck(line) && first_authored == Some(sources.authored_line(line) - 1);
        // Grouped nodes have a message of their own on the first line.
        let is_grouped = is_first && card.has_unclear_nodes();
        let may_be_a_title = is_title_line && card.may_be_a_title(&devices);
        let is_title = *index < start;
        // `Low pass filter` and `555 timer` need no warning on the first line,
        // but `D1 clamp test` may be a card.
        let name = card.text.trim_start();
        let is_word = name.starts_with(|c: char| c.is_ascii_digit())
            || !name
                .split_whitespace()
                .next()
                .is_some_and(|name| name.contains(|c: char| c.is_ascii_digit()));
        let is_plain = problems.collect && is_title && is_title_line && is_word;
        if !is_grouped && !is_plain && (is_title || may_be_a_title) {
            problems.add(card.ambiguous_first_line(is_title, problems.collect))?;
        }
        if is_title {
            continue;
        }
        let mut own = Problems {
            collect: problems.collect,
            ..Problems::default()
        };
        // Libraries often contain such cards in definitions without a call.
        let is_used = card.scope.is_none_or(|scope| {
            let fields = NetlistParser::split_card_before_comment(card.text);
            !is_value_or_table(&fields)
                || paths
                    .entry(scope)
                    .or_insert_with(|| instance_path(scope, &devices))
                    .is_some()
        });
        if !is_used {
            continue;
        }
        let checked = card.validate_device(
            is_first,
            &kinds,
            &definitions,
            &catalog.params,
            &declared,
            &mut own,
        );
        for mut error in own.found.into_iter().chain(checked.err()) {
            if let Some(scope) = card.scope {
                let path = paths
                    .entry(scope)
                    .or_insert_with(|| instance_path(scope, &devices));
                if let Some(path) = path {
                    let device = card.text.split_whitespace().next().unwrap_or_default();
                    error = in_instance(error, &format!("{path}.{device}"));
                }
            }
            problems.add(error)?;
        }
    }
    let prepared = parser.prepare_catalog(catalog)?;
    let pins = review_ground_pins(prepared.document(), &devices, problems);
    problems.check(pins)?;
    if !declared.is_empty() {
        let bound = review_instance_models(prepared.document(), &models, problems);
        // Both reviews expand the subcircuits. Name a failure only once.
        let expands = bound.is_ok();
        problems.check(bound)?;
        if expands {
            let sources =
                review_instance_sources(prepared.document(), &devices, &declared, problems);
            problems.check(sources)?;
        }
    }
    Ok(prepared)
}

impl Declared {
    fn declare(&mut self, name: &str, formal: bool) -> std::result::Result<(), String> {
        match self.parameters.insert(name.to_uppercase(), formal) {
            Some(_) => Err(format!("parameter '{name}' is declared twice")),
            None => Ok(()),
        }
    }
}

/// A call can give a local model values that its defaults do not have.
fn review_instance_models(
    document: &NetlistDocument,
    cards: &[Card<'_>],
    problems: &mut Problems,
) -> Result<()> {
    let library = SubcircuitLibrary::from_specs(&document.subcircuits)?;
    let mut parameters = Scope::new(document.parameters.scalars.clone());
    let mut names = ScopeNames::default();
    let mut reported = HashSet::new();
    for component in &document.components {
        if component.kind != ComponentKind::SubcircuitInstance {
            continue;
        }
        let review = |scope: &InstanceScope| {
            for model in scope.models.iter().flat_map(|models| models.iter()) {
                for (key, reason) in model_fields::problems(&model.kind, &model.parameters, true) {
                    // Name each field once, also if the definition did.
                    let definition = scope.definition.name.clone();
                    if !reported.insert((definition, model.name.clone(), key.clone())) {
                        continue;
                    }
                    let card = cards.iter().find(|card| card.is_model(scope, &model.name));
                    let error = match card {
                        Some(card) => card.model_error(&model.name, &key, &reason),
                        None => SpicError::Parse(format!(".MODEL '{}': {reason}", model.name)),
                    };
                    if !problems.has(&error.to_string()) {
                        let path = scope.element_name("");
                        problems.add(in_instance(error, path.trim_end_matches('.')))?;
                    }
                }
            }
            Ok(())
        };
        library.walk_instance(component, &mut parameters, &mut names, review, |_, _, _| {
            Ok(())
        })?;
    }
    Ok(())
}

/// A call can give a local source times or a table that its defaults do not
/// have.
fn review_instance_sources(
    document: &NetlistDocument,
    devices: &[(usize, Card<'_>)],
    declared: &HashSet<String>,
    problems: &mut Problems,
) -> Result<()> {
    let cards = devices.iter().map(|(_, card)| card);
    let cards: HashMap<_, _> = cards
        .filter(|card| {
            let text = card.text.to_ascii_uppercase();
            (text.contains("PWL") || text.contains("TABLE")) && card.mentions(declared)
        })
        .filter_map(|card| {
            let name = card.text.split_whitespace().next()?;
            Some(((card.scope?.to_uppercase(), name.to_uppercase()), card))
        })
        .collect();
    if cards.is_empty() {
        return Ok(());
    }
    let library = SubcircuitLibrary::from_specs(&document.subcircuits)?;
    let mut parameters = Scope::new(document.parameters.scalars.clone());
    let mut names = ScopeNames::default();
    let mut reported = HashSet::new();
    for component in &document.components {
        if component.kind != ComponentKind::SubcircuitInstance {
            continue;
        }
        library.expand_instance(
            component,
            &mut parameters,
            &mut names,
            |scope, parameters, element| {
                let definition = scope.definition.name.to_uppercase();
                let key = (definition, element.name.to_uppercase());
                let Some(card) = cards.get(&key) else {
                    return Ok(());
                };
                match card.check_instance_values(parameters.values()) {
                    // Name each card once.
                    Err(error) if reported.insert(key) => {
                        problems.add(in_instance(error, &scope.element_name(&element.name)))
                    }
                    _ => Ok(()),
                }
            },
        )?;
    }
    Ok(())
}

/// A pin called GND means node 0 in ngspice. Accept it only if both readings
/// agree, so every call has to tie it to ground.
fn review_ground_pins(
    document: &NetlistDocument,
    devices: &[(usize, Card<'_>)],
    problems: &mut Problems,
) -> Result<()> {
    let is_pin = |node: &String| node.eq_ignore_ascii_case("GND");
    let has_pin = |definition: &SubcircuitSpec| definition.external_nodes.iter().any(is_pin);
    if !document.subcircuits.iter().any(has_pin) {
        return Ok(());
    }
    let library = SubcircuitLibrary::from_specs(&document.subcircuits)?;
    let mut parameters = Scope::new(document.parameters.scalars.clone());
    let mut names = ScopeNames::default();
    for component in &document.components {
        if component.kind != ComponentKind::SubcircuitInstance {
            continue;
        }
        let review = |scope: &InstanceScope| {
            let Some(net) = scope.floating_ground() else {
                return Ok(());
            };
            let path = scope.element_name("");
            let path = path.trim_end_matches('.');
            let message = format!(
                "subcircuit instance '{path}' connects its pin 'GND' to '{net}', use node 0 or \
                 rename the pin"
            );
            problems.add(match instance_card(path, devices) {
                Some(card) => card.error(message),
                None => SpicError::Parse(message),
            })
        };
        library.walk_instance(component, &mut parameters, &mut names, review, |_, _, _| {
            Ok(())
        })?;
    }
    Ok(())
}

/// The call that creates the instance at `path`. A name may contain a dot.
fn instance_card<'c, 'a>(path: &str, devices: &'c [(usize, Card<'a>)]) -> Option<&'c Card<'a>> {
    let mut scope = None::<String>;
    let mut rest = path;
    loop {
        let calls = devices.iter().filter_map(|(_, card)| {
            let name = card.text.split_whitespace().next()?;
            let start = rest.get(..name.len())?;
            let tail = &rest[name.len()..];
            (card.scope.map(str::to_uppercase) == scope
                && start.eq_ignore_ascii_case(name)
                && (tail.is_empty() || tail.starts_with('.')))
            .then_some((card, tail))
        });
        let (card, tail) = calls.min_by_key(|(_, tail)| tail.len())?;
        let Some(tail) = tail.strip_prefix('.') else {
            return Some(card);
        };
        let fields = NetlistParser::split_card_before_comment(card.text);
        let operands = &fields[1..][..NetlistParser::port_count(&fields[1..])];
        scope = operands.last().map(|target| target.to_uppercase());
        rest = tail;
    }
}

// Report one concrete path to a failed definition. Only traverse on error,
// and visit each definition once even in recursive or heavily reused decks.
fn instance_path(scope: &str, devices: &[(usize, Card<'_>)]) -> Option<String> {
    let mut children = HashMap::<_, Vec<_>>::new();
    for (_, card) in devices {
        let fields = NetlistParser::split_card_before_comment(card.text);
        let (name, fields) = fields.split_first()?;
        if name.starts_with(['X', 'x']) {
            let operands = &fields[..NetlistParser::port_count(fields)];
            if let Some(target) = operands.last() {
                let parent = card.scope.unwrap_or_default().to_uppercase();
                children
                    .entry(parent)
                    .or_default()
                    .push((*name, target.to_uppercase()));
            }
        }
    }
    let mut queue = VecDeque::from([String::new()]);
    let mut parents = HashMap::new();
    while let Some(parent) = queue.pop_front() {
        for (name, target) in children.remove(&parent).unwrap_or_default() {
            if parents.contains_key(&target) {
                continue;
            }
            parents.insert(target.clone(), (parent.clone(), name));
            if target.eq_ignore_ascii_case(scope) {
                let mut path = Vec::new();
                let mut current = target;
                while let Some((caller, instance)) = parents.remove(&current) {
                    path.push(instance);
                    current = caller;
                }
                path.reverse();
                return Some(path.join("."));
            }
            queue.push_back(target);
        }
    }
    None
}

/// `J1 d g s 0 JX` has a zero before the model.
fn has_area_placeholder(fields: &[&str]) -> bool {
    fields.get(4).is_some_and(|node| is_ground(node))
        && fields.get(5).is_some_and(|field| !field.contains('='))
}

/// Find a call of table() in an expression. A node can have this name too.
fn table_call(values: &str) -> Option<&str> {
    let text = crate::decimal::hide_probes(values).to_ascii_uppercase();
    let mut calls = text.match_indices("TABLE").filter(|(start, name)| {
        text[..*start]
            .trim_end()
            .ends_with(|c| "{'=(+-*/^,<>?:&|!".contains(c))
            && text[start + name.len()..].trim_start().starts_with('(')
    });
    calls.next().map(|(start, _)| &values[start..])
}

/// Find a function of circuit quantities on a B card whose meaning is not
/// the one in ngspice.
fn refused_function(values: &str) -> Option<(&str, String)> {
    let text = match values.split_once('=') {
        Some((kind, text)) if matches!(kind.trim(), "V" | "v" | "I" | "i") => text,
        _ => values,
    };
    let text = text.split_once(';').map_or(text, |(text, _)| text);
    let expression = parse_behavioral_checked(text.trim()).ok()??;
    let (name, reason) = crate::expression::tangent::refused_function(&expression)?;
    // The parser folds names to upper case and keeps their length.
    let start = values.to_ascii_uppercase().find(name).unwrap_or(0);
    Some((values.get(start..start + name.len())?, reason))
}

fn has_ground(fields: &[&str]) -> bool {
    let kind = ComponentKind::from_designator(fields[0]);
    let pins = super::component_pins(&kind, fields);
    pins.iter()
        .any(|pin| pin == "0" || pin.eq_ignore_ascii_case("GND"))
}

impl Card<'_> {
    /// Whether nothing follows the first word.
    fn is_bare(&self) -> bool {
        NetlistParser::split_line_before_comment(self.text).len() < 2
    }

    fn has_unclear_nodes(&self) -> bool {
        let fields = NetlistParser::split_line_before_comment(self.text);
        node_fields::device_fields(&fields, true, true).is_err()
    }

    /// ngspice takes the first line as the title. Accept a card there only if
    /// it is clearly one: `Resistor in series 5` and `Rev 2 board 5` are not.
    fn may_be_a_title(&self, devices: &[(usize, Card<'_>)]) -> bool {
        use ComponentKind::*;
        let fields = NetlistParser::split_line_before_comment(self.text);
        let name = fields[0];
        // The model or definition of these cards must exist, which no title
        // meets by chance.
        if matches!(
            ComponentKind::from_designator(name),
            Diode
                | Bjt
                | Jfet
                | Mosfet
                | SubcircuitInstance
                | VoltageControlledSwitch
                | CurrentControlledSwitch
        ) {
            return false;
        }
        // A K card names two coils instead of nodes.
        let coupling = name.starts_with(['K', 'k']);
        if !coupling && !name.contains(|c: char| c.is_ascii_digit()) {
            return !has_ground(&fields);
        }
        let links = |fields: &[&str], coils: bool| match coils {
            true => fields
                .iter()
                .skip(1)
                .take(2)
                .map(|f| f.to_uppercase())
                .collect(),
            false => super::component_pins(&ComponentKind::from_designator(fields[0]), fields)
                .iter()
                .map(|pin| pin.to_uppercase())
                .collect::<Vec<_>>(),
        };
        let own = links(&fields, coupling);
        let used = devices.iter().map(|(_, card)| card).any(|card| {
            let other = NetlistParser::split_card_before_comment(card.text);
            let is_other = card.scope.is_none() && !std::ptr::eq(card.text, self.text);
            is_other
                && if coupling {
                    own.contains(&other[0].to_uppercase())
                } else {
                    links(&other, false).iter().any(|pin| own.contains(pin))
                }
        });
        !used && !has_ground(&fields)
    }

    /// The default mode guesses, so say how it read the line.
    fn ambiguous_first_line(&self, is_title: bool, guessed: bool) -> SpicError {
        let text = self.text.trim();
        self.error(match (guessed, is_title) {
            (false, _) => format!("ambiguous first card '{text}', use .TITLE for a title"),
            (true, true) => format!("'{text}' is read as the title, not as a card"),
            (true, false) => {
                format!("'{text}' is read as a card, start a title with .TITLE or '*'")
            }
        })
    }

    fn check_pwl_order(&self, params: &HashMap<String, f64>) -> Result<()> {
        let fields = NetlistParser::split_line(self.text);
        let fields = node_fields::device_fields(&fields, self.scope.is_none(), false)
            .map_err(|(field, message)| self.field_error(field, message))?;
        let values = self.device_values(&ComponentKind::VoltageSource, &fields);
        match NetlistParser::decreasing_pwl_time(values, params) {
            Some((time, before)) => {
                let message =
                    format!("the PWL time '{time}' is before '{before}', sort the points");
                Err(self.field_error(time, message))
            }
            None => Ok(()),
        }
    }

    /// Refuse forms that the parser reads differently from ngspice or not at all.
    /// ngspice gives a sign after an operator its usual meaning only in a B source.
    fn check_values(&self, values: &str, is_constant: bool) -> Result<()> {
        if let Some(call) = table_call(values).filter(|_| is_constant) {
            return Err(self.field_error(call, TABLE_REFUSAL));
        }
        let hidden = crate::decimal::hide_probes(values);
        if let Some((kind, part)) = crate::expression::unclear_order(&hidden, is_constant) {
            let start = hidden.substr_range(part).map_or(0, |range| range.start);
            let part = &values[start..start + part.len()];
            let message = format!("unclear {kind} '{part}', add parentheses to show the order");
            return Err(self.field_error(part, message));
        }
        if !is_constant {
            if let Some((name, reason)) = refused_function(values) {
                return Err(self.field_error(name, reason));
            }
        }
        let Some(literal) = crate::decimal::atto_literal(values) else {
            return Ok(());
        };
        let message = format!(
            "unclear suffix in '{literal}', ngspice reads 'a' as 1e-18, \
             remove it or write the exponent"
        );
        Err(self.field_error(literal, message))
    }

    fn refusal(&self, name: &str, (field, reason): Refusal<'_>) -> SpicError {
        self.field_error(field, format!("'{field}' on '{name}': {reason}"))
    }

    /// Check a `VALUE` or `TABLE` form. Values that need a parameter of the
    /// definition wait for each call.
    fn check_form(
        &self,
        fields: &[&str],
        params: &HashMap<String, f64>,
        deferred: bool,
    ) -> Result<()> {
        let refuse = |refusal| self.refusal(fields[0], refusal);
        let form = Form::read(fields[0], self.text_from(fields[3])).map_err(refuse)?;
        self.check_values(form.expression, false)?;
        for value in form.values.iter().flatten() {
            self.check_values(value, true)?;
        }
        form.check_tables(params, deferred).map_err(refuse)?;
        if !deferred {
            form.build(params).map_err(refuse)?;
        }
        Ok(())
    }

    /// Check values of an instance whose order depends on its parameters.
    fn check_instance_values(&self, params: &HashMap<String, f64>) -> Result<()> {
        let fields = NetlistParser::split_card_before_comment(self.text);
        let refuse = |refusal| self.refusal(fields[0], refusal);
        if is_value_or_table(&fields) {
            let form = Form::read(fields[0], self.text_from(fields[3])).map_err(refuse)?;
            return form.check_tables(params, false).map_err(refuse);
        }
        let kind = ComponentKind::from_designator(fields[0]);
        if kind == ComponentKind::BehavioralSource {
            let values = self.device_values(&kind, &fields);
            return check_calls(values, params, false).map_err(refuse);
        }
        self.check_pwl_order(params)
    }

    /// The values of a directive. The names before them may look like values.
    fn directive_values(&self, keyword: &str) -> &str {
        match keyword {
            ".TITLE" | ".PRINT" | ".PZ" | ".END" | ".ENDS" | ".ENDE" | ".INC" | ".INCLUDE"
            | ".LIB" => "",
            // The ports of a definition may be in parentheses.
            ".SUBCKT" | ".MODEL" => {
                let start = self.text.find('=');
                start.map_or("", |start| &self.text[start..])
            }
            // The result has a name too.
            ".MEAS" | ".MEASURE" => {
                let fields = NetlistParser::split_line(self.text);
                fields.get(3).map_or("", |field| self.text_from(field))
            }
            _ => self.text,
        }
    }

    fn text_from(&self, field: &str) -> &str {
        let start = self.text.substr_range(field).map(|range| range.start);
        start.map_or("", |start| &self.text[start..])
    }

    /// The values of a device, behind the nodes, sources and models it names.
    fn device_values(&self, component: &ComponentKind, fields: &[&str]) -> &str {
        use ComponentKind::*;
        let names = match component {
            // An expression follows the output nodes of an unused definition.
            _ if node_fields::expression_control(fields).is_some() => 2,
            Jfet if has_area_placeholder(fields) => 5,
            CurrentControlledCurrentSource | CurrentControlledVoltageSource | Diode => 3,
            VoltageControlledVoltageSource
            | VoltageControlledCurrentSource
            | CurrentControlledSwitch
            | Jfet => 4,
            LosslessTransmissionLine | LossyTransmissionLine => 4,
            Mosfet | VoltageControlledSwitch | Bjt => 5,
            SubcircuitInstance => NetlistParser::port_count(&fields[1..]),
            _ => 2,
        };
        if NetlistParser::is_polynomial(fields) {
            // The word POLY follows two output nodes.
            let controls = usize::from(names == 4) + 1;
            let text = fields.get(3).map_or("", |field| self.text_from(field));
            return NetlistParser::polynomial_coefficients(text, controls).unwrap_or_default();
        }
        fields
            .get(names + 1)
            .map_or("", |field| self.text_from(field))
    }

    fn validate_device(
        &self,
        first_line: bool,
        models: &ModelKinds<'_>,
        definitions: &HashMap<String, Declared>,
        params: &HashMap<String, f64>,
        declared: &HashSet<String>,
        problems: &mut Problems,
    ) -> Result<()> {
        use ComponentKind::*;
        let fields = NetlistParser::split_line(self.text);
        let fields = node_fields::device_fields(&fields, self.scope.is_none(), first_line)
            .map_err(|(field, message)| self.field_error(field, message))?;
        let name = fields[0];
        let component = ComponentKind::from_designator(name);
        // A value may need a parameter of the definition or of its caller.
        // Then leave the card to the assembly of each instance, which
        // reports the instance path.
        let deferred = self.scope.is_some() && self.mentions(declared);
        if is_value_or_table(&fields) {
            return self.check_form(&fields, params, deferred);
        }
        let is_constant = component != ComponentKind::BehavioralSource;
        let values = self.device_values(&component, &fields);
        problems.check(self.check_values(values, is_constant))?;
        if !is_constant {
            let checked = check_calls(values, params, deferred);
            problems.check(checked.map_err(|refusal| self.refusal(name, refusal)))?;
        }
        // A separately defined child never inherits the caller's models.
        // A local declaration hides the global even if its kind is wrong.
        let lookup = |model: &str| {
            let key = model.to_uppercase();
            let get = |scope| models.get(&scope)?.get(&key);
            get(self.scope).or_else(|| get(None)).map(String::as_str)
        };
        if let Some(source) = NetlistParser::polynomial_source(&fields, params) {
            return match source {
                Err(SpicError::Parse(message)) if !deferred => Err(self.error(message)),
                Err(error) if !deferred => Err(error),
                _ => Ok(()),
            };
        }
        let (index, allowed): (usize, &[&str]) = match component {
            VoltageSource | CurrentSource if !deferred => return self.check_pwl_order(params),
            Resistor if fields.len() > 4 => {
                // Use the assembler's disambiguation for spaced expressions
                // and either order of the value and model. Retry an unknown
                // name only to locate it for the missing-model diagnostic.
                let spec = NetlistParser::parse_resistor(&fields, params, |m| lookup(m).is_some())
                    .or_else(|err| {
                        NetlistParser::parse_resistor(&fields, params, |_| true).map_err(|_| err)
                    });
                let spec = match spec {
                    Ok(spec) => spec,
                    Err(_) if deferred => return Ok(()),
                    Err(SpicError::Parse(message)) => return Err(self.error(message)),
                    Err(other) => return Err(other),
                };
                let Some(model) = spec.model else {
                    return Ok(());
                };
                let (operands, _) = super::values::split_assignment_operand(self.text);
                let token = operands
                    .split_whitespace()
                    .rev()
                    .find(|s| s.to_uppercase() == model)
                    .unwrap_or(&model);
                return self.validate_model(name, token, lookup(&model), &["R", "RES"]);
            }
            Diode => (3, &["D", "DIODE"]),
            // `Q1 c b 0 QM 2` has an option after the model, no fourth node.
            Bjt => {
                let declared = |i: usize| fields.get(i).is_some_and(|m| lookup(m).is_some());
                let has_substrate = declared(5) || fields.len() == 6 && !declared(4);
                (if has_substrate { 5 } else { 4 }, &["NPN", "PNP"])
            }
            Mosfet => (5, &["NMOS", "PMOS"]),
            Jfet => {
                let names = if has_area_placeholder(&fields) { 5 } else { 4 };
                (names, &["NJF", "NJFET", "JFET", "PJF", "PJFET"])
            }
            VoltageControlledSwitch => (5, &["SW"]),
            CurrentControlledSwitch => (4, &["CSW"]),
            LosslessTransmissionLine | LossyTransmissionLine => {
                return Err(self.error(format!(
                    "'{name}': transmission lines (T and O cards) are not supported"
                )))
            }
            SubcircuitInstance => {
                let (operands, overrides) =
                    fields[1..].split_at(NetlistParser::port_count(&fields[1..]));
                let Some(&sub) = operands.last() else {
                    return Err(self.error(format!("'{name}' has no subcircuit name")));
                };
                let Some(definition) = definitions.get(&sub.to_uppercase()) else {
                    let mut message = format!("'{name}' references undefined subcircuit '{sub}'");
                    if definitions.contains_key(&operands[0].to_uppercase()) {
                        message.push_str(&format!(", '{}' must follow the nodes", operands[0]));
                    }
                    return Err(self.error(message));
                };
                let mut set = HashSet::new();
                return overrides.first().map_or(Ok(()), |first| {
                    self.parameters(first, "parameter", |key| {
                        let upper = key.to_uppercase();
                        if definition.parameters.get(&upper) != Some(&true) {
                            return Err(format!("subcircuit '{sub}' has no parameter '{key}'"));
                        }
                        if !set.insert(upper) {
                            return Err(format!("parameter '{key}' is set twice on '{name}'"));
                        }
                        Ok(())
                    })
                });
            }
            Unknown(_) => return Err(self.error(format!("unsupported component '{name}'"))),
            _ => return Ok(()),
        };
        let Some(&model) = fields.get(index) else {
            return Err(self.error(format!("'{name}' requires a declared model")));
        };
        if matches!(
            component,
            Diode | Bjt | VoltageControlledSwitch | CurrentControlledSwitch
        ) {
            let is_switch = matches!(component, VoltageControlledSwitch | CurrentControlledSwitch);
            let is_state = |option: &str| {
                option.eq_ignore_ascii_case("ON") || option.eq_ignore_ascii_case("OFF")
            };
            // The default mode finds the model of a transistor by its position:
            // the last word, or inside a definition the one after the substrate.
            let last = fields.len() - 1;
            let used = if self.scope.is_some() { 5 } else { last };
            for (position, option) in fields.iter().enumerate().skip(index + 1) {
                if position > index + 1 || !is_switch || !is_state(option) {
                    let mut message = format!("unsupported option '{option}' on '{name}'");
                    if component == Bjt && position == used {
                        message.push_str(&format!(
                            ", the default mode reads it as the model instead of '{model}'"
                        ));
                    }
                    problems.add(self.error(message))?;
                }
            }
        }
        problems.check(self.validate_model(name, model, lookup(model), allowed))?;
        if component == Mosfet {
            self.validate_mosfet_options(name, &fields[index + 1..], problems)?;
        }
        Ok(())
    }

    fn validate_mosfet_options(
        &self,
        name: &str,
        operands: &[&str],
        problems: &mut Problems,
    ) -> Result<()> {
        let first = operands.first();
        let start = first.and_then(|first| self.text.substr_range(first));
        let start = start.map_or(self.text.len(), |range| range.start);
        let options = NetlistParser::unsupported_mosfet_options(name, &self.text[start..]);
        let options = options.map_err(|error| match error {
            SpicError::Parse(message) => self.error(message),
            other => other,
        })?;
        for (offset, option) in options {
            let message = format!("unsupported option '{option}' on '{name}'");
            problems.add(self.at(start + offset, message))?;
        }
        Ok(())
    }

    fn validate_model(
        &self,
        name: &str,
        model: &str,
        kind: Option<&str>,
        allowed: &[&str],
    ) -> Result<()> {
        let Some(kind) = kind else {
            return Err(self.field_error(
                model,
                format!("'{name}' references undefined model '{model}'"),
            ));
        };
        if !allowed.contains(&kind) {
            return Err(self.field_error(
                model,
                format!("'{name}' cannot use model '{model}' of type '{kind}'"),
            ));
        }
        Ok(())
    }
}
