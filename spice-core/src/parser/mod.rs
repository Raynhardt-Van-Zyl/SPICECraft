mod jit;
#[allow(
    clippy::module_inception,
    reason = "keep the netlist parser implementation separate from the public parser facade"
)]
pub(crate) mod parser;
mod tokenizer;

pub mod expression {
    pub use crate::expression::*;
}

pub use crate::expression::{evaluate_with_params, parse_parameter_value, Expr, ExpressionParser};
pub use jit::{JitCompiledExpr, JitEvalContext, JitExpressionCache, JitOp, JitOptimizer};
pub(crate) use parser::strict::locate_refusal;
pub use parser::strict::IncludeSources;
pub use parser::{
    AcSweep, AnalysisDirective, ControlBlock, ControlCommand, NetlistParser, ParsedNetlist,
};
pub use tokenizer::Tokenizer;

use crate::circuit::Circuit;
use crate::netlist::{NetlistDocument, PreparedNetlist};
use crate::{Result, SpicError};
use std::io::Read;

pub fn parse_netlist(input: &str) -> Result<Circuit> {
    let mut parser = NetlistParser::new(input);
    parser.parse()
}

pub fn parse_netlist_with_controls(input: &str) -> Result<(Circuit, Option<ControlBlock>)> {
    let mut parser = NetlistParser::new(input);
    parser.parse_with_controls()
}

pub fn parse_netlist_full(input: &str) -> Result<ParsedNetlist> {
    let mut parser = NetlistParser::new(input);
    parser.parse_full()
}

pub fn parse_netlist_document(input: &str) -> Result<NetlistDocument> {
    let mut parser = NetlistParser::new(input);
    parser.parse_document()
}

/// Parse a native document and retain the typed operands needed by parameter sweeps.
pub fn parse_prepared_netlist(input: &str) -> Result<PreparedNetlist> {
    NetlistParser::new(input).parse_prepared_document()
}

/// Like [`parse_prepared_netlist`], and start each error with the name of the
/// source and the line. `source_name` is a label. No file is opened.
pub fn parse_prepared_netlist_named(input: &str, source_name: &str) -> Result<PreparedNetlist> {
    NetlistParser::named(input, source_name).parse_prepared_document()
}

/// Prepare a self-contained deck, rejecting unsupported directives and
/// undeclared or unsupported models before returning a reusable document.
/// The first .END terminates the input. `source_name` labels diagnostics
/// only. This function never opens any files.
pub fn parse_prepared_netlist_strict(input: &str, source_name: &str) -> Result<PreparedNetlist> {
    parser::strict::prepare(input, source_name, None)
}

/// Apply the [strict checks](parse_prepared_netlist_strict) to a deck whose
/// `.INC` and `.INCLUDE` cards name texts in `includes`. Each card is replaced
/// by its text before preparation. A name missing from the collection is an
/// error. This function never opens any files.
pub fn parse_prepared_netlist_strict_with_includes(
    input: &str,
    source_name: &str,
    includes: &IncludeSources,
) -> Result<PreparedNetlist> {
    parser::strict::prepare(input, source_name, Some(includes))
}

/// Every reason why [strict import](parse_prepared_netlist_strict) refuses a
/// deck, in order of the checks, with the source line. The default mode ignores
/// or guesses these inputs. An empty list means that strict import accepts the
/// deck, unless the first line is a title without a mark. Text after `.END` is
/// in the list too, because only the default mode reads it.
pub fn netlist_warnings(input: &str, source_name: &str) -> Vec<String> {
    parser::strict::warnings(input, source_name)
}

pub fn parse_netlist_file<R: Read>(mut reader: R) -> Result<Circuit> {
    let mut content = String::new();
    reader
        .read_to_string(&mut content)
        .map_err(|e| SpicError::Parse(e.to_string()))?;
    parse_netlist(&content)
}
