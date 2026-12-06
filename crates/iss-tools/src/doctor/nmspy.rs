//! The `nmspy` version check against the probe virtual environment.
//!
//! The real probe runs `probes\.venv\Scripts\python.exe -c` with an
//! importlib.metadata query. The game is never imported or launched.

use std::path::{Path, PathBuf};
use std::time::Duration;

use iss_logic::version::Version;

use super::process::{self, RunError};
use super::report::{CheckStatus, NmSpyReport};

const NMSPY_TIMEOUT: Duration = Duration::from_secs(20);
const METADATA_QUERY: &str = "import importlib.metadata as m\n\
try:\n    \
    print('NM_SPY_VERSION=' + m.version('nmspy'))\n\
except m.PackageNotFoundError:\n    \
    print('NM_SPY_MISSING')\n";

/// What the probe found in the virtual environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmSpyDetection {
    /// The venv Python path, when it exists.
    pub python: Option<PathBuf>,
    /// The installed `nmspy` version, when the metadata query succeeded.
    pub version: Option<String>,
    /// Why no version could be read.
    pub note: Option<String>,
}

/// Source of the `nmspy` version.
///
/// Production uses [`RealNmSpyProbe`]; tests inject the installed version so
/// the warning/exit-code rules can be checked without a real venv.
pub trait NmSpyProbe {
    fn detect(&self, repo_root: &Path) -> NmSpyDetection;
}

/// Runs the real importlib.metadata query in `probes/.venv`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealNmSpyProbe;

impl NmSpyProbe for RealNmSpyProbe {
    fn detect(&self, repo_root: &Path) -> NmSpyDetection {
        let python = repo_root
            .join("probes")
            .join(".venv")
            .join("Scripts")
            .join("python.exe");
        if !python.is_file() {
            return NmSpyDetection {
                python: Some(python),
                version: None,
                note: Some("probe virtual environment is missing; run ./dev probe-env".to_owned()),
            };
        }
        match process::run(&python, &["-c", METADATA_QUERY], NMSPY_TIMEOUT) {
            Ok(captured) if captured.success() => {
                if let Some(version) = captured
                    .stdout
                    .lines()
                    .find_map(|line| line.strip_prefix("NM_SPY_VERSION="))
                {
                    NmSpyDetection {
                        python: Some(python),
                        version: Some(version.trim().to_owned()),
                        note: None,
                    }
                } else if captured.stdout.contains("NM_SPY_MISSING") {
                    NmSpyDetection {
                        python: Some(python),
                        version: None,
                        note: Some("nmspy is not installed in probes/.venv".to_owned()),
                    }
                } else {
                    NmSpyDetection {
                        python: Some(python),
                        version: None,
                        note: Some("nmspy metadata query returned no version".to_owned()),
                    }
                }
            }
            Ok(captured) => NmSpyDetection {
                python: Some(python),
                version: None,
                note: Some(format!(
                    "nmspy metadata query exited with code {:?}: {}",
                    captured.code,
                    captured.stderr.trim()
                )),
            },
            Err(error) => NmSpyDetection {
                python: Some(python),
                version: None,
                note: Some(match error {
                    RunError::NotFound => "probe Python executable not found".to_owned(),
                    other => format!("cannot run probe Python: {other}"),
                }),
            },
        }
    }
}

/// Applies the build-match rule and produces the `nmspy` report plus a warning.
///
/// A missing venv or an installed version that differs from a known game build
/// is a warning, never a required failure (Req 21.8).
#[must_use]
pub fn check_nmspy(detection: &NmSpyDetection, game_build: &str) -> (NmSpyReport, Option<String>) {
    let Some(installed) = detection.version.clone() else {
        let reason = detection
            .note
            .clone()
            .unwrap_or_else(|| "nmspy version is unknown".to_owned());
        return (
            NmSpyReport {
                installed: None,
                matches_build: false,
                status: CheckStatus::Warn,
            },
            Some(reason),
        );
    };

    if game_build == "unknown" {
        return (
            NmSpyReport {
                installed: Some(installed),
                matches_build: false,
                status: CheckStatus::Ok,
            },
            None,
        );
    }

    let matches = match (Version::parse(&installed), Version::parse(game_build)) {
        (Ok(found), Ok(build)) => found == build,
        _ => false,
    };
    if matches {
        (
            NmSpyReport {
                installed: Some(installed),
                matches_build: true,
                status: CheckStatus::Ok,
            },
            None,
        )
    } else {
        let warning = format!(
            "nmspy {installed} does not match game build {game_build}; probes may not work until a matching nmspy release is installed"
        );
        (
            NmSpyReport {
                installed: Some(installed),
                matches_build: false,
                status: CheckStatus::Warn,
            },
            Some(warning),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detection(version: Option<&str>) -> NmSpyDetection {
        NmSpyDetection {
            python: Some(PathBuf::from("python.exe")),
            version: version.map(str::to_owned),
            note: None,
        }
    }

    #[test]
    fn missing_venv_is_a_warning() {
        let d = NmSpyDetection {
            python: None,
            version: None,
            note: Some("probe virtual environment is missing".to_owned()),
        };
        let (report, warning) = check_nmspy(&d, "186923");
        assert_eq!(report.status, CheckStatus::Warn);
        assert_eq!(report.installed, None);
        assert!(!report.matches_build);
        assert!(warning.is_some_and(|w| w.contains("missing")));
    }

    #[test]
    fn matching_build_is_ok() {
        let (report, warning) = check_nmspy(&detection(Some("186923.0")), "186923");
        assert_eq!(report.status, CheckStatus::Ok);
        assert!(report.matches_build);
        assert_eq!(warning, None);
    }

    #[test]
    fn mismatch_warns_and_names_both_versions() {
        let (report, warning) = check_nmspy(&detection(Some("187080.0")), "186923");
        assert_eq!(report.status, CheckStatus::Warn);
        assert!(!report.matches_build);
        let warning = warning.expect("warning");
        assert!(warning.contains("187080.0"));
        assert!(warning.contains("186923"));
    }

    #[test]
    fn unknown_build_does_not_warn_for_an_installed_nmspy() {
        let (report, warning) = check_nmspy(&detection(Some("187080.0")), "unknown");
        assert_eq!(report.status, CheckStatus::Ok);
        assert!(!report.matches_build);
        assert_eq!(warning, None);
    }
}
