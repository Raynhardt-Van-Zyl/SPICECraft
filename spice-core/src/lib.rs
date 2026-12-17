//! Core parser, circuit model, analyses, and solver infrastructure for SPICECraft.
//!
//! This crate is pre-alpha. Public APIs may change before a crate release. Start with
//! [`engine::SimulationSession`] for complete parse/build/run flows. Use
//! [`parser::parse_netlist_document`] and [`netlist::assemble_document`] when
//! working directly with the native parsed netlist boundary.
//!
//! Ground is node index `0`. Analysis result vectors generally omit ground, so a
//! non-ground node voltage is stored at `node_index - 1`.
//!
//! # API Stability
//!
//! The Engine facade is the intended stable-alpha direction:
//!
//! - [`engine::SimulationSession`]
//! - [`engine::AnalysisRequest`]
//! - [`engine::RunOutput`]
//!
//! Native netlist document APIs such as [`parser::parse_netlist_document`],
//! [`netlist::NetlistDocument`], and [`netlist::assemble_document`] are
//! unstable-public while the parser/assembler boundary settles.
//!
//! Lower-level modules such as [`solver`], [`stamping`], and
//! [`circuit::elements`] are implementation surfaces for now. They remain public
//! for tests and focused experimentation, but should not be
//! treated as stable downstream APIs before the crate alpha.

pub mod analysis;
pub mod circuit;
mod constants;
mod decimal;
pub mod engine;
pub mod export;
pub mod expression;
pub mod netlist;
pub mod parser;
pub mod solver;
pub mod stamping;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SpicError {
    #[error("Parse error: {0}")]
    Parse(String),
    #[error("Circuit error: {0}")]
    Circuit(String),
    #[error("Solver error: {0}")]
    Solver(String),
    #[error("Analysis error: {0}")]
    Analysis(String),
    #[error("Convergence failed after {iterations} iterations")]
    ConvergenceFailed { iterations: usize },
    #[error("Singular matrix")]
    SingularMatrix,
    #[error("Invalid element: {0}")]
    InvalidElement(String),
    #[error("Node not found: {0}")]
    NodeNotFound(String),
}

pub type Result<T> = std::result::Result<T, SpicError>;
