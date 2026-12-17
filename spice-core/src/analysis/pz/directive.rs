use crate::{parser::NetlistParser, Result, SpicError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoleZeroInput {
    Voltage,
    Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoleZeroRoots {
    Poles,
    Zeros,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoleZeroSweep {
    pub input_positive: String,
    pub input_negative: String,
    pub output_positive: String,
    pub output_negative: String,
    pub input: PoleZeroInput,
    pub roots: PoleZeroRoots,
}

impl PoleZeroSweep {
    /// Decode a single .PZ card without resolving its ports against a circuit.
    pub fn from_directive(line: &str) -> Result<Self> {
        let syntax =
            || SpicError::Parse(".PZ requires in+ in- out+ out- {VOL|CUR} {POL|ZER|PZ}".into());
        let line = line.trim();
        if line.contains(['\r', '\n']) {
            return Err(syntax());
        }
        let fields = NetlistParser::split_line_before_comment(line);
        let [keyword, ip, im, op, om, input, roots] = fields.as_slice() else {
            return Err(syntax());
        };
        if !keyword.eq_ignore_ascii_case(".PZ") {
            return Err(syntax());
        }
        for (port, positive, negative) in [("input", ip, im), ("output", op, om)] {
            for name in [positive, negative] {
                if name.contains(['(', ')', ',', '=', '{', '}', '"', '\'', '*'])
                    || name.contains(char::is_control)
                {
                    return Err(SpicError::Parse(format!(
                        ".PZ requires a bare {port} node name, got '{name}'"
                    )));
                }
            }
            if positive.eq_ignore_ascii_case(negative) {
                return Err(SpicError::Parse(format!(
                    ".PZ requires distinct {port} nodes"
                )));
            }
        }
        let input = match input.to_ascii_uppercase().as_str() {
            "VOL" => PoleZeroInput::Voltage,
            "CUR" => PoleZeroInput::Current,
            _ => return Err(syntax()),
        };
        let roots = match roots.to_ascii_uppercase().as_str() {
            "POL" => PoleZeroRoots::Poles,
            "ZER" => PoleZeroRoots::Zeros,
            "PZ" => PoleZeroRoots::Both,
            _ => return Err(syntax()),
        };
        Ok(Self {
            input_positive: (*ip).to_owned(),
            input_negative: (*im).to_owned(),
            output_positive: (*op).to_owned(),
            output_negative: (*om).to_owned(),
            input,
            roots,
        })
    }
}
