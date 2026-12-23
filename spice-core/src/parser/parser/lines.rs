//! Assemble SPICE cards once for all parser and assembler passes.
use std::borrow::Cow;

/// Editors on Windows can store this mark before the first character.
pub(super) fn without_byte_order_mark(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Remove a comment that starts with `$` or `//`. As in ngspice 44.2, `$`
/// needs a space or a comma before it, since `net$1` is a name. Ask for the
/// same before `//`, so that a file name keeps it. The comma goes too.
pub(super) fn before_dollar(line: &str) -> &str {
    let comment = line.match_indices(['$', '/']).find(|&(at, mark)| {
        (mark == "$" || line[at..].starts_with("//"))
            && line[..at].ends_with(|c: char| c.is_whitespace() || c == ',')
    });
    comment.map_or(line, |(at, _)| {
        line[..at].trim_end_matches(|c: char| c.is_whitespace() || c == ',')
    })
}

/// Whether a whole physical line is a comment.
pub(super) fn is_comment(text: &str) -> bool {
    text.starts_with(['*', ';', '$']) || text.starts_with("//")
}

fn before_comment(line: &str) -> &str {
    line.split_once(';')
        .map_or(line, |(text, _)| text)
        .trim_end()
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ContinuationError {
    Orphan,
    Empty,
}

impl ContinuationError {
    /// Callers that splice sources supply the line number to display.
    pub(super) fn on_line(self, line: usize) -> String {
        match self {
            Self::Orphan => {
                format!("orphan continuation '+' on line {line} without a preceding card")
            }
            Self::Empty => format!("empty continuation on line {line}"),
        }
    }
}

/// Most cards borrow their single physical line. Only a continued card
/// needs a buffer. Inline comments end at the physical newline.
pub(super) fn logical_lines(input: &str) -> Result<Vec<Cow<'_, str>>, String> {
    located_lines(input, |_, _, _| {}).map_err(|(line, error)| error.on_line(line))
}

/// Report each fragment's card index, byte offset in the joined card, and
/// one-based physical line. The default parser need not retain a source map.
pub(super) fn located_lines(
    input: &str,
    mut record: impl FnMut(usize, usize, usize),
) -> Result<Vec<Cow<'_, str>>, (usize, ContinuationError)> {
    let mut lines = Vec::new();
    let mut previous: Option<usize> = None;
    let mut control = false;
    for (number, raw) in input.lines().enumerate() {
        let text = raw.trim_start();
        if text.is_empty() || is_comment(text) && !control {
            record(lines.len(), 0, number + 1);
            let is_known = text.is_empty() || text.starts_with(['*', ';']);
            lines.push(Cow::Borrowed(if is_known { raw } else { "*" }));
            continue;
        }
        if !control {
            if let Some(rest) = text.strip_prefix('+') {
                let Some(index) = previous else {
                    return Err((number + 1, ContinuationError::Orphan));
                };
                let part = before_comment(before_dollar(rest)).trim_start();
                if part.is_empty() {
                    return Err((number + 1, ContinuationError::Empty));
                }
                // Strip the first comment once. Rescanning the joined string
                // on each continuation would make large PWL tables quadratic.
                let card = &mut lines[index];
                if let Cow::Borrowed(first) = card {
                    *first = before_comment(first);
                }
                let joined = card.to_mut();
                joined.push(' ');
                record(index, joined.len(), number + 1);
                joined.push_str(part);
                continue;
            }
        }
        let keyword = text
            .split(|c: char| c == ';' || c.is_whitespace())
            .next()
            .unwrap_or_default();
        if keyword.eq_ignore_ascii_case(".control") {
            control = true;
        }
        // Control commands are retained verbatim. A card cannot continue
        // across a control block or after a closing directive.
        previous = if control
            || [".end", ".ends", ".ende", ".endc"]
                .iter()
                .any(|k| keyword.eq_ignore_ascii_case(k))
        {
            None
        } else {
            Some(lines.len())
        };
        if keyword.eq_ignore_ascii_case(".endc") {
            control = false;
        }
        record(lines.len(), 0, number + 1);
        lines.push(Cow::Borrowed(if control {
            raw
        } else {
            before_dollar(raw)
        }));
    }
    Ok(lines)
}

/// Split scalar fields without splitting a grouped expression or a function's
/// argument list. Waveforms also allow commas between top-level operands.
pub(super) fn split_operands(text: &str, commas: bool) -> Result<Vec<&str>, String> {
    let mut fields = Vec::new();
    let mut closings = Vec::new();
    let mut start = 0;
    for (at, c) in text.char_indices() {
        match c {
            '(' => closings.push(')'),
            '{' => closings.push('}'),
            '\'' if closings.last() != Some(&'\'') => closings.push('\''),
            ')' | '}' | '\'' => {
                if closings.pop() != Some(c) {
                    return Err(format!("unmatched '{c}' in '{text}'"));
                }
            }
            _ if closings.is_empty() && (c.is_whitespace() || (commas && c == ',')) => {
                if start < at {
                    fields.push(&text[start..at]);
                }
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    if let Some(expected) = closings.last() {
        return Err(format!("missing '{expected}' in '{text}'"));
    }
    if start < text.len() {
        fields.push(&text[start..]);
    }
    Ok(fields)
}
