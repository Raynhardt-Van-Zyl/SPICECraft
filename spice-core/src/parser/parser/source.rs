//! Where each card of a deck was written. The import passes name a card by
//! its position. Only this module turns that into a source, a line and a field.
use super::{lines, node_fields::split_card, NetlistParser};
use crate::{analysis::measure::Projection, netlist::ComponentKind, SpicError};
use std::borrow::Cow;

// One occurrence of a source. Including a text twice gives two frames.
#[derive(Debug)]
struct Frame {
    label: String,
    parent: Option<(usize, usize)>,
}

// Lines from `start` of the expanded text come from consecutive lines
// of one frame, until the next segment.
#[derive(Debug)]
struct Segment {
    start: usize,
    frame: usize,
    line: usize,
}

/// Trace one-based lines of the expanded text back to their authored source.
#[derive(Debug)]
pub(crate) struct SourceMap {
    frames: Vec<Frame>,
    segments: Vec<Segment>,
}

impl SourceMap {
    /// A deck without includes. An empty label leaves only the line in errors.
    pub(super) fn single(label: &str) -> Self {
        let mut map = Self::expanding(label);
        map.begin_segment(1, 0, 1);
        map
    }

    /// A deck whose text is spliced together, segment by segment.
    pub(super) fn expanding(label: &str) -> Self {
        Self {
            frames: vec![Frame {
                label: label.to_owned(),
                parent: None,
            }],
            segments: Vec::new(),
        }
    }

    pub(super) fn begin_segment(&mut self, start: usize, frame: usize, line: usize) {
        self.segments.push(Segment { start, frame, line });
    }

    /// Add a source that the given line of another frame includes.
    pub(super) fn add_frame(&mut self, label: &str, parent: (usize, usize)) -> usize {
        self.frames.push(Frame {
            label: label.to_owned(),
            parent: Some(parent),
        });
        self.frames.len() - 1
    }

    /// The deck and every included source, counting each repetition.
    pub(super) fn frame_count(&self) -> usize {
        self.frames.len()
    }

    fn locate(&self, line: usize) -> (usize, usize) {
        // An empty segment shares its start with the next one, which wins.
        let next = self.segments.partition_point(|s| s.start <= line);
        let segment = &self.segments[next - 1];
        (segment.frame, segment.line + line - segment.start)
    }

    pub(super) fn authored_line(&self, line: usize) -> usize {
        self.locate(line).1
    }

    pub(super) fn same_source(&self, a: usize, b: usize) -> bool {
        self.locate(a).0 == self.locate(b).0
    }

    /// Whether a line comes from the deck itself, not from an include.
    pub(super) fn is_in_deck(&self, line: usize) -> bool {
        self.locate(line).0 == 0
    }

    /// Refer to an earlier line in a message reported at `line`.
    pub(super) fn reference(&self, earlier: usize, line: usize) -> String {
        let (frame, authored) = self.locate(earlier);
        if self.same_source(earlier, line) {
            format!("on line {authored}")
        } else {
            format!("at {}:{authored}", self.frames[frame].label)
        }
    }

    pub(super) fn error(&self, line: usize, message: impl std::fmt::Display) -> SpicError {
        SpicError::Parse(self.message(line, message))
    }

    pub(super) fn error_in(
        &self,
        frame: usize,
        line: usize,
        message: impl std::fmt::Display,
    ) -> SpicError {
        SpicError::Parse(self.message_in(frame, line, message))
    }

    fn message(&self, line: usize, message: impl std::fmt::Display) -> String {
        let (frame, line) = self.locate(line);
        self.message_in(frame, line, message)
    }

    fn message_in(&self, frame: usize, line: usize, message: impl std::fmt::Display) -> String {
        let Frame { label, mut parent } = &self.frames[frame];
        if label.is_empty() {
            let text = message.to_string();
            return if self.names_line(frame, line, &text) {
                text
            } else {
                format!("line {line}: {text}")
            };
        }
        let mut text = format!("{label}:{line}: {message}");
        let mut callers = Vec::new();
        while let Some((frame, line)) = parent {
            callers.push(format!("{}:{line}", self.frames[frame].label));
            parent = self.frames[frame].parent;
        }
        if !callers.is_empty() {
            text.push_str(&format!(" (included from {})", callers.join(", ")));
        }
        text
    }

    /// Whether a message about a source without a name has its line already.
    fn names_line(&self, frame: usize, line: usize, message: &str) -> bool {
        let place = format!("line {line}");
        let mut found = message.match_indices(&place);
        self.frames[frame].label.is_empty()
            && found.any(|(at, _)| {
                !message[at + place.len()..].starts_with(|c: char| c.is_ascii_digit())
            })
    }

    /// Whether a message starts with the place that this map adds.
    fn is_located(&self, message: &str) -> bool {
        self.frames.iter().any(|frame| {
            let rest = match frame.label.as_str() {
                "" => message.strip_prefix("line "),
                label => message
                    .strip_prefix(label)
                    .and_then(|rest| rest.strip_prefix(':')),
            };
            rest.and_then(|rest| rest.split_once(':'))
                .is_some_and(|(line, _)| line.parse::<usize>().is_ok())
        })
    }
}

/// The physical lines of each card in the expanded text.
#[derive(Debug, Default)]
struct CardLines {
    first: Vec<usize>,
    /// Card, offset in the joined card and line of each continuation.
    continued: Vec<(usize, usize, usize)>,
}

impl CardLines {
    fn line_at(&self, card: usize, offset: usize) -> usize {
        let next = self
            .continued
            .partition_point(|&(other, start, _)| (other, start) <= (card, offset));
        match next.checked_sub(1).map(|last| self.continued[last]) {
            Some((other, _, line)) if other == card => line,
            _ => self.first[card],
        }
    }
}

/// A card that an error is about.
pub(super) struct CardText<'a> {
    /// Position among the cards of the deck.
    pub(super) card: usize,
    pub(super) text: &'a str,
    /// The definition that contains the card.
    pub(super) scope: Option<&'a str>,
    /// The device or call for which the card was read.
    pub(super) instance: Option<&'a str>,
}

#[derive(Debug)]
pub(crate) struct Source {
    pub(super) map: SourceMap,
    lines: CardLines,
}

impl Source {
    /// Join the cards of a text and keep their lines.
    pub(super) fn read(
        text: &str,
        map: SourceMap,
    ) -> (std::result::Result<Vec<Cow<'_, str>>, String>, Self) {
        let mut lines = CardLines::default();
        let joined = lines::located_lines(text, |card, start, line| {
            if start == 0 {
                lines.first.push(line);
            } else {
                lines.continued.push((card, start, line));
            }
        })
        .map_err(|(line, error)| map.message(line, error.on_line(map.authored_line(line))));
        (joined, Self { map, lines })
    }

    /// Checks that know the exact field add its place before the error
    /// leaves their pass.
    pub(super) fn is_located(&self, error: &SpicError) -> bool {
        match error {
            SpicError::NodeNotFound(text) => self.map.is_located(text),
            _ => self.map.is_located(&message_of(error)),
        }
    }

    /// The first line of a card in the expanded text.
    pub(super) fn first_line(&self, card: usize) -> usize {
        self.lines.first[card]
    }

    /// The first line of a card in the source that contains it.
    pub(super) fn authored_line(&self, card: usize) -> usize {
        self.map.authored_line(self.first_line(card))
    }

    /// Place a message at the field that it quotes, or at an offset in the card.
    pub(super) fn error_at(
        &self,
        card: &CardText<'_>,
        offset: Option<usize>,
        message: impl std::fmt::Display,
    ) -> SpicError {
        let scope = card.scope.map(|name| format!(".SUBCKT {name}: "));
        let message = message.to_string();
        let offset = offset.unwrap_or_else(|| Quoted::find(card, &message).offset);
        self.map.error(
            self.lines.line_at(card.card, offset),
            format_args!("{}{message}", scope.unwrap_or_default()),
        )
    }

    /// Name the deck in an error that is about no single card.
    pub(super) fn in_deck(&self, error: SpicError) -> SpicError {
        let label = &self.map.frames[0].label;
        with_message(error, |message| match label.as_str() {
            "" => message,
            _ => format!("{label}: {message}"),
        })
    }

    /// Add the source, the line and the field to an error that has none.
    pub(super) fn locate(
        &self,
        card: &CardText<'_>,
        offset: Option<usize>,
        error: SpicError,
    ) -> SpicError {
        if self.is_located(&error) {
            return error;
        }
        with_message(error, |mut message| {
            let (frame, line) = self.map.locate(self.first_line(card.card));
            if self.map.names_line(frame, line, &message) {
                return message;
            }
            let found = Quoted::find(card, &message);
            // Behind several sentences the card would be hard to place.
            let is_long = message.contains(". ");
            if !found.names_card && !is_long && !message.contains(statement(card.text)) {
                message.push_str(&format!(" in '{}'", shortened(card.text)));
            }
            let instance = card.instance.filter(|path| !message.contains(path));
            if let Some(scope) = card.scope {
                message = format!(".SUBCKT {scope}: {message}");
            }
            let line = self
                .lines
                .line_at(card.card, offset.unwrap_or(found.offset));
            let mut message = self.map.message(line, message);
            if let Some(path) = instance {
                message.push_str(&in_instance(path));
            }
            message
        })
    }
}

pub(super) fn in_instance(path: &str) -> String {
    format!(" (instance {path})")
}

/// Change the text of an error that is about the input. The others describe
/// the state of the solver.
fn with_message(error: SpicError, change: impl FnOnce(String) -> String) -> SpicError {
    match error {
        SpicError::Parse(message) => SpicError::Parse(change(message)),
        SpicError::Circuit(message) => SpicError::Circuit(change(message)),
        SpicError::Analysis(message) => SpicError::Analysis(change(message)),
        SpicError::InvalidElement(message) => SpicError::InvalidElement(change(message)),
        // The text of this kind is the bare name of the node.
        SpicError::NodeNotFound(node) => SpicError::NodeNotFound(change(format!("'{node}'"))),
        other => other,
    }
}

/// The text of an error about the input, without its kind.
pub(crate) fn message_of(error: &SpicError) -> String {
    match error {
        SpicError::Parse(message)
        | SpicError::Circuit(message)
        | SpicError::Analysis(message)
        | SpicError::InvalidElement(message) => message.clone(),
        SpicError::NodeNotFound(node) => format!("'{node}'"),
        other => other.to_string(),
    }
}

fn shortened(card: &str) -> String {
    const LIMIT: usize = 60;
    let card = statement(card);
    match card.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", card[..end].trim_end()),
        None => card.to_owned(),
    }
}

fn statement(card: &str) -> &str {
    card.split_once(';').map_or(card, |(text, _)| text).trim()
}

/// Offset of the last assignment to a name. An earlier line may contain the
/// same name, or a longer one that ends with it.
pub(super) fn assignment_offset(card: &str, key: &str) -> Option<usize> {
    let upper = card.to_ascii_uppercase();
    let found = upper
        .match_indices(&key.to_ascii_uppercase())
        .filter(|(i, _)| {
            upper[..*i].ends_with(|ch: char| ch.is_whitespace() || ch == '(' || ch == ',')
                && upper[*i + key.len()..].trim_start().starts_with('=')
        })
        .last();
    found.map(|(i, _)| i)
}

/// What a message quotes from a card.
struct Quoted {
    /// Offset of the first quoted field in the card, or zero.
    offset: usize,
    /// Whether the message names the card or one of its fields.
    names_card: bool,
}

impl Quoted {
    fn find(card: &CardText<'_>, message: &str) -> Self {
        let text = card.text;
        let statement = text.split_once(';').map_or(text, |(text, _)| text);
        let words = NetlistParser::split_line(statement);
        let is_directive = words.first().is_some_and(|word| word.starts_with('.'));
        let is_declaration = is_directive
            && [".MODEL", ".SUBCKT"]
                .iter()
                .any(|keyword| words[0].eq_ignore_ascii_case(keyword));
        // The name identifies the card, but no field in it.
        let name = words.get(usize::from(is_declaration)).copied();
        let is_name = |quoted: &str| {
            name.is_some_and(|name| {
                let path = quoted.len().checked_sub(name.len());
                path.and_then(|path| quoted.get(path..))
                    .is_some_and(|end| end.eq_ignore_ascii_case(name))
                    && path.is_some_and(|path| path == 0 || quoted[..path].ends_with('.'))
            })
        };
        let values = match is_directive {
            true => words.get(1).and_then(|word| offset_in(statement, word)),
            false => values_offset(statement, &words),
        };
        let values = values.unwrap_or(statement.len());
        // The second of two assignments is one too many.
        let is_repeated = message.contains("twice") || message.contains("repeated");
        let caller = card
            .instance
            .and_then(|path| path.rsplit_once('.'))
            .map(|(caller, _)| format!("{caller}."));

        let mut names_card = false;
        // A message can quote an expression and then a name in it.
        let mut field: Option<std::ops::Range<usize>> = None;
        for (key, quoted) in quoted_parts(message) {
            if is_name(quoted) {
                names_card = true;
                continue;
            }
            let local = caller
                .as_deref()
                .and_then(|caller| quoted.strip_prefix(caller));
            let assigned = key.map(|key| format!("{key}={quoted}"));
            let candidates = [assigned.as_deref(), Some(quoted), local];
            for candidate in candidates.into_iter().flatten() {
                let found = occurrences(statement, candidate);
                if let Some(field) = &mut field {
                    let mut inner = found.into_iter();
                    if let Some(part) =
                        inner.find(|part| field.start <= part.start && part.end <= field.end)
                    {
                        *field = part;
                    }
                    continue;
                }
                // Nodes and models come first and may be spelled like a value.
                let mut in_values = found.iter().filter(|part| part.start >= values);
                let first = match is_repeated {
                    true => in_values.next_back(),
                    false => in_values.next(),
                };
                field = first.or(found.last()).cloned();
            }
        }
        let assigned = || {
            let mut keys = message
                .split_whitespace()
                .filter_map(|word| word.split_once('='))
                .filter(|(key, _)| !key.is_empty());
            keys.find_map(|(key, _)| assignment_offset(statement, key))
        };
        Self {
            names_card: names_card || field.is_some(),
            offset: field
                .map(|field| field.start)
                .or_else(assigned)
                .unwrap_or(0),
        }
    }
}

/// Whether a card contains a text that a message quotes.
pub(super) fn contains_field(card: &str, message: &str) -> bool {
    quoted_parts(message)
        .into_iter()
        .any(|(_, quoted)| !occurrences(statement(card), quoted).is_empty())
}

/// The texts between quotes, and the names in probes such as `V(name)` and
/// `VDB(name)`. In `W='1x'` the text has the key W.
pub(super) fn quoted_parts(message: &str) -> Vec<(Option<&str>, &str)> {
    let mut parts = Vec::new();
    let mut rest = message;
    while let Some(at) = rest.find(['\'', '(']) {
        let (before, tail) = (&rest[..at], &rest[at + 1..]);
        if rest[at..].starts_with('(') {
            let function = before.rsplit(char::is_whitespace).next();
            let is_probe = function.and_then(Projection::parse).is_some();
            let name = tail.split_once(')').map(|(name, _)| name);
            parts.extend(name.filter(|_| is_probe).map(|name| (None, name)));
            rest = tail;
            continue;
        }
        // A quoted expression may have quotes of its own.
        let end = match tail.strip_prefix('\'') {
            Some(inner) => inner.find("''").map(|end| end + 2),
            // A name may contain an apostrophe, but no space.
            None => tail
                .split(char::is_whitespace)
                .next()
                .and_then(|word| word.rfind('\'')),
        };
        let Some(end) = end.or_else(|| tail.find('\'')) else {
            break;
        };
        let word = before.rsplit(char::is_whitespace).next();
        let key = word.and_then(|word| word.strip_suffix('='));
        let quoted = &tail[..end];
        if !quoted.is_empty() {
            parts.push((key.filter(|key| !key.is_empty()), quoted));
        }
        rest = &tail[end + 1..];
    }
    parts
}

/// Places of a text in a card. Fields are quoted with single spaces and
/// sometimes in upper case, so compare neither.
pub(super) fn occurrences(card: &str, quoted: &str) -> Vec<std::ops::Range<usize>> {
    let letters = |text: &str| -> Vec<(usize, char)> {
        let all = text.char_indices().filter(|(_, c)| !c.is_whitespace());
        all.map(|(at, c)| (at, c.to_ascii_uppercase())).collect()
    };
    let (card, quoted) = (letters(card), letters(quoted));
    if quoted.is_empty() {
        return Vec::new();
    }
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
    // `a` is no field of `abc`, but one of `V(a)` and of `a b`.
    let is_split = |left: usize| {
        let ((at, a), (next, b)) = (card[left], card[left + 1]);
        at + a.len_utf8() != next || !in_name(a) || !in_name(b)
    };
    card.windows(quoted.len())
        .enumerate()
        .filter(|(start, window)| {
            let end = start + window.len();
            window.iter().zip(&quoted).all(|((_, a), (_, b))| a == b)
                && (*start == 0 || is_split(start - 1))
                && (end == card.len() || is_split(end - 1))
        })
        .map(|(_, window)| {
            let (last, c) = window[window.len() - 1];
            window[0].0..last + c.len_utf8()
        })
        .collect()
}

fn offset_in(text: &str, field: &str) -> Option<usize> {
    text.substr_range(field).map(|range| range.start)
}

/// Offset of the first value of a device, behind the names on its card.
fn values_offset(statement: &str, words: &[&str]) -> Option<usize> {
    let fields = split_card(words).unwrap_or_else(|_| words.to_vec());
    let component = ComponentKind::from_designator(fields.first()?);
    let names = NetlistParser::name_count(&component, &fields);
    offset_in(statement, fields.get(names + 1)?)
}
