//! Pure, portable logic for ISS (Inventory Search and Sort).
//!
//! This crate has no Windows or game dependencies and performs no I/O, so every
//! function in it can be unit-tested and property-tested on any host.

pub mod artifact_scan;
pub mod backup_name;
pub mod build_marker;
pub mod catalogs;
pub mod coverage;
pub mod overlap;
pub mod path_guard;
pub mod pe;
pub mod pe_image;
pub mod question_catalog;
pub mod re_notes;
pub mod session_log;
pub mod signature;
pub mod vdf;
pub mod version;
