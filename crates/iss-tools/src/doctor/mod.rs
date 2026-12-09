//! `iss-tools doctor`: a read-only environment and game-install report.
//!
//! Reads are performed on tool configuration, the game folder, and the saves
//! folder only; the doctor's own outputs go to `.iss/` (or the paths passed on
//! the command line). Game and save files are opened through [`fsread`], which
//! uses `OpenOptions::new().read(true)` only.
//!
//! Exit codes: 0 = all required checks passed (warnings allowed), 1 = a required
//! check failed or an output could not be written, 2 = usage/configuration error.

pub mod fsread;
pub mod game;
pub mod nmspy;
pub mod process;
pub mod report;
pub mod steam;
pub mod tools;

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use iss_logic::build_marker::BuildResult;
use iss_logic::version::Version;

use crate::cli::{DoctorArgs, Format};

pub use fsread::read_bytes;
pub use nmspy::{NmSpyDetection, NmSpyProbe, RealNmSpyProbe};
pub use report::{
    CheckStatus, ConflictsReport, DoctorOutputs, DoctorReport, GameReport, LocalConfig,
    NmSpyReport, NmsRsReport, ToolReport,
};
pub use tools::{RealToolProbe, ToolDetection, ToolInventory, ToolProbe, ToolSpec, check_tools};

const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;
const GAME_DIR_SOURCE_UNKNOWN: &str = "unknown";

/// Process inputs that tests replace with temp paths.
#[derive(Debug, Clone)]
pub struct DoctorEnv {
    pub repo_root: PathBuf,
    /// `ISS_GAME_DIR`, when non-empty.
    pub iss_game_dir: Option<PathBuf>,
    /// `%APPDATA%`, used to locate the saves folder.
    pub appdata: Option<PathBuf>,
    /// Steam install path; `None` means "not available" (no registry lookup).
    pub steam_path: Option<PathBuf>,
}

impl DoctorEnv {
    /// Reads the real environment and queries the Steam registry.
    #[must_use]
    pub fn from_process(repo_root: PathBuf) -> Self {
        Self {
            repo_root,
            iss_game_dir: env_path("ISS_GAME_DIR"),
            appdata: env_path("APPDATA"),
            steam_path: steam::steam_path_from_registry(),
        }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    let value = env::var_os(name)?;
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
}

/// Runs the doctor with the real environment and real probes.
pub fn run(args: &DoctorArgs) -> ExitCode {
    let cwd = match env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("iss-tools doctor: cannot determine current directory: {e}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let Some(repo_root) =
        find_repo_root(&cwd).or_else(|| find_repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))))
    else {
        eprintln!(
            "iss-tools doctor: cannot find the repository root (tools/tools.toml) from {}",
            cwd.display()
        );
        return ExitCode::from(EXIT_USAGE);
    };
    let inventory_path = repo_root.join("tools").join("tools.toml");
    let inventory = match ToolInventory::load(&inventory_path) {
        Ok(inventory) => inventory,
        Err(e) => {
            eprintln!("iss-tools doctor: {e}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let env = DoctorEnv::from_process(repo_root.clone());
    let probe = RealToolProbe::new(&repo_root);
    run_with(args, &env, &inventory, &probe, &RealNmSpyProbe)
}

/// Runs the doctor with injected environment and probes.
///
/// Tests use this to exercise exit codes, report contents, and the read-only
/// guarantee without touching the real game, saves, or tools.
pub fn run_with(
    args: &DoctorArgs,
    env: &DoctorEnv,
    inventory: &ToolInventory,
    probe: &dyn ToolProbe,
    nmspy_probe: &dyn NmSpyProbe,
) -> ExitCode {
    let outputs = collect(env, args, inventory, probe, nmspy_probe);
    let text = report::render_text(&outputs.report, &outputs.local);
    let json = match report::render_json(&outputs.report) {
        Ok(json) => json,
        Err(e) => {
            eprintln!("iss-tools doctor: cannot serialize report: {e}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    match args.format {
        Format::Text => print!("{text}"),
        Format::Json => print!("{json}"),
        Format::Both => {
            print!("{text}");
            print!("{json}");
        }
    }
    if let Err(e) = report::write_outputs(&outputs, &args.json, &args.local) {
        eprintln!("iss-tools doctor: {e}");
        return ExitCode::from(EXIT_FAILURE);
    }
    if outputs.report.overall == CheckStatus::Fail {
        ExitCode::from(EXIT_FAILURE)
    } else {
        ExitCode::SUCCESS
    }
}

/// Collects the report and local configuration without printing or writing.
#[must_use]
pub fn collect(
    env: &DoctorEnv,
    args: &DoctorArgs,
    inventory: &ToolInventory,
    probe: &dyn ToolProbe,
    nmspy_probe: &dyn NmSpyProbe,
) -> DoctorOutputs {
    let generated_at = report::utc_now();
    let (tools_report, mut warnings, failures) = tools::check_tools(inventory, probe);

    let location = steam::resolve_game_dir(
        env.iss_game_dir.as_deref(),
        args.game_dir.as_deref(),
        env.steam_path.as_deref(),
    );
    let inspection = location.as_ref().map(|loc| game::inspect(&loc.dir));

    if let Some(loc) = &location {
        if !loc.dir.is_dir() {
            warnings.push(format!("game folder {} does not exist", loc.dir.display()));
        } else if let Some(inspection) = &inspection
            && inspection.build == BuildResult::Unknown
        {
            warnings.push(format!(
                "game build could not be determined from {}",
                loc.dir.join("Binaries").join("NMS.exe").display()
            ));
        }
    } else {
        warnings.push("game folder not found; set ISS_GAME_DIR or pass --game-dir".to_owned());
    }

    let build = inspection
        .as_ref()
        .map_or_else(|| BuildResult::Unknown, |i| i.build.clone());
    let (nmspy_report, nmspy_warning) =
        nmspy::check_nmspy(&nmspy_probe.detect(&env.repo_root), build.value_str());
    if let Some(warning) = nmspy_warning {
        warnings.push(warning);
    }

    let mut overall = if failures.is_empty() {
        CheckStatus::Ok
    } else {
        CheckStatus::Fail
    };
    if overall == CheckStatus::Ok
        && (tools_report
            .iter()
            .any(|tool| tool.status == CheckStatus::Warn)
            || !warnings.is_empty())
    {
        overall = CheckStatus::Warn;
    }
    // A warning can never hide a failure.
    if tools_report
        .iter()
        .any(|tool| tool.status == CheckStatus::Fail)
    {
        overall = CheckStatus::Fail;
    }

    let (game_dir, dir_source, steam_buildid) = game_location_fields(location);
    let game_report = GameReport {
        dir: game_dir.clone(),
        dir_source: dir_source.clone(),
        build: build.value_str().to_owned(),
        build_source: build.source_str().to_owned(),
        steam_buildid: steam_buildid.clone(),
    };
    let nmsrs = inspection
        .as_ref()
        .map_or_else(NmsRsReport::default, |i| i.nmsrs.clone());
    let conflicts = inspection.as_ref().map_or_else(
        || ConflictsReport {
            winhttp_dll: false,
            asi_loader: false,
        },
        |i| i.conflicts.clone(),
    );

    let saves_dir = saves_dir(env);
    let local = LocalConfig {
        schema: 1,
        generated_at: generated_at.clone(),
        game_dir: game_dir.unwrap_or_default(),
        game_dir_source: dir_source,
        saves_dir: saves_dir.to_string_lossy().into_owned(),
        game_build: game_report.build.clone(),
        game_build_source: game_report.build_source.clone(),
        steam_buildid: steam_buildid.unwrap_or_default(),
        steam_dir: steam_dir(env),
    };
    let report = DoctorReport {
        schema: 1,
        generated_at,
        overall,
        tools: tools_report,
        game: game_report,
        nmsrs,
        conflicts,
        nmspy: nmspy_report,
        warnings,
        failures,
    };
    DoctorOutputs { report, local }
}

/// Splits a resolved game location into the local-config fields.
fn game_location_fields(
    location: Option<steam::GameLocation>,
) -> (Option<String>, String, Option<String>) {
    location.map_or_else(
        || (None, GAME_DIR_SOURCE_UNKNOWN.to_owned(), None),
        |loc| {
            (
                Some(loc.dir.to_string_lossy().into_owned()),
                loc.source.to_owned(),
                loc.steam_buildid,
            )
        },
    )
}

fn saves_dir(env: &DoctorEnv) -> PathBuf {
    if let Some(appdata) = &env.appdata {
        return appdata.join("HelloGames").join("NMS");
    }
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map_or_else(PathBuf::new, |p| {
            p.join("AppData")
                .join("Roaming")
                .join("HelloGames")
                .join("NMS")
        })
}

/// Steam installation directory discovered from the registry; empty when
/// Steam was not found.
fn steam_dir(env: &DoctorEnv) -> String {
    env.steam_path
        .as_ref()
        .map_or_else(String::new, |path| path.to_string_lossy().into_owned())
}

/// Finds the repository root by walking up from `start`.
#[must_use]
pub fn find_repo_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| dir.join("Cargo.toml").is_file() && dir.join("tools/tools.toml").is_file())
        .map(Path::to_path_buf)
}

/// Parses a version string for tests and callers that need the doctor's rule.
///
/// # Errors
///
/// Returns the version error for an unparsable string.
pub fn parse_version(value: &str) -> Result<Version, iss_logic::version::VersionError> {
    Version::parse(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_root_is_found_from_a_crate_directory() {
        let root = find_repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("repo root");
        assert!(root.join("tools/tools.toml").is_file());
        assert!(find_repo_root(Path::new("C:\\definitely-not-the-repo")).is_none());
    }

    #[test]
    fn env_path_ignores_empty_values() {
        assert!(env_path("ISS_TEST_VARIABLE_THAT_DOES_NOT_EXIST").is_none());
    }

    #[test]
    fn parse_version_exposes_the_version_rule() {
        assert_eq!(
            parse_version("186923.0").expect("parses"),
            parse_version("186923").expect("parses")
        );
        assert!(parse_version("unknown").is_err());
    }
}
