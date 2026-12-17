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

pub fn parse_netlist_file<R: Read>(mut reader: R) -> Result<Circuit> {
    let mut content = String::new();
    reader
        .read_to_string(&mut content)
        .map_err(|e| SpicError::Parse(e.to_string()))?;
    parse_netlist(&content)
}
