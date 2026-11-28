//! Pure, portable logic for ISS (Inventory Search and Sort).
//!
//! This crate has no Windows or game dependencies and performs no I/O, so every
//! function in it can be unit-tested and property-tested on any host.

pub mod artifact_scan;
pub mod backup_name;
pub mod build_marker;
pub mod path_guard;
pub mod pe;
pub mod vdf;
pub mod version;
