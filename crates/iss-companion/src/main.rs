//! `iss-companion`: the developer-only external Probe session Companion.
//!
//! The binary starts a normal local desktop process. It never loads into NMS
//! or pyMHF, opens a game process, or registers a global hotkey.

use std::path::PathBuf;

use clap::Parser;
use eframe::egui;
use iss_companion::app::{CompanionApp, CompanionConfig};

#[derive(Debug, Parser)]
#[command(
    name = "iss-companion",
    about = "External read-only checklist companion for ISS Probe_Sessions"
)]
struct Cli {
    /// Session id to preselect, without opening or writing a `Run_Record`.
    #[arg(long)]
    session: Option<String>,
    /// Existing probes/output root. The Companion never creates it.
    #[arg(long)]
    output_root: Option<PathBuf>,
    /// `Checklist_Definition` directory containing versioned TOML files.
    #[arg(long)]
    checklists: Option<PathBuf>,
    /// Repository root used for defaults and .iss/local.toml safety roots.
    #[arg(long)]
    repo_root: Option<PathBuf>,
}

fn main() -> eframe::Result<()> {
    let cli = Cli::parse();
    let repo_root = cli
        .repo_root
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let mut config = CompanionConfig::from_repo_root(repo_root).with_initial_session(cli.session);
    if let Some(output_root) = cli.output_root {
        config.output_root = output_root;
    }
    if let Some(checklists) = cli.checklists {
        config.checklists_dir = checklists;
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ISS Probe Session Companion")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([560.0, 420.0])
            .with_clamp_size_to_monitor_size(true),
        ..Default::default()
    };
    eframe::run_native(
        "iss-companion",
        options,
        Box::new(move |_creation_context| Ok(Box::new(CompanionApp::new(config)))),
    )
}
