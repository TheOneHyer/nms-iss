//! Read-only screenshot source discovery, watching, and tray correlation.
//!
//! The watcher lists enabled `Screenshot_Source_Folders` at most once per
//! second, never descends into subfolders, and never opens a source image for
//! writing. It exposes pending candidates to the application; attaching one is
//! an explicit user action that copies the image through the existing
//! `RunStore` screenshot importer.

pub mod watch;
