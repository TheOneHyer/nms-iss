//! `tools/tools.toml` parsing, tool checks, and the injectable [`ToolProbe`].
//!
//! The real probe shells out with argument arrays only (never a command string)
//! and follows the detection commands of `tools/install-devtools.ps1`: rustup,
//! rustc, vswhere, git, gh, the Python launcher, pwsh, the Pester module, and
//! cargo-deny. JDK comes from `java -version`, Ghidra from its
//! `application.properties`, and x64dbg from the installer's version marker.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use iss_logic::version::{Version, classify};
use serde::Deserialize;

use super::fsread;
use super::process::{self, Captured, RunError};
use super::report::{CheckStatus, ToolReport};

/// How long any one tool probe may run.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

const MSVC_HOST: &str = "x86_64-pc-windows-msvc";
const VSWHERE_REQUIRES: &str = "Microsoft.VisualStudio.Component.VC.Tools.x86.x64";
const PESTER_QUERY: &str =
    "Get-Module -ListAvailable -Name Pester | ForEach-Object { $_.Version.ToString() }";
const PYTHON_EXE_QUERY: &str = "import sys; print(sys.executable)";

/// Name of the x64dbg version marker written by the installer (task 21.1).
///
/// `version.txt` is also accepted so a hand-made install keeps working.
pub const X64DBG_VERSION_MARKER: &str = "iss-version.txt";
const X64DBG_VERSION_FALLBACK: &str = "version.txt";

/// One `[tool.<name>]` entry of `tools/tools.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: String,
    pub purpose: String,
    pub min: String,
    pub min_version: Version,
    pub recorded: String,
    pub source: String,
    pub first_spec: String,
}

/// The parsed tools inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInventory {
    pub tools: Vec<ToolSpec>,
    pub nmspy_default: String,
    pub pymhf: String,
}

#[derive(Debug, Deserialize)]
struct InventoryFile {
    #[serde(default)]
    tool: BTreeMap<String, ToolEntry>,
    #[serde(default)]
    python_probe: PythonProbeEntry,
}

#[derive(Debug, Deserialize)]
struct ToolEntry {
    #[serde(default)]
    purpose: String,
    min: String,
    #[serde(default)]
    recorded: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    first_spec: String,
}

#[derive(Debug, Default, Deserialize)]
struct PythonProbeEntry {
    #[serde(default)]
    nmspy_default: String,
    #[serde(default)]
    pymhf: String,
}

impl ToolInventory {
    /// Reads and validates `tools/tools.toml`.
    ///
    /// # Errors
    ///
    /// Returns a message naming the file or the tool whose `min` is unparsable.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text =
            fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let file: InventoryFile =
            toml::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
        let mut tools = Vec::with_capacity(file.tool.len());
        for (name, entry) in file.tool {
            let min_version = Version::parse(&entry.min)
                .map_err(|e| format!("tool `{name}` has invalid min {:?}: {e}", entry.min))?;
            tools.push(ToolSpec {
                name,
                purpose: entry.purpose,
                min: entry.min,
                min_version,
                recorded: entry.recorded,
                source: entry.source,
                first_spec: entry.first_spec,
            });
        }
        Ok(Self {
            tools,
            nmspy_default: file.python_probe.nmspy_default,
            pymhf: file.python_probe.pymhf,
        })
    }
}

/// What a probe found for one tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolDetection {
    /// The detected version string, or `None` when the tool is absent or unusable.
    pub version: Option<String>,
    /// Extra detail for the text report and failure messages.
    pub note: Option<String>,
}

impl ToolDetection {
    #[must_use]
    pub fn found(version: impl Into<String>) -> Self {
        Self {
            version: Some(version.into()),
            note: None,
        }
    }

    #[must_use]
    pub fn missing() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn unusable(note: impl Into<String>) -> Self {
        Self {
            version: None,
            note: Some(note.into()),
        }
    }
}

/// Source of tool detection results.
///
/// Production uses [`RealToolProbe`]; tests inject a fixed implementation so
/// exit-code and reporting behavior can be exercised without the real tools.
pub trait ToolProbe {
    fn detect(&self, tool: &ToolSpec) -> ToolDetection;
}

/// Runs the real tool detection commands.
#[derive(Debug, Clone)]
pub struct RealToolProbe {
    repo_root: PathBuf,
}

impl RealToolProbe {
    #[must_use]
    pub fn new(repo_root: &Path) -> Self {
        Self {
            repo_root: repo_root.to_path_buf(),
        }
    }
}

impl ToolProbe for RealToolProbe {
    fn detect(&self, tool: &ToolSpec) -> ToolDetection {
        let root = &self.repo_root;
        match tool.name.as_str() {
            "rustup" => simple(rustup_path(), &["--version"], root),
            "rust" => detect_rust(root),
            "vs_buildtools" => detect_vs_buildtools(root),
            "git" => simple(git_path(), &["--version"], root),
            "gh" => simple(gh_path(), &["--version"], root),
            "python" => detect_python(root),
            "pwsh" => simple(pwsh_path(), &["--version"], root),
            "pester" => detect_pester(root),
            "cargo_deny" => detect_cargo_deny(root),
            "jdk" => detect_jdk(root),
            "ghidra" => detect_ghidra(),
            "x64dbg" => detect_x64dbg(),
            other => ToolDetection::unusable(format!("no doctor probe for `{other}`")),
        }
    }
}

/// Classifies every inventory tool and builds the failure/warning messages.
#[must_use]
pub fn check_tools(
    inventory: &ToolInventory,
    probe: &dyn ToolProbe,
) -> (Vec<ToolReport>, Vec<String>, Vec<String>) {
    let mut reports = Vec::with_capacity(inventory.tools.len());
    let mut warnings = Vec::new();
    let mut failures = Vec::new();
    for spec in &inventory.tools {
        let detection = probe.detect(spec);
        let parsed_found = detection.version.as_deref().map(Version::parse).transpose();
        let status = match (&detection.version, parsed_found) {
            (None, _) | (Some(_), Err(_)) => CheckStatus::Fail,
            (Some(_), Ok(found)) => {
                CheckStatus::from_status(classify(&spec.name, found.as_ref(), &spec.min_version))
            }
        };
        match status {
            CheckStatus::Ok => {}
            CheckStatus::Warn => warnings.push(format!(
                "tool `{}` reports version {} (minimum {})",
                spec.name,
                detection.version.as_deref().unwrap_or("unknown"),
                spec.min
            )),
            CheckStatus::Fail => failures.push(failure_message(spec, &detection)),
        }
        reports.push(ToolReport {
            name: spec.name.clone(),
            required: true,
            found: detection.version,
            min: spec.min.clone(),
            status,
        });
    }
    (reports, warnings, failures)
}

fn failure_message(spec: &ToolSpec, detection: &ToolDetection) -> String {
    match (&detection.version, &detection.note) {
        (Some(found), _) if Version::parse(found).is_err() => format!(
            "required tool `{}` reports an unparsable version `{found}` (minimum {})",
            spec.name, spec.min
        ),
        (Some(found), _) => format!(
            "required tool `{}` is below minimum: found {found}, need >= {}",
            spec.name, spec.min
        ),
        (None, Some(note)) => format!("required tool `{}`: {note}", spec.name),
        (None, None) => format!(
            "required tool `{}` is missing (minimum {})",
            spec.name, spec.min
        ),
    }
}

fn simple(program: Option<PathBuf>, args: &[&str], cwd: &Path) -> ToolDetection {
    let Some(program) = program else {
        return ToolDetection::missing();
    };
    match run(&program, args, cwd) {
        Ok(captured) if captured.success() => {
            version_from_output(&captured.stdout, &captured.stderr).map_or_else(
                || ToolDetection::unusable("version output not recognized"),
                ToolDetection::found,
            )
        }
        Ok(captured) => ToolDetection::unusable(format!(
            "{} exited with code {:?}",
            program.display(),
            captured.code
        )),
        Err(error) => ToolDetection::unusable(format!("{}: {error}", program.display())),
    }
}

fn detect_rust(root: &Path) -> ToolDetection {
    let Some(rustc) = rustc_path() else {
        return ToolDetection::missing();
    };
    match run(&rustc, &["-vV"], root) {
        Ok(captured) if captured.success() => {
            let release = line_value(&captured.stdout, "release:");
            let host = line_value(&captured.stdout, "host:");
            match (release, host) {
                (Some(version), Some(host)) if host == MSVC_HOST => ToolDetection::found(version),
                (Some(version), host) => ToolDetection::unusable(format!(
                    "rustc {version} host is {}, expected {MSVC_HOST}",
                    host.as_deref().unwrap_or("unknown")
                )),
                (None, _) => ToolDetection::unusable("rustc -vV reported no release"),
            }
        }
        Ok(captured) => {
            ToolDetection::unusable(format!("rustc -vV exited with code {:?}", captured.code))
        }
        Err(error) => ToolDetection::unusable(format!("rustc: {error}")),
    }
}

fn detect_vs_buildtools(root: &Path) -> ToolDetection {
    let Some(vswhere) = vswhere_path() else {
        return ToolDetection::missing();
    };
    let args = [
        "-products",
        "*",
        "-requires",
        VSWHERE_REQUIRES,
        "-latest",
        "-format",
        "json",
        "-utf8",
    ];
    match run(&vswhere, &args, root) {
        Ok(captured) if captured.success() => {
            let instances: Result<Vec<serde_json::Value>, _> =
                serde_json::from_str(&captured.stdout);
            match instances {
                Ok(instances) => instances
                    .first()
                    .and_then(|v| v.get("installationVersion"))
                    .and_then(serde_json::Value::as_str)
                    .map_or_else(
                        || ToolDetection::unusable("vswhere found no MSVC instance"),
                        ToolDetection::found,
                    ),
                Err(e) => ToolDetection::unusable(format!("vswhere output is not JSON: {e}")),
            }
        }
        Ok(captured) => {
            ToolDetection::unusable(format!("vswhere exited with code {:?}", captured.code))
        }
        Err(error) => ToolDetection::unusable(format!("vswhere: {error}")),
    }
}

fn detect_python(root: &Path) -> ToolDetection {
    let Some(launcher) = py_launcher_path() else {
        return ToolDetection::missing();
    };
    let version = match run(&launcher, &["-3.13", "--version"], root) {
        Ok(captured) if captured.success() => {
            version_from_output(&captured.stdout, &captured.stderr)
        }
        Ok(captured) => {
            return ToolDetection::unusable(format!(
                "py -3.13 --version exited with code {:?}",
                captured.code
            ));
        }
        Err(error) => return ToolDetection::unusable(format!("py: {error}")),
    };
    let Some(version) = version else {
        return ToolDetection::unusable("Python 3.13 version output not recognized");
    };
    let executable = match run(&launcher, &["-3.13", "-c", PYTHON_EXE_QUERY], root) {
        Ok(captured) if captured.success() => captured.stdout.trim().to_owned(),
        Ok(captured) => {
            return ToolDetection::unusable(format!(
                "py -3.13 -c sys.executable exited with code {:?}",
                captured.code
            ));
        }
        Err(error) => return ToolDetection::unusable(format!("py: {error}")),
    };
    let lower = executable.to_ascii_lowercase();
    if lower.contains("\\windowsapps\\") {
        return ToolDetection::unusable(format!(
            "resolves to the Microsoft Store build ({executable}); python.org build required"
        ));
    }
    if lower.contains("\\uv\\python\\") {
        return ToolDetection::unusable(format!(
            "resolves to a uv-managed build ({executable}); python.org build required"
        ));
    }
    ToolDetection::found(version)
}

fn detect_pester(root: &Path) -> ToolDetection {
    let Some(pwsh) = pwsh_path() else {
        return ToolDetection::missing();
    };
    let args = [
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        PESTER_QUERY,
    ];
    match run(&pwsh, &args, root) {
        Ok(captured) if captured.success() => {
            let mut versions: Vec<(&str, Version)> = captured
                .stdout
                .lines()
                .filter_map(|line| {
                    let raw = line.trim();
                    Version::parse(raw).ok().map(|version| (raw, version))
                })
                .collect();
            versions.sort_by(|a, b| a.1.cmp(&b.1));
            versions
                .last()
                .map_or_else(ToolDetection::missing, |(raw, _)| {
                    ToolDetection::found(*raw)
                })
        }
        Ok(captured) => {
            ToolDetection::unusable(format!("Pester query exited with code {:?}", captured.code))
        }
        Err(error) => ToolDetection::unusable(format!("pwsh: {error}")),
    }
}

fn detect_cargo_deny(root: &Path) -> ToolDetection {
    let Some(cargo) = cargo_path() else {
        return ToolDetection::missing();
    };
    match run(&cargo, &["deny", "--version"], root) {
        Ok(captured) if captured.success() => {
            version_from_output(&captured.stdout, &captured.stderr).map_or_else(
                || ToolDetection::unusable("cargo deny --version output not recognized"),
                ToolDetection::found,
            )
        }
        Ok(_) => ToolDetection::unusable("cargo-deny is not installed"),
        Err(error) => ToolDetection::unusable(format!("cargo: {error}")),
    }
}

fn detect_jdk(root: &Path) -> ToolDetection {
    let Some(java) = java_path() else {
        return ToolDetection::missing();
    };
    match run(&java, &["-version"], root) {
        Ok(captured) if captured.success() => {
            version_from_output(&captured.stdout, &captured.stderr).map_or_else(
                || ToolDetection::unusable("java -version output not recognized"),
                ToolDetection::found,
            )
        }
        Ok(captured) => ToolDetection::unusable(format!(
            "java -version exited with code {:?}",
            captured.code
        )),
        Err(error) => ToolDetection::unusable(format!("java: {error}")),
    }
}

fn detect_ghidra() -> ToolDetection {
    let Some(properties) = ghidra_properties_path() else {
        return ToolDetection::missing();
    };
    match fsread::read_text(&properties) {
        Ok(text) => property_value(&text, "application.version").map_or_else(
            || {
                ToolDetection::unusable(format!(
                    "{} has no application.version",
                    properties.display()
                ))
            },
            ToolDetection::found,
        ),
        Err(e) => ToolDetection::unusable(format!("{}: {e}", properties.display())),
    }
}

fn detect_x64dbg() -> ToolDetection {
    let Some(root) = local_app_data().map(|p| p.join("ISS-DevTools").join("x64dbg")) else {
        return ToolDetection::missing();
    };
    for name in [X64DBG_VERSION_MARKER, X64DBG_VERSION_FALLBACK] {
        let path = root.join(name);
        if let Ok(text) = fsread::read_text(&path)
            && let Some(version) = text.lines().map(str::trim).find(|l| !l.is_empty())
        {
            return ToolDetection::found(version.to_owned());
        }
    }
    ToolDetection::missing()
}

fn run(program: &Path, args: &[&str], cwd: &Path) -> Result<Captured, RunError> {
    process::run_in(program, args, PROBE_TIMEOUT, Some(cwd))
}

/// Returns the first whitespace-delimited token that parses as a version.
fn first_version(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|token| {
        let token = token
            .trim_matches(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')));
        if token.is_empty() || !token.bytes().any(|b| b.is_ascii_digit()) {
            return None;
        }
        Version::parse(token).ok()?;
        Some(token.to_owned())
    })
}

fn version_from_output(stdout: &str, stderr: &str) -> Option<String> {
    first_version(stdout).or_else(|| first_version(stderr))
}

fn line_value(text: &str, prefix: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn property_value(text: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    line_value(text, &prefix)
}

fn path_dirs() -> Vec<PathBuf> {
    env::var_os("PATH").map_or_else(Vec::new, |path| env::split_paths(&path).collect())
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    const EXTENSIONS: [&str; 4] = ["", ".exe", ".cmd", ".bat"];
    for dir in path_dirs() {
        for name in names {
            for ext in EXTENSIONS {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn existing(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

fn userprofile() -> Option<PathBuf> {
    env::var_os("USERPROFILE").map(PathBuf::from)
}

fn program_files() -> PathBuf {
    env::var_os("ProgramFiles").map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from)
}

fn program_files_x86() -> PathBuf {
    env::var_os("ProgramFiles(x86)")
        .map_or_else(|| PathBuf::from(r"C:\Program Files (x86)"), PathBuf::from)
}

fn local_app_data() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| userprofile().map(|p| p.join("AppData").join("Local")))
}

fn rustup_path() -> Option<PathBuf> {
    find_on_path(&["rustup"]).or_else(|| {
        userprofile().and_then(|p| existing(p.join(".cargo").join("bin").join("rustup.exe")))
    })
}

fn rustc_path() -> Option<PathBuf> {
    find_on_path(&["rustc"]).or_else(|| {
        userprofile().and_then(|p| existing(p.join(".cargo").join("bin").join("rustc.exe")))
    })
}

fn cargo_path() -> Option<PathBuf> {
    find_on_path(&["cargo"]).or_else(|| {
        userprofile().and_then(|p| existing(p.join(".cargo").join("bin").join("cargo.exe")))
    })
}

fn git_path() -> Option<PathBuf> {
    find_on_path(&["git.exe", "git"])
        .or_else(|| existing(program_files().join("Git").join("cmd").join("git.exe")))
        .or_else(|| existing(program_files().join("Git").join("bin").join("git.exe")))
}

fn gh_path() -> Option<PathBuf> {
    find_on_path(&["gh.exe", "gh"])
        .or_else(|| existing(program_files().join("GitHub CLI").join("gh.exe")))
}

fn pwsh_path() -> Option<PathBuf> {
    existing(
        program_files()
            .join("PowerShell")
            .join("7")
            .join("pwsh.exe"),
    )
    .or_else(|| find_on_path(&["pwsh.exe", "pwsh"]))
}

fn py_launcher_path() -> Option<PathBuf> {
    find_on_path(&["py.exe", "py"])
        .or_else(|| {
            env::var_os("WINDIR")
                .map(PathBuf::from)
                .and_then(|p| existing(p.join("py.exe")))
        })
        .or_else(|| {
            local_app_data().and_then(|p| {
                existing(
                    p.join("Programs")
                        .join("Python")
                        .join("Launcher")
                        .join("py.exe"),
                )
            })
        })
}

fn vswhere_path() -> Option<PathBuf> {
    find_on_path(&["vswhere.exe", "vswhere"]).or_else(|| {
        existing(
            program_files_x86()
                .join("Microsoft Visual Studio")
                .join("Installer")
                .join("vswhere.exe"),
        )
    })
}

fn java_path() -> Option<PathBuf> {
    if let Some(home) = env::var_os("JAVA_HOME") {
        let candidate = PathBuf::from(home).join("bin").join("java.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(java) = find_on_path(&["java.exe", "java"]) {
        return Some(java);
    }
    for root in [
        program_files().join("Eclipse Adoptium"),
        program_files().join("Java"),
    ] {
        if let Some(java) = first_child_with(&root, &PathBuf::from("bin").join("java.exe")) {
            return Some(java);
        }
    }
    None
}

fn first_child_with(root: &Path, relative: &Path) -> Option<PathBuf> {
    let mut hits: Vec<PathBuf> = fs::read_dir(root)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(relative))
        .filter(|path| path.is_file())
        .collect();
    hits.sort();
    hits.pop()
}

fn ghidra_properties_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("GHIDRA_INSTALL_DIR")
        && let Some(found) = find_file_recursive(Path::new(&dir), "application.properties", 5)
    {
        return Some(found);
    }
    let root = local_app_data()?.join("ISS-DevTools").join("ghidra");
    find_file_recursive(&root, "application.properties", 5)
}

fn find_file_recursive(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    let mut dirs = Vec::new();
    for entry in fs::read_dir(root).ok()?.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_file() && path.file_name() == Some(OsStr::new(name)) {
            return Some(path);
        }
        if path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();
    dirs.into_iter()
        .find_map(|dir| find_file_recursive(&dir, name, depth - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iss_logic::version::Status;

    fn spec(name: &str, min: &str) -> ToolSpec {
        ToolSpec {
            name: name.to_owned(),
            purpose: String::new(),
            min: min.to_owned(),
            min_version: Version::parse(min).expect("min parses"),
            recorded: String::new(),
            source: String::new(),
            first_spec: String::new(),
        }
    }

    #[test]
    fn extracts_versions_from_real_output_shapes() {
        assert_eq!(
            first_version("rustup 1.29.3 (abc 2026-01-01)").as_deref(),
            Some("1.29.3")
        );
        assert_eq!(
            first_version("git version 2.53.0.windows.2").as_deref(),
            Some("2.53.0.windows.2")
        );
        assert_eq!(
            first_version("gh version 2.97.0 (2026-01-01)").as_deref(),
            Some("2.97.0")
        );
        assert_eq!(
            first_version("PowerShell 7.6.10").as_deref(),
            Some("7.6.10")
        );
        assert_eq!(first_version("Python 3.13.17").as_deref(), Some("3.13.17"));
        assert_eq!(
            first_version("cargo-deny 0.22.2").as_deref(),
            Some("0.22.2")
        );
        assert_eq!(
            first_version("openjdk version \"25.0.5\" 2025-10-21").as_deref(),
            Some("25.0.5")
        );
        assert_eq!(first_version("no numbers here"), None);
    }

    #[test]
    fn parses_the_real_inventory() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/tools.toml");
        let inventory = ToolInventory::load(&path).expect("inventory loads");
        assert_eq!(inventory.nmspy_default, "187080.0");
        assert_eq!(inventory.pymhf, "0.2.5");
        for name in [
            "rustup",
            "rust",
            "vs_buildtools",
            "git",
            "gh",
            "python",
            "pwsh",
            "pester",
            "cargo_deny",
            "jdk",
            "ghidra",
            "x64dbg",
        ] {
            assert!(
                inventory.tools.iter().any(|t| t.name == name),
                "missing {name}"
            );
        }
        let rust = inventory
            .tools
            .iter()
            .find(|t| t.name == "rust")
            .expect("rust entry");
        assert_eq!(rust.min_version, Version::parse("1.100.1").expect("parses"));
    }

    struct FakeProbe;

    impl ToolProbe for FakeProbe {
        fn detect(&self, tool: &ToolSpec) -> ToolDetection {
            match tool.name.as_str() {
                "jdk" => ToolDetection::missing(),
                "x64dbg" => ToolDetection::found("2026-01-01"),
                _ => ToolDetection::found("99.0.0"),
            }
        }
    }

    #[test]
    fn classification_fails_missing_and_old_tools() {
        let inventory = ToolInventory {
            tools: vec![
                spec("rust", "1.100.1"),
                spec("jdk", "25"),
                spec("x64dbg", "2026-05-27"),
            ],
            nmspy_default: String::new(),
            pymhf: String::new(),
        };
        let (reports, warnings, failures) = check_tools(&inventory, &FakeProbe);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(reports[0].status, CheckStatus::Ok);
        assert_eq!(reports[1].status, CheckStatus::Fail);
        assert_eq!(reports[2].status, CheckStatus::Fail);
        assert_eq!(failures.len(), 2);
        assert!(failures[0].contains("jdk"));
        assert!(failures[1].contains("x64dbg"));
        assert!(failures[1].contains("2026-01-01"));
    }

    struct Bad;

    impl ToolProbe for Bad {
        fn detect(&self, _tool: &ToolSpec) -> ToolDetection {
            ToolDetection::found("not-a-version")
        }
    }

    #[test]
    fn unparsable_found_version_fails_without_panicking() {
        let inventory = ToolInventory {
            tools: vec![spec("rust", "1.100.1")],
            nmspy_default: String::new(),
            pymhf: String::new(),
        };
        let (reports, _, failures) = check_tools(&inventory, &Bad);
        assert_eq!(reports[0].status, CheckStatus::Fail);
        assert!(failures[0].contains("unparsable"));
    }

    #[test]
    fn status_mapping_covers_all_variants() {
        assert_eq!(CheckStatus::from_status(Status::Ok), CheckStatus::Ok);
        assert_eq!(CheckStatus::from_status(Status::Warn), CheckStatus::Warn);
        assert_eq!(CheckStatus::from_status(Status::Fail), CheckStatus::Fail);
    }

    #[test]
    fn recursive_find_respects_depth() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("a/b/c");
        fs::create_dir_all(&nested).expect("mkdir");
        fs::write(
            nested.join("application.properties"),
            b"application.version=12.2",
        )
        .expect("write");
        assert!(find_file_recursive(dir.path(), "application.properties", 4).is_some());
        assert!(find_file_recursive(dir.path(), "application.properties", 2).is_none());
        assert!(find_file_recursive(dir.path(), "missing", 5).is_none());
    }
}
