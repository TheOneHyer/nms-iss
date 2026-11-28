//! `iss-tools`: the ISS environment doctor and build-artifact scanner.

mod cli;
mod scan;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};

/// Exit code for subcommands that are not implemented yet.
const EXIT_NOT_IMPLEMENTED: u8 = 2;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Doctor => {
            eprintln!("iss-tools doctor: not implemented");
            ExitCode::from(EXIT_NOT_IMPLEMENTED)
        }
        Command::ScanArtifacts { dir } => scan::run(&dir),
    }
}
