//! Data model and renderers for the doctor's text, JSON, and TOML outputs.
//!
//! The JSON and TOML shapes match the design's `.iss/doctor.json` and
//! `.iss/local.toml` schemas. All timestamps are UTC ISO-8601 (`...Z`).

use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use iss_logic::version::Status;
use serde::{Deserialize, Serialize};

/// `ok`, `warn`, or `fail`, used for individual checks and the overall result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
}

impl CheckStatus {
    /// The lower-case label used in the JSON and TOML files.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }

    /// Maps the pure [`iss_logic::version::Status`] classification.
    #[must_use]
    pub const fn from_status(status: Status) -> Self {
        match status {
            Status::Ok => Self::Ok,
            Status::Warn => Self::Warn,
            Status::Fail => Self::Fail,
        }
    }
}

impl fmt::Display for CheckStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One tool row of `doctor.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolReport {
    pub name: String,
    pub required: bool,
    pub found: Option<String>,
    pub min: String,
    pub status: CheckStatus,
}

/// The `game` object of `doctor.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameReport {
    pub dir: Option<String>,
    pub dir_source: String,
    pub build: String,
    pub build_source: String,
    pub steam_buildid: Option<String>,
}

/// The `nmsrs` object of `doctor.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NmsRsReport {
    pub installed: bool,
    pub loader_file: Option<String>,
    pub version: Option<String>,
}

/// The `conflicts` object of `doctor.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictsReport {
    pub winhttp_dll: bool,
    pub asi_loader: bool,
}

/// The `nmspy` object of `doctor.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NmSpyReport {
    pub installed: Option<String>,
    pub matches_build: bool,
    pub status: CheckStatus,
}

/// The complete `.iss/doctor.json` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub schema: u32,
    pub generated_at: String,
    pub overall: CheckStatus,
    pub tools: Vec<ToolReport>,
    pub game: GameReport,
    pub nmsrs: NmsRsReport,
    pub conflicts: ConflictsReport,
    pub nmspy: NmSpyReport,
    pub warnings: Vec<String>,
    pub failures: Vec<String>,
}

/// The complete `.iss/local.toml` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalConfig {
    pub schema: u32,
    pub generated_at: String,
    pub game_dir: String,
    pub game_dir_source: String,
    pub saves_dir: String,
    pub game_build: String,
    pub game_build_source: String,
    pub steam_buildid: String,
    /// Steam installation directory discovered from the registry; empty when
    /// Steam was not found.
    pub steam_dir: String,
}

/// The report plus the local configuration produced by one doctor run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorOutputs {
    pub report: DoctorReport,
    pub local: LocalConfig,
}

/// Formats a Unix timestamp as `YYYY-MM-DDTHH:MM:SSZ` (UTC, proleptic Gregorian).
#[must_use]
pub fn format_unix_utc(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The current UTC time in the report's timestamp format.
#[must_use]
pub fn utc_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    format_unix_utc(seconds)
}

/// Days-since-epoch to `(year, month, day)`; Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (year + i64::from(month <= 2), month, day)
}

/// Renders the human-readable report.
#[must_use]
pub fn render_text(report: &DoctorReport, local: &LocalConfig) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "ISS environment doctor");
    let _ = writeln!(out, "generated: {}", report.generated_at);
    let _ = writeln!(out, "overall: {}", report.overall);
    let _ = writeln!(out);

    let _ = writeln!(out, "tools:");
    let _ = writeln!(out, "  {:<14} {:<6} {:<16} min", "name", "status", "found");
    for tool in &report.tools {
        let found = tool.found.as_deref().unwrap_or("-");
        let _ = writeln!(
            out,
            "  {:<14} {:<6} {found:<16} {}",
            tool.name, tool.status, tool.min
        );
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "game:");
    match &report.game.dir {
        Some(dir) => {
            let _ = writeln!(out, "  dir: {dir} ({})", report.game.dir_source);
        }
        None => {
            let _ = writeln!(out, "  dir: not found ({})", report.game.dir_source);
        }
    }
    let _ = writeln!(
        out,
        "  build: {} ({})",
        report.game.build, report.game.build_source
    );
    if let Some(buildid) = &report.game.steam_buildid {
        let _ = writeln!(out, "  steam buildid: {buildid} (diagnostic only)");
    }
    let _ = writeln!(out, "  saves: {}", local.saves_dir);
    let _ = writeln!(out);

    let _ = writeln!(out, "NMS.rs:");
    let _ = writeln!(out, "  installed: {}", report.nmsrs.installed);
    if let Some(loader) = &report.nmsrs.loader_file {
        let _ = writeln!(out, "  loader: {loader}");
    }
    if let Some(version) = &report.nmsrs.version {
        let _ = writeln!(out, "  version: {version}");
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "conflicts:");
    let _ = writeln!(out, "  winhttp.dll: {}", report.conflicts.winhttp_dll);
    let _ = writeln!(out, "  ASI loader: {}", report.conflicts.asi_loader);
    let _ = writeln!(out);

    let _ = writeln!(out, "nmspy:");
    let _ = writeln!(
        out,
        "  installed: {}",
        report.nmspy.installed.as_deref().unwrap_or("-")
    );
    let _ = writeln!(out, "  matches build: {}", report.nmspy.matches_build);
    let _ = writeln!(out, "  status: {}", report.nmspy.status);
    let _ = writeln!(out);

    let _ = writeln!(out, "warnings:");
    if report.warnings.is_empty() {
        let _ = writeln!(out, "  (none)");
    } else {
        for warning in &report.warnings {
            let _ = writeln!(out, "  - {warning}");
        }
    }
    let _ = writeln!(out, "failures:");
    if report.failures.is_empty() {
        let _ = writeln!(out, "  (none)");
    } else {
        for failure in &report.failures {
            let _ = writeln!(out, "  - {failure}");
        }
    }
    out
}

/// Serializes the report as pretty JSON with a trailing newline.
///
/// # Errors
///
/// Returns the `serde_json` error if serialization fails.
pub fn render_json(report: &DoctorReport) -> Result<String, serde_json::Error> {
    let mut text = serde_json::to_string_pretty(report)?;
    text.push('\n');
    Ok(text)
}

/// Serializes the local configuration as TOML with basic (double-quoted) strings.
///
/// The design's `local.toml` schema shows ordinary quoted strings. The `toml`
/// crate's default serializer would use multi-line literal strings for Windows
/// paths, which is valid TOML but awkward for the simple readers in the
/// PowerShell scripts, so the document is rendered explicitly.
#[must_use]
pub fn render_local(local: &LocalConfig) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "schema = {}", local.schema);
    let _ = writeln!(out, "generated_at = {}", toml_string(&local.generated_at));
    let _ = writeln!(out, "game_dir = {}", toml_string(&local.game_dir));
    let _ = writeln!(
        out,
        "game_dir_source = {}",
        toml_string(&local.game_dir_source)
    );
    let _ = writeln!(out, "saves_dir = {}", toml_string(&local.saves_dir));
    let _ = writeln!(out, "game_build = {}", toml_string(&local.game_build));
    let _ = writeln!(
        out,
        "game_build_source = {}",
        toml_string(&local.game_build_source)
    );
    let _ = writeln!(out, "steam_buildid = {}", toml_string(&local.steam_buildid));
    let _ = writeln!(out, "steam_dir = {}", toml_string(&local.steam_dir));
    out
}

/// A TOML basic string with the escapes TOML requires.
fn toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Writes both output files, creating their parent directories.
///
/// # Errors
///
/// Returns a message naming the path that could not be written.
pub fn write_outputs(
    outputs: &DoctorOutputs,
    json_path: &Path,
    local_path: &Path,
) -> Result<(), String> {
    let json = render_json(&outputs.report).map_err(|e| format!("cannot serialize report: {e}"))?;
    let toml = render_local(&outputs.local);
    write_file(json_path, &json)?;
    write_file(local_path, &toml)?;
    Ok(())
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Reads a file written by the doctor back for tests and diagnostics.
///
/// # Errors
///
/// Returns the underlying I/O error.
pub fn read_file(path: &Path) -> io::Result<String> {
    fs::read_to_string(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_timestamps() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        // 2026-11-28T12:00:00Z
        assert_eq!(format_unix_utc(1_795_867_200), "2026-11-28T12:00:00Z");
        assert_eq!(format_unix_utc(-1), "1969-12-31T23:59:59Z");
    }

    fn sample() -> DoctorOutputs {
        let report = DoctorReport {
            schema: 1,
            generated_at: "2026-11-28T12:00:00Z".to_owned(),
            overall: CheckStatus::Warn,
            tools: vec![ToolReport {
                name: "rust".to_owned(),
                required: true,
                found: Some("1.100.1".to_owned()),
                min: "1.100.1".to_owned(),
                status: CheckStatus::Ok,
            }],
            game: GameReport {
                dir: Some(r"D:\Steam\steamapps\common\No Man's Sky".to_owned()),
                dir_source: "steam-libraryfolders".to_owned(),
                build: "186923".to_owned(),
                build_source: "marker+resource".to_owned(),
                steam_buildid: Some("26924890".to_owned()),
            },
            nmsrs: NmsRsReport {
                installed: true,
                loader_file: Some("xinput9_1_0.dll".to_owned()),
                version: Some("4.0.9".to_owned()),
            },
            conflicts: ConflictsReport {
                winhttp_dll: false,
                asi_loader: false,
            },
            nmspy: NmSpyReport {
                installed: Some("186923.0".to_owned()),
                matches_build: true,
                status: CheckStatus::Ok,
            },
            warnings: vec!["example warning".to_owned()],
            failures: Vec::new(),
        };
        let local = LocalConfig {
            schema: 1,
            generated_at: report.generated_at.clone(),
            game_dir: r"D:\Steam\steamapps\common\No Man's Sky".to_owned(),
            game_dir_source: "steam-libraryfolders".to_owned(),
            saves_dir: r"C:\Users\theon\AppData\Roaming\HelloGames\NMS".to_owned(),
            game_build: "186923".to_owned(),
            game_build_source: "marker+resource".to_owned(),
            steam_buildid: "26924890".to_owned(),
            steam_dir: r"D:\Steam".to_owned(),
        };
        DoctorOutputs { report, local }
    }

    #[test]
    fn json_has_the_design_keys_and_values() {
        let json = render_json(&sample().report).expect("serializes");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(value["schema"], 1);
        assert_eq!(value["overall"], "warn");
        assert_eq!(value["tools"][0]["name"], "rust");
        assert_eq!(value["tools"][0]["found"], "1.100.1");
        assert_eq!(value["game"]["build"], "186923");
        assert_eq!(value["game"]["build_source"], "marker+resource");
        assert_eq!(value["nmsrs"]["loader_file"], "xinput9_1_0.dll");
        assert_eq!(value["conflicts"]["winhttp_dll"], false);
        assert_eq!(value["nmspy"]["matches_build"], true);
        assert!(json.ends_with('\n'));
    }

    #[test]
    fn toml_round_trips_and_uses_design_keys() {
        let outputs = sample();
        let text = render_local(&outputs.local);
        assert!(text.contains("game_dir = \"D:\\\\Steam\\\\steamapps\\\\common\\\\No Man's Sky\""));
        assert!(text.contains("game_build_source = \"marker+resource\""));
        let parsed: LocalConfig = toml::from_str(&text).expect("valid TOML");
        assert_eq!(parsed, outputs.local);
    }

    #[test]
    fn text_report_contains_every_section() {
        let outputs = sample();
        let text = render_text(&outputs.report, &outputs.local);
        for expected in [
            "overall: warn",
            "rust",
            "game:",
            "build: 186923 (marker+resource)",
            "NMS.rs:",
            "xinput9_1_0.dll",
            "winhttp.dll: false",
            "nmspy:",
            "- example warning",
            "failures:\n  (none)",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
    }

    #[test]
    fn write_outputs_creates_parent_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let json = dir.path().join("nested/doctor.json");
        let local = dir.path().join("other/local.toml");
        let outputs = sample();
        write_outputs(&outputs, &json, &local).expect("writes");
        assert_eq!(
            read_file(&json).expect("read"),
            render_json(&outputs.report).expect("json")
        );
        assert_eq!(
            read_file(&local).expect("read"),
            render_local(&outputs.local)
        );
    }
}
