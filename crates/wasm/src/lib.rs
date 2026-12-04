//! WebAssembly output for the Maui language, and the Wasmtime runner for examples.

pub mod codegen;
pub mod encode;
pub mod runner;
pub mod ui;
pub mod worker;

pub use codegen::compile;
pub use runner::{OpReport, Runner};
