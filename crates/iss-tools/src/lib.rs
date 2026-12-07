//! `iss-tools` library: the environment doctor and the build-artifact scanner.
//!
//! `main.rs` is a thin wrapper; integration tests use these modules directly.

pub mod cli;
pub mod doctor;
pub mod probe_check;
pub mod re_lint;
pub mod scan;
pub mod sigscan;
