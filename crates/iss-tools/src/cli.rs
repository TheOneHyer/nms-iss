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
    /// Check RE notes against the conventions and the question catalog.
    ReLint(ReLintArgs),
    /// Resolve signature catalogs against NMS.exe (read-only).
    Sigscan(SigscanArgs),
    /// Validate a probe `Session_Log` and print its record summary.
    ProbeCheck(ProbeCheckArgs),
    /// Fail if any build artifact under <DIR> is named winhttp.dll.
    ScanArtifacts {
        /// Directory to scan (for example `target`).
        dir: PathBuf,
    },
}

/// Arguments of `iss-tools re-lint`.
///
/// Relative paths resolve against the current directory; `dev re-lint` runs
/// from the repo root.
#[derive(Debug, Clone, Args)]
pub struct ReLintArgs {
    /// RE notes directory, including `diagnosis-questions.md`.
    #[arg(long, value_name = "DIR", default_value = "docs/re-notes")]
    pub notes: PathBuf,
    /// Doctor local configuration. A missing file is allowed; it only skips
    /// staleness warnings and requires `--build` for `--coverage`.
    #[arg(long, value_name = "PATH", default_value = ".iss/local.toml")]
    pub local: PathBuf,
    /// Print per-question coverage for the known `Game_Build`.
    #[arg(long)]
    pub coverage: bool,
    /// `Game_Build` for staleness and coverage; overrides `Local_Config`.
    #[arg(long, value_name = "N")]
    pub build: Option<u32>,
}

/// Arguments of `iss-tools sigscan`.
///
/// Relative paths resolve against the current directory; `dev sigscan` runs from
/// the repo root.
#[derive(Debug, Clone, Args)]
pub struct SigscanArgs {
    /// Executable to scan. Defaults to `Local_Config` `game_dir` plus
    /// `Binaries\NMS.exe`.
    #[arg(long, value_name = "PATH")]
    pub exe: Option<PathBuf>,
    /// Candidate signature catalog.
    #[arg(
        long,
        value_name = "PATH",
        default_value = "docs/re-notes/data/signatures.toml"
    )]
    pub signatures: PathBuf,
    /// NMS.rs ownership catalog.
    #[arg(
        long,
        value_name = "PATH",
        default_value = "docs/re-notes/data/nmsrs-ownership.toml"
    )]
    pub ownership: PathBuf,
    /// Where to write the JSON scan report.
    #[arg(long, value_name = "PATH", default_value = ".iss/sigscan.json")]
    pub out: PathBuf,
    /// What to print on stdout (the report file is always written).
    #[arg(long, value_enum, default_value_t = SigscanFormat::Text)]
    pub format: SigscanFormat,
}

/// Stdout format of the signature scan report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SigscanFormat {
    /// Human-readable summary.
    Text,
    /// The JSON report.
    Json,
}

/// Arguments of `iss-tools probe-check`.
///
/// Relative paths resolve against the current directory; `dev probe-check` runs
/// from the repo root.
#[derive(Debug, Clone, Args)]
pub struct ProbeCheckArgs {
    /// JSON Lines session log to validate.
    #[arg(value_name = "SESSION_JSONL")]
    pub session: PathBuf,
    /// What to print on stdout.
    #[arg(long, value_enum, default_value_t = ProbeCheckFormat::Text)]
    pub format: ProbeCheckFormat,
}

/// Stdout format of the `Session_Log` check report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProbeCheckFormat {
    /// Human-readable summary.
    Text,
    /// The JSON report.
    Json,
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
    use super::{Cli, Command, Format, ProbeCheckFormat, SigscanFormat};
    use clap::{CommandFactory, Parser};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn sigscan_defaults_and_formats() {
        let cli = Cli::try_parse_from(["iss-tools", "sigscan"]).expect("parses");
        let Command::Sigscan(args) = cli.command else {
            panic!("expected sigscan");
        };
        assert_eq!(args.exe, None);
        assert_eq!(
            args.signatures,
            std::path::PathBuf::from("docs/re-notes/data/signatures.toml")
        );
        assert_eq!(
            args.ownership,
            std::path::PathBuf::from("docs/re-notes/data/nmsrs-ownership.toml")
        );
        assert_eq!(args.out, std::path::PathBuf::from(".iss/sigscan.json"));
        assert_eq!(args.format, SigscanFormat::Text);

        let cli = Cli::try_parse_from([
            "iss-tools",
            "sigscan",
            "--exe",
            r"D:\x\NMS.exe",
            "--format",
            "json",
        ])
        .expect("parses");
        let Command::Sigscan(args) = cli.command else {
            panic!("expected sigscan");
        };
        assert_eq!(
            args.exe.as_deref(),
            Some(std::path::Path::new(r"D:\x\NMS.exe"))
        );
        assert_eq!(args.format, SigscanFormat::Json);
    }

    #[test]
    fn probe_check_requires_a_session_and_accepts_text_or_json() {
        let cli =
            Cli::try_parse_from(["iss-tools", "probe-check", "session.jsonl"]).expect("parses");
        let Command::ProbeCheck(args) = cli.command else {
            panic!("expected probe-check");
        };
        assert_eq!(args.session, std::path::PathBuf::from("session.jsonl"));
        assert_eq!(args.format, ProbeCheckFormat::Text);

        let cli = Cli::try_parse_from([
            "iss-tools",
            "probe-check",
            "session.jsonl",
            "--format",
            "json",
        ])
        .expect("parses");
        let Command::ProbeCheck(args) = cli.command else {
            panic!("expected probe-check");
        };
        assert_eq!(args.format, ProbeCheckFormat::Json);

        assert!(Cli::try_parse_from(["iss-tools", "probe-check"]).is_err());
        assert!(
            Cli::try_parse_from([
                "iss-tools",
                "probe-check",
                "session.jsonl",
                "--format",
                "xml"
            ])
            .is_err()
        );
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
