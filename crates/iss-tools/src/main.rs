//! `iss-tools`: the ISS environment doctor and build-artifact scanner.

use std::process::ExitCode;

use clap::Parser;

use iss_tools::cli::{Cli, Command};
use iss_tools::{doctor, scan};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Doctor(args) => doctor::run(&args),
        Command::ScanArtifacts { dir } => scan::run(&dir),
    }
}
