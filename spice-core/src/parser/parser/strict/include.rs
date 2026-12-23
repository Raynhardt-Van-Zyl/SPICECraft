//! Splice texts supplied by the caller into a strict deck. This module
//! has no way to open a file. An unknown name is always an error.
use super::super::lines::{before_dollar, is_comment, without_byte_order_mark};
use crate::{Result, SpicError};
use std::collections::BTreeMap;

/// Named texts available to `.INC` and `.INCLUDE` cards in strict input.
///
/// A name is a case-sensitive relative path below a virtual root, with `/`
/// between its parts. The deck itself sits at the root. A reference inside
/// `models/power.inc` starts from `models`. Names never refer to files on
/// the host. The associated limits bound the text added by one deck.
#[derive(Debug, Clone, Default)]
pub struct IncludeSources {
    texts: BTreeMap<String, String>,
}

impl IncludeSources {
    /// Nested includes, counting one directly below the deck as 1.
    pub const MAX_DEPTH: usize = 16;
    /// Include cards expanded, counting every repetition.
    pub const MAX_INCLUDES: usize = 1_024;
    /// Physical lines added to the deck, including comments.
    pub const MAX_LINES: usize = 1_000_000;
    /// UTF-8 bytes added to the deck.
    pub const MAX_BYTES: usize = 16 << 20;

    pub fn new() -> Self {
        Self::default()
    }

    /// Bind a name to its text. A name can only be bound once, even with a
    /// different spelling of the same path such as `./diodes.inc`.
    pub fn insert(&mut self, name: &str, text: impl Into<String>) -> Result<()> {
        let path = resolve("", name)
            .map_err(|reason| SpicError::Parse(format!("include source '{name}' {reason}")))?;
        if self.texts.contains_key(&path) {
            return Err(SpicError::Parse(format!(
                "include source '{path}' is already defined"
            )));
        }
        self.texts.insert(path, text.into());
        Ok(())
    }
}

/// Resolve a reference without touching the filesystem. `from` is the
/// normalized name of the source holding the reference, or empty for the deck.
fn resolve(from: &str, reference: &str) -> std::result::Result<String, &'static str> {
    if reference.starts_with('/')
        || reference.contains(['\\', ':'])
        || reference.contains(char::is_control)
    {
        return Err("is not a relative path with '/' separators");
    }
    let mut parts: Vec<_> = from
        .rsplit_once('/')
        .map_or(Vec::new(), |(directory, _)| directory.split('/').collect());
    let mut names_a_source = false;
    for part in reference.split('/') {
        names_a_source = false;
        match part {
            "" => return Err("has an empty path component"),
            "." => {}
            ".." => {
                parts.pop().ok_or("leaves the source root")?;
            }
            name => {
                parts.push(name);
                names_a_source = true;
            }
        }
    }
    if !names_a_source {
        return Err("does not name a source");
    }
    Ok(parts.join("/"))
}

fn keyword(card: &str) -> &str {
    card.split(|c: char| c == ';' || c.is_whitespace())
        .next()
        .unwrap_or_default()
}

fn operand(card: &str) -> std::result::Result<&str, &'static str> {
    let text = card[keyword(card).len()..].trim();
    // Quotes protect a semicolon in the name. Outside them it starts a comment.
    for quote in ['"', '\''] {
        if let Some(rest) = text.strip_prefix(quote) {
            return rest
                .split_once(quote)
                .filter(|(_, tail)| tail.is_empty() || is_comment(tail.trim_start()))
                .map(|(name, _)| name)
                .ok_or("has mismatched quotes");
        }
    }
    let text = before_dollar(text);
    let text = text.split_once(';').map_or(text, |(text, _)| text).trim();
    if text.is_empty() {
        return Err("needs a source name");
    }
    if text.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        return Err("takes one source name, quoted if it contains spaces");
    }
    Ok(text)
}

// One occurrence of a source. Including a text twice gives two frames.
struct Frame<'a> {
    label: &'a str,
    parent: Option<(usize, usize)>,
}

// Lines from `start` of the expanded text come from consecutive lines
// of one frame, until the next segment.
struct Segment {
    start: usize,
    frame: usize,
    line: usize,
}

/// Trace one-based lines of the expanded text back to their authored source.
pub(super) struct SourceMap<'a> {
    frames: Vec<Frame<'a>>,
    segments: Vec<Segment>,
}

impl<'a> SourceMap<'a> {
    pub(super) fn single(label: &'a str) -> Self {
        Self {
            frames: vec![Frame {
                label,
                parent: None,
            }],
            segments: vec![Segment {
                start: 1,
                frame: 0,
                line: 1,
            }],
        }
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
        let (frame, line) = self.locate(line);
        self.error_in(frame, line, message)
    }

    fn error_in(&self, frame: usize, line: usize, message: impl std::fmt::Display) -> SpicError {
        let Frame { label, mut parent } = self.frames[frame];
        let mut text = format!("{label}:{line}: {message}");
        let mut callers = Vec::new();
        while let Some((frame, line)) = parent {
            callers.push(format!("{}:{line}", self.frames[frame].label));
            parent = self.frames[frame].parent;
        }
        if !callers.is_empty() {
            text.push_str(&format!(" (included from {})", callers.join(", ")));
        }
        SpicError::Parse(text)
    }
}

/// Replace each include card with its text. The result needs no sources, so
/// later passes and source replay see an ordinary self-contained deck.
pub(super) fn expand<'a>(
    deck: &'a str,
    label: &'a str,
    sources: &'a IncludeSources,
) -> Result<(String, SourceMap<'a>)> {
    let mut expansion = Expansion {
        sources,
        text: String::with_capacity(deck.len()),
        map: SourceMap {
            segments: Vec::new(),
            ..SourceMap::single(label)
        },
        emitted: 0,
        active: Vec::new(),
        added_bytes: 0,
        added_lines: 0,
    };
    expansion.splice(deck, 0)?;
    Ok((expansion.text, expansion.map))
}

struct Expansion<'a> {
    sources: &'a IncludeSources,
    text: String,
    map: SourceMap<'a>,
    emitted: usize,
    // Names from the deck down to the current source, excluding the deck.
    active: Vec<&'a str>,
    added_bytes: usize,
    added_lines: usize,
}

impl<'a> Expansion<'a> {
    fn begin_segment(&mut self, frame: usize, line: usize) {
        self.map.segments.push(Segment {
            start: self.emitted + 1,
            frame,
            line,
        });
    }

    fn splice(&mut self, source: &'a str, frame: usize) -> Result<()> {
        let included = frame != 0;
        // The deck has lost its mark before.
        let source = match included {
            true => without_byte_order_mark(source),
            false => source,
        };
        self.begin_segment(frame, 1);
        // Joining '+' lines only after the splice would let a source modify
        // a card it does not own. The deck's own start is checked later.
        let mut at_boundary = included;
        for (index, raw) in source.split_inclusive('\n').enumerate() {
            let line = index + 1;
            let card = raw.trim();
            if card.starts_with('+') {
                if at_boundary {
                    return Err(self.map.error_in(
                        frame,
                        line,
                        "continuation '+' cannot cross an include boundary",
                    ));
                }
            } else if !card.is_empty() && !is_comment(card) {
                at_boundary = false;
                let name = keyword(card);
                if name.eq_ignore_ascii_case(".inc") || name.eq_ignore_ascii_case(".include") {
                    self.include(card, frame, line)?;
                    self.begin_segment(frame, line + 1);
                    at_boundary = true;
                    continue;
                }
                if included && name.eq_ignore_ascii_case(".end") {
                    return Err(self.map.error_in(
                        frame,
                        line,
                        "an included source cannot end the deck with .END",
                    ));
                }
            }
            if included {
                self.added_bytes += raw.len();
                self.added_lines += 1;
                for (added, limit, unit) in [
                    (self.added_bytes, IncludeSources::MAX_BYTES, "bytes"),
                    (self.added_lines, IncludeSources::MAX_LINES, "lines"),
                ] {
                    if added > limit {
                        return Err(self.map.error_in(
                            frame,
                            line,
                            format!("included text exceeds {limit} {unit}"),
                        ));
                    }
                }
            }
            self.text.push_str(raw);
            if !raw.ends_with('\n') {
                self.text.push('\n');
            }
            self.emitted += 1;
        }
        Ok(())
    }

    fn include(&mut self, card: &str, frame: usize, line: usize) -> Result<()> {
        let fail = |message: String| Err(self.map.error_in(frame, line, message));
        let name = match operand(card) {
            Ok(name) => name,
            Err(reason) => return fail(format!("'{card}' {reason}")),
        };
        let path = match resolve(self.active.last().unwrap_or(&""), name) {
            Ok(path) => path,
            Err(reason) => return fail(format!("include name '{name}' {reason}")),
        };
        let Some((path, text)) = self.sources.texts.get_key_value(&path) else {
            return fail(format!("include source '{path}' was not supplied"));
        };
        if let Some(first) = self.active.iter().position(|active| active == path) {
            let cycle = self.active[first..].join(" -> ");
            return fail(format!("include cycle {cycle} -> {path}"));
        }
        if self.active.len() == IncludeSources::MAX_DEPTH {
            return fail(format!(
                "includes nest more than {} levels deep",
                IncludeSources::MAX_DEPTH
            ));
        }
        // Frame zero is the deck. Every expansion adds one frame, so empty
        // texts that fan out at each level stay bounded too.
        if self.map.frames.len() > IncludeSources::MAX_INCLUDES {
            return fail(format!(
                "deck expands more than {} includes",
                IncludeSources::MAX_INCLUDES
            ));
        }
        let child = self.map.frames.len();
        self.map.frames.push(Frame {
            label: path,
            parent: Some((frame, line)),
        });
        self.active.push(path);
        self.splice(text, child)?;
        self.active.pop();
        Ok(())
    }
}
