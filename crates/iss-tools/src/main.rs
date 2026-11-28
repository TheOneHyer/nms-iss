//! `iss-tools`: the ISS environment doctor and build-artifact scanner.

mod cli;

use std::process::ExitCode;

use clap::Parser;
// The doctor will call iss-logic's pure parsers; link it now so the
// dependency is real (and not flagged unused) before that code lands.
use iss_logic as _;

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
        Command::ScanArtifacts { dir } => {
            eprintln!(
                "iss-tools scan-artifacts {}: not implemented",
                dir.display()
            );
            ExitCode::from(EXIT_NOT_IMPLEMENTED)
        }
    }
}
