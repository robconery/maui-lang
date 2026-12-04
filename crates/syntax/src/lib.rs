//! Lexer, parser and formatter for the Maui language.
// Diagnostics are the cold path; keeping them unboxed keeps the parser simple.
#![allow(clippy::result_large_err)]

pub mod ast;
pub mod diag;
pub mod format;
pub mod lexer;
pub mod parser;

pub use diag::{closest, Diag, Level, Source, Span};
pub use parser::parse;
