//! Checks for the Maui language: names, types, architecture, cohesion and the budget.
// Diagnostics are the cold path; keeping them unboxed keeps the parser simple.
#![allow(clippy::result_large_err)]

pub mod budget;
pub mod checker;
pub mod ir;
pub mod sql;
pub mod view;

pub use checker::{check_sources, Checked, FAN_OUT_CAP};
