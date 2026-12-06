//! Command-line interface definition for `iss-tools`.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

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
    Doctor(DoctorArgs),
    /// Fail if any build artifact under <DIR> is named winhttp.dll.
    ScanArtifacts {
        /// Directory to scan (for example `target`).
        dir: PathBuf,
    },
}

/// Arguments of `iss-tools doctor`.
///
/// Relative paths resolve against the current directory; `dev doctor` runs from the repo root.
#[derive(Debug, Clone, Args)]
pub struct DoctorArgs {
    /// Game folder to inspect. `ISS_GAME_DIR`, when set, takes precedence over this.
    #[arg(long, value_name = "PATH")]
    pub game_dir: Option<PathBuf>,
    /// Where to write the machine-readable report.
    #[arg(long, value_name = "PATH", default_value = ".iss/doctor.json")]
    pub json: PathBuf,
    /// Where to write the discovered local configuration.
    #[arg(long, value_name = "PATH", default_value = ".iss/local.toml")]
    pub local: PathBuf,
    /// What to print on stdout (the files are always written).
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
}

/// Stdout format of the doctor report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Human-readable text.
    Text,
    /// The JSON report.
    Json,
    /// Text followed by JSON.
    Both,
}

#[cfg(test)]
mod tests {
    use super::{Cli, Command, Format};
    use clap::{CommandFactory, Parser};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn doctor_defaults() {
        let cli = Cli::try_parse_from(["iss-tools", "doctor"]).expect("parses");
        let Command::Doctor(args) = cli.command else {
            panic!("expected doctor");
        };
        assert_eq!(args.game_dir, None);
        assert_eq!(args.json, std::path::PathBuf::from(".iss/doctor.json"));
        assert_eq!(args.local, std::path::PathBuf::from(".iss/local.toml"));
        assert_eq!(args.format, Format::Text);
    }

    #[test]
    fn doctor_options_and_bad_format() {
        let cli = Cli::try_parse_from([
            "iss-tools",
            "doctor",
            "--game-dir",
            r"D:\x\No Man's Sky",
            "--format",
            "both",
        ])
        .expect("parses");
        let Command::Doctor(args) = cli.command else {
            panic!("expected doctor");
        };
        assert_eq!(
            args.game_dir.as_deref(),
            Some(std::path::Path::new(r"D:\x\No Man's Sky"))
        );
        assert_eq!(args.format, Format::Both);
        let err = Cli::try_parse_from(["iss-tools", "doctor", "--format", "xml"]).unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }
}
