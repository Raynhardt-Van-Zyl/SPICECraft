//! Assemble SPICE cards once for all parser and assembler passes.
use std::borrow::Cow;

fn before_comment(line: &str) -> &str {
    line.split_once(';')
        .map_or(line, |(text, _)| text)
        .trim_end()
}

/// Most cards borrow their single physical line. Only a continued card
/// needs a buffer. Inline comments end at the physical newline.
pub(super) fn logical_lines(input: &str) -> Result<Vec<Cow<'_, str>>, String> {
    let mut lines = Vec::new();
    let mut previous: Option<usize> = None;
    let mut control = false;
    for (number, raw) in input.lines().enumerate() {
        let text = raw.trim_start();
        if text.is_empty() || text.starts_with(['*', ';']) {
            lines.push(Cow::Borrowed(raw));
            continue;
        }
        if !control {
            if let Some(rest) = text.strip_prefix('+') {
                let Some(index) = previous else {
                    return Err(format!(
                        "orphan continuation '+' on line {} without a preceding card",
                        number + 1
                    ));
                };
                let part = before_comment(rest).trim_start();
                if part.is_empty() {
                    return Err(format!("empty continuation on line {}", number + 1));
                }
                // Strip the first comment once. Rescanning the joined string
                // on each continuation would make large PWL tables quadratic.
                let card = &mut lines[index];
                if let Cow::Borrowed(first) = card {
                    *first = before_comment(first);
                }
                let joined = card.to_mut();
                joined.push(' ');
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
        lines.push(Cow::Borrowed(raw));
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
