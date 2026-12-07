//! `iss-tools`: the ISS environment doctor and build-artifact scanner.

use std::process::ExitCode;

use clap::Parser;

use iss_tools::cli::{Cli, Command};
use iss_tools::{doctor, probe_check, re_lint, scan, sigscan};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Doctor(args) => doctor::run(&args),
        Command::ReLint(args) => re_lint::run(&args),
        Command::Sigscan(args) => sigscan::run(&args),
        Command::ProbeCheck(args) => probe_check::run(&args),
        Command::ScanArtifacts { dir } => scan::run(&dir),
    }
}
