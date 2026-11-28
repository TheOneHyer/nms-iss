//! Command-line interface definition for `iss-tools`.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// ISS developer tools.
#[derive(Debug, Parser)]
#[command(name = "iss-tools", version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// Available subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check the development environment and the game install (read-only).
    Doctor,
    /// Fail if any build artifact under <DIR> is named winhttp.dll.
    ScanArtifacts {
        /// Directory to scan (for example `target`).
        dir: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
