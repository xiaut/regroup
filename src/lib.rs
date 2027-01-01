//! Reusable regroup modules.
//!
//! The binary front-end and the integration tests use the same module tree,
//! so tests exercise the code that ships in the `regroup` executable.

pub mod cli;
#[allow(
    clippy::should_implement_trait,
    reason = "DeviceName::from_str is an existing API now exposed by the library"
)]
pub mod config;
pub mod discovery;
pub mod git;
pub mod interactive;
pub mod signing;
pub mod ssh;
pub mod tui;
#[allow(
    clippy::new_without_default,
    reason = "existing UI constructors are unchanged by exposing the library module tree"
)]
pub mod ui;
