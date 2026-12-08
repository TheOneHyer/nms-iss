//! Write-safety boundary for the Probe session Companion.
//!
//! [`SafetyRoots`] collects the game, saves, and backup locations that must
//! never receive a Companion write. [`SessionPaths`] canonicalizes the
//! configured output root and the attached `Session_Directory`, then mints the
//! authorized path wrappers from [`iss_logic::companion_path`] for every write.
//!
//! Construction and authorization fail closed:
//!
//! - protected roots are only used as normalized text for classification; they
//!   are never opened, enumerated, or canonicalized;
//! - the `Session_Directory` must be the direct child named by the session id
//!   beneath the resolved output root;
//! - an existing destination, or the nearest existing ancestor of a new one,
//!   is canonicalized and must resolve beneath the canonical
//!   `Session_Directory`, so symlink, junction, and reparse-point escapes are
//!   refused; and
//! - the final path must also pass `path_guard::classify` against
//!   [`SafetyRoots`], where `Decision::Ask` is a refusal.
//!
//! Errors name the rejected path, the failed check, and a remediation. There is
//! no less-restrictive fallback path.

use std::env;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use iss_logic::companion_path::{
    self, AuthorizedRunRecord, AuthorizedScreenshot, COMPANION_NAME_PATTERNS, PathCheck, PathError,
    PathPolicy,
};
use iss_logic::path_guard::{self, Decision};

const REMEDIATION_LOCAL_CONFIG: &str = "repair or remove .iss/local.toml so the protected roots can be read; the Companion never writes that file";
const REMEDIATION_OUTPUT_ROOT: &str = "configure the existing probes/output directory created by the Probe_Runner; the Companion does not create or relocate it";
const REMEDIATION_SESSION_DIR: &str = "select the Session_Directory that is the direct child of the configured output root and is named by the session id; do not use a link or an alternate directory";
const REMEDIATION_CONTAINMENT: &str = "keep the write inside the attached Session_Directory; the Companion does not offer an alternate write location";

/// The safety check that rejected a Companion write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyCheck {
    /// `.iss/local.toml` exists but could not be read or parsed.
    LocalConfig,
    /// A path/confinement check from `iss_logic::companion_path`.
    Path(PathCheck),
}

impl SafetyCheck {
    /// Returns a short human-readable name for the failed check.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalConfig => "local-config validation",
            Self::Path(check) => check.as_str(),
        }
    }
}

impl fmt::Display for SafetyCheck {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A refused Companion operation with the failed check and an actionable
/// remediation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyError {
    path: String,
    check: SafetyCheck,
    reason: String,
    remediation: &'static str,
}

impl SafetyError {
    fn new(
        path: impl Into<String>,
        check: SafetyCheck,
        reason: impl Into<String>,
        remediation: &'static str,
    ) -> Self {
        Self {
            path: path.into(),
            check,
            reason: reason.into(),
            remediation,
        }
    }

    fn local_config(path: &Path, reason: impl Into<String>) -> Self {
        Self::new(
            path.display().to_string(),
            SafetyCheck::LocalConfig,
            reason,
            REMEDIATION_LOCAL_CONFIG,
        )
    }

    /// Returns the rejected path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the safety check that failed.
    #[must_use]
    pub const fn check(&self) -> SafetyCheck {
        self.check
    }

    /// Returns why the check failed.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Returns the remediation. There is never an alternate write path.
    #[must_use]
    pub const fn remediation(&self) -> &'static str {
        self.remediation
    }
}

impl fmt::Display for SafetyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {} failed: {}; remediation: {}",
            self.path, self.check, self.reason, self.remediation
        )
    }
}

impl std::error::Error for SafetyError {}

impl From<PathError> for SafetyError {
    fn from(error: PathError) -> Self {
        Self::new(
            error.path().to_string(),
            SafetyCheck::Path(error.check()),
            error.reason().to_string(),
            error.remediation(),
        )
    }
}

/// Protected game, saves, and backup roots for one Companion session.
///
/// The roots are text only. They are never opened, enumerated, or
/// canonicalized; `path_guard::classify` compares normalized path text. The
/// `HelloGames`, `No Man's Sky`, and `NMS-Save-Backups` name patterns apply in
/// addition to the configured roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyRoots {
    roots: Vec<String>,
}

impl SafetyRoots {
    /// Builds roots from explicit values without reading the environment or
    /// the filesystem.
    ///
    /// This is the deterministic constructor for tests and callers that have
    /// already gathered configuration. `metadata_backup_dir` is the selected
    /// `Session_Metadata.backup_dir`; it is recorded as text and never opened.
    #[must_use]
    pub fn from_roots(roots: &[&str], metadata_backup_dir: Option<&str>) -> Self {
        let mut collected = Vec::new();
        for root in roots {
            push_root(&mut collected, root);
        }
        if let Some(backup_dir) = metadata_backup_dir {
            push_root(&mut collected, backup_dir);
        }
        Self { roots: collected }
    }

    /// Loads protected roots for `repo_root`.
    ///
    /// Environment defaults are `%APPDATA%\HelloGames\NMS` and
    /// `%USERPROFILE%\NMS-Save-Backups`. `.iss/local.toml` adds `game_dir` and
    /// `saves_dir` when the file is readable and valid. A missing file is
    /// normal on CI and adds no root. An existing file that cannot be read or
    /// parsed fails closed so the safety decision never silently loses roots.
    ///
    /// `metadata_backup_dir` is the selected `Session_Metadata.backup_dir`; its
    /// directory is never opened.
    pub fn load(repo_root: &Path, metadata_backup_dir: Option<&str>) -> Result<Self, SafetyError> {
        Self::load_with_env(repo_root, metadata_backup_dir, |name| env::var_os(name))
    }

    /// Returns the protected roots as text.
    #[must_use]
    pub fn roots(&self) -> &[String] {
        &self.roots
    }

    /// Returns the path-segment name patterns that are always protected.
    #[must_use]
    pub const fn name_patterns() -> &'static [&'static str; 3] {
        &COMPANION_NAME_PATTERNS
    }

    /// Adds the selected metadata `backup_dir` without opening it.
    pub fn add_metadata_backup_dir(&mut self, backup_dir: &str) {
        push_root(&mut self.roots, backup_dir);
    }

    /// Classifies a path against the configured roots and name patterns.
    ///
    /// `Decision::Ask` means the path is protected and must not be written.
    #[must_use]
    pub fn classify(&self, path: &str) -> Decision {
        let roots: Vec<&str> = self.roots.iter().map(String::as_str).collect();
        path_guard::classify(path, &roots, &COMPANION_NAME_PATTERNS)
    }

    /// Environment-injected form of [`Self::load`] used by unit tests.
    fn load_with_env<F>(
        repo_root: &Path,
        metadata_backup_dir: Option<&str>,
        env_value: F,
    ) -> Result<Self, SafetyError>
    where
        F: Fn(&str) -> Option<OsString>,
    {
        let mut roots = Vec::new();

        let home = env_path(&env_value, "USERPROFILE").or_else(|| env_path(&env_value, "HOME"));
        let app_data = env_path(&env_value, "APPDATA").or_else(|| {
            home.as_ref()
                .map(|home| home.join("AppData").join("Roaming"))
        });
        if let Some(app_data) = app_data {
            push_root(
                &mut roots,
                &app_data.join("HelloGames").join("NMS").to_string_lossy(),
            );
        }
        let user_profile = env_path(&env_value, "USERPROFILE").or_else(|| home.clone());
        if let Some(user_profile) = user_profile {
            push_root(
                &mut roots,
                &user_profile.join("NMS-Save-Backups").to_string_lossy(),
            );
        }

        read_local_config_roots(&repo_root.join(".iss").join("local.toml"), &mut roots)?;
        if let Some(backup_dir) = metadata_backup_dir {
            push_root(&mut roots, backup_dir);
        }

        Ok(Self { roots })
    }
}

/// The canonical output root, `Session_Directory`, and write policy for one
/// attached session.
///
/// The only way to obtain an [`AuthorizedRunRecord`] or
/// [`AuthorizedScreenshot`] is through this type. It performs the filesystem
/// resolution that the pure `PathPolicy` deliberately does not.
#[derive(Debug, Clone)]
pub struct SessionPaths {
    policy: PathPolicy,
    output_root: PathBuf,
    session_dir: PathBuf,
    session_dir_text: String,
    session_id: String,
}

impl SessionPaths {
    /// Canonicalizes the output root and the direct-child `Session_Directory`
    /// named by `session_id`, then builds the write policy.
    ///
    /// Both directories must already exist; the Companion never creates them.
    /// The session directory must resolve to the direct child of the output
    /// root whose name is `session_id`.
    pub fn new(
        output_root: &Path,
        session_id: &str,
        safety_roots: &SafetyRoots,
    ) -> Result<Self, SafetyError> {
        companion_path::validate_session_id(session_id)?;

        path_text(output_root, PathCheck::OutputRoot, REMEDIATION_OUTPUT_ROOT)?;
        let output_root = canonicalize(
            output_root,
            PathCheck::OutputRoot,
            REMEDIATION_OUTPUT_ROOT,
            "the output root",
        )?;
        if !output_root.is_dir() {
            return Err(SafetyError::new(
                output_root.display().to_string(),
                SafetyCheck::Path(PathCheck::OutputRoot),
                "the output root is not a directory",
                REMEDIATION_OUTPUT_ROOT,
            ));
        }
        let canonical_output_text =
            path_text(&output_root, PathCheck::OutputRoot, REMEDIATION_OUTPUT_ROOT)?;

        // Build the direct child from the canonical root rather than accepting
        // a caller-selected directory, then resolve links and verify the name.
        let session_candidate = output_root.join(session_id);
        let session_dir = canonicalize(
            &session_candidate,
            PathCheck::SessionDirectory,
            REMEDIATION_SESSION_DIR,
            "the Session_Directory",
        )?;
        if !session_dir.is_dir() {
            return Err(SafetyError::new(
                session_candidate.display().to_string(),
                SafetyCheck::Path(PathCheck::SessionDirectory),
                "the Session_Directory is not a directory",
                REMEDIATION_SESSION_DIR,
            ));
        }
        let session_dir_text = path_text(
            &session_dir,
            PathCheck::SessionDirectory,
            REMEDIATION_SESSION_DIR,
        )?;
        let resolved_id = session_dir
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                SafetyError::new(
                    session_dir.display().to_string(),
                    SafetyCheck::Path(PathCheck::SessionDirectory),
                    "the resolved Session_Directory name is not valid UTF-8",
                    REMEDIATION_SESSION_DIR,
                )
            })?;
        if !resolved_id.eq_ignore_ascii_case(session_id) {
            return Err(SafetyError::new(
                session_dir.display().to_string(),
                SafetyCheck::Path(PathCheck::SessionDirectory),
                format!(
                    "the resolved Session_Directory name {resolved_id:?} does not match the requested session id {session_id:?}"
                ),
                REMEDIATION_SESSION_DIR,
            ));
        }

        let forbidden: Vec<&str> = safety_roots.roots().iter().map(String::as_str).collect();
        let policy = PathPolicy::new(&canonical_output_text, &session_dir_text, &forbidden)?;
        let session_id = policy.session_id().to_string();

        Ok(Self {
            policy,
            output_root,
            session_dir,
            session_dir_text,
            session_id,
        })
    }

    /// Returns the canonical output root.
    #[must_use]
    pub fn output_root(&self) -> &Path {
        &self.output_root
    }

    /// Returns the canonical `Session_Directory`.
    #[must_use]
    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }

    /// Returns the session id taken from the canonical `Session_Directory`.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Returns the underlying pure path policy.
    #[must_use]
    pub const fn policy(&self) -> &PathPolicy {
        &self.policy
    }

    /// Authorizes a `run-record.json` destination beneath the
    /// `Session_Directory`.
    pub fn authorize_run_record(
        &self,
        destination: &Path,
    ) -> Result<AuthorizedRunRecord, SafetyError> {
        let resolved = self.resolve_destination(destination)?;
        Ok(self.policy.authorize_run_record(&resolved)?)
    }

    /// Authorizes the `run-record.json.tmp` atomic temporary destination.
    ///
    /// The temporary file is a `Run_Record` write and receives the same
    /// confinement and forbidden-root checks.
    pub fn authorize_run_record_temp(
        &self,
        destination: &Path,
    ) -> Result<AuthorizedRunRecord, SafetyError> {
        let resolved = self.resolve_destination(destination)?;
        Ok(self.policy.authorize_run_record(&resolved)?)
    }

    /// Authorizes a recovery-record destination.
    ///
    /// Recovery records preserve damaged evidence and are `Run_Record` writes;
    /// they receive the same checks and never replace the damaged file through
    /// a less restrictive path.
    pub fn authorize_recovery(
        &self,
        destination: &Path,
    ) -> Result<AuthorizedRunRecord, SafetyError> {
        let resolved = self.resolve_destination(destination)?;
        Ok(self.policy.authorize_run_record(&resolved)?)
    }

    /// Authorizes a screenshot-evidence destination beneath the
    /// `Session_Directory`.
    pub fn authorize_screenshot(
        &self,
        destination: &Path,
    ) -> Result<AuthorizedScreenshot, SafetyError> {
        let resolved = self.resolve_destination(destination)?;
        Ok(self.policy.authorize_screenshot(&resolved)?)
    }

    /// Resolves a destination through its existing ancestor and returns the
    /// canonical path the write should use.
    ///
    /// Existing destinations are canonicalized directly. For a new
    /// destination, the nearest existing ancestor is canonicalized and the
    /// remaining components are appended. Both the ancestor and the final path
    /// must stay beneath the canonical `Session_Directory`.
    fn resolve_destination(&self, destination: &Path) -> Result<String, SafetyError> {
        let candidate = if destination.is_absolute() {
            destination.to_path_buf()
        } else {
            self.session_dir.join(destination)
        };

        let (ancestor, tail) = nearest_existing_ancestor(&candidate).map_err(|error| {
            SafetyError::new(
                candidate.display().to_string(),
                SafetyCheck::Path(PathCheck::Containment),
                format!("cannot resolve the nearest existing destination ancestor: {error}"),
                REMEDIATION_CONTAINMENT,
            )
        })?;
        let canonical_ancestor = canonicalize(
            &ancestor,
            PathCheck::Containment,
            REMEDIATION_CONTAINMENT,
            "the nearest existing destination ancestor",
        )?;
        let canonical_ancestor_text = path_text(
            &canonical_ancestor,
            PathCheck::Containment,
            REMEDIATION_CONTAINMENT,
        )?;
        self.require_beneath_session(&canonical_ancestor_text, &candidate)?;

        let resolved = if tail.as_os_str().is_empty() {
            canonical_ancestor
        } else {
            canonical_ancestor.join(tail)
        };
        path_text(&resolved, PathCheck::Containment, REMEDIATION_CONTAINMENT)
    }

    /// Requires a canonical ancestor to be the `Session_Directory` or beneath
    /// it. This is the check that catches a link whose target is outside.
    fn require_beneath_session(
        &self,
        canonical_ancestor: &str,
        candidate: &Path,
    ) -> Result<(), SafetyError> {
        let session_root = [self.session_dir_text.as_str()];
        if path_guard::classify(canonical_ancestor, &session_root, &[]) == Decision::Ask {
            return Ok(());
        }
        Err(SafetyError::new(
            candidate.display().to_string(),
            SafetyCheck::Path(PathCheck::Containment),
            format!(
                "the nearest existing destination ancestor resolves to {canonical_ancestor}, outside the Session_Directory"
            ),
            REMEDIATION_CONTAINMENT,
        ))
    }
}

/// Returns an environment value that is present and non-empty.
fn env_path<F>(env_value: &F, name: &str) -> Option<PathBuf>
where
    F: Fn(&str) -> Option<OsString>,
{
    env_value(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Adds a non-empty root once, preserving its original text.
fn push_root(roots: &mut Vec<String>, root: &str) {
    if root.is_empty() {
        return;
    }
    if !roots.iter().any(|existing| existing == root) {
        roots.push(root.to_string());
    }
}

/// Reads `game_dir` and `saves_dir` from `.iss/local.toml` without opening the
/// directories they name.
fn read_local_config_roots(config_path: &Path, roots: &mut Vec<String>) -> Result<(), SafetyError> {
    let content = match fs::read_to_string(config_path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(SafetyError::local_config(
                config_path,
                format!("cannot read the protected-root configuration: {error}"),
            ));
        }
    };

    let value: toml::Value = toml::from_str(&content).map_err(|error| {
        SafetyError::local_config(
            config_path,
            format!("cannot parse the protected-root configuration: {error}"),
        )
    })?;
    let table = value.as_table().ok_or_else(|| {
        SafetyError::local_config(
            config_path,
            "the protected-root configuration must be a TOML table",
        )
    })?;

    for key in ["game_dir", "saves_dir"] {
        match table.get(key) {
            None => {}
            Some(toml::Value::String(root)) => push_root(roots, root),
            Some(other) => {
                return Err(SafetyError::local_config(
                    config_path,
                    format!("{key} must be a string, found {}", toml_kind(other)),
                ));
            }
        }
    }
    Ok(())
}

/// Names a TOML value kind for local-config errors.
fn toml_kind(value: &toml::Value) -> &'static str {
    match value {
        toml::Value::String(_) => "a string",
        toml::Value::Integer(_) => "an integer",
        toml::Value::Float(_) => "a float",
        toml::Value::Boolean(_) => "a boolean",
        toml::Value::Datetime(_) => "a datetime",
        toml::Value::Array(_) => "an array",
        toml::Value::Table(_) => "a table",
    }
}

/// Canonicalizes `path`, reporting the failed check and remediation.
fn canonicalize(
    path: &Path,
    check: PathCheck,
    remediation: &'static str,
    what: &str,
) -> Result<PathBuf, SafetyError> {
    fs::canonicalize(path).map_err(|error| {
        SafetyError::new(
            path.display().to_string(),
            SafetyCheck::Path(check),
            format!("cannot canonicalize {what}: {error}"),
            remediation,
        )
    })
}

/// Converts a resolved path to the UTF-8 text required by `PathPolicy`.
fn path_text(
    path: &Path,
    check: PathCheck,
    remediation: &'static str,
) -> Result<String, SafetyError> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        SafetyError::new(
            path.display().to_string(),
            SafetyCheck::Path(check),
            "the resolved path is not valid UTF-8",
            remediation,
        )
    })
}

/// Finds the nearest existing ancestor of `path`, including a symlink itself.
///
/// Returns the ancestor and the not-yet-existing tail. `symlink_metadata` is
/// used so a broken or valid link counts as existing; canonicalizing it later
/// fails closed when its target cannot be established.
fn nearest_existing_ancestor(path: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let mut ancestor = path.to_path_buf();
    let mut tail: Vec<OsString> = Vec::new();

    loop {
        match fs::symlink_metadata(&ancestor) {
            Ok(_) => {
                let mut tail_path = PathBuf::new();
                for component in tail.iter().rev() {
                    tail_path.push(component);
                }
                return Ok((ancestor, tail_path));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = ancestor.file_name() else {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "the destination has no existing ancestor",
                    ));
                };
                tail.push(name.to_os_string());
                if !ancestor.pop() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "the destination has no existing ancestor",
                    ));
                }
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION_ID: &str = "20261206T150000Z-3fa2";

    struct Fixture {
        _temp: tempfile::TempDir,
        output: PathBuf,
        session: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().expect("temp output root");
            let output = temp.path().join("output");
            let session = output.join(SESSION_ID);
            fs::create_dir_all(&session).expect("session directory");
            Self {
                _temp: temp,
                output,
                session,
            }
        }

        fn paths(&self, roots: &SafetyRoots) -> SessionPaths {
            SessionPaths::new(&self.output, SESSION_ID, roots).expect("valid session paths")
        }

        fn empty_roots() -> SafetyRoots {
            SafetyRoots::from_roots(&[], None)
        }
    }

    #[test]
    fn environment_defaults_and_local_config_are_text_roots() {
        let temp = tempfile::tempdir().expect("temp repo");
        let config_dir = temp.path().join(".iss");
        fs::create_dir(&config_dir).expect("config dir");
        fs::write(
            config_dir.join("local.toml"),
            "schema = 1\ngame_dir = 'D:\\Games\\NMS'\nsaves_dir = 'E:\\Saves\\NMS'\n",
        )
        .expect("local config");

        let env = |name: &str| match name {
            "APPDATA" => Some(OsString::from(r"C:\Users\test\AppData\Roaming")),
            "USERPROFILE" => Some(OsString::from(r"C:\Users\test")),
            _ => None,
        };
        let roots = SafetyRoots::load_with_env(temp.path(), Some(r"F:\Backups\NMS-20261206"), env)
            .expect("roots");

        let expected_app_data = Path::new(r"C:\Users\test\AppData\Roaming")
            .join("HelloGames")
            .join("NMS")
            .to_string_lossy()
            .into_owned();
        let expected_backups = Path::new(r"C:\Users\test")
            .join("NMS-Save-Backups")
            .to_string_lossy()
            .into_owned();
        assert!(roots.roots().contains(&expected_app_data));
        assert!(roots.roots().contains(&expected_backups));
        assert!(roots.roots().contains(&r"D:\Games\NMS".to_string()));
        assert!(roots.roots().contains(&r"E:\Saves\NMS".to_string()));
        assert!(
            roots
                .roots()
                .contains(&r"F:\Backups\NMS-20261206".to_string())
        );
    }

    #[test]
    fn missing_local_config_is_normal_and_adds_no_root() {
        let temp = tempfile::tempdir().expect("temp repo");
        let env = |name: &str| match name {
            "APPDATA" => Some(OsString::from(r"C:\Users\test\AppData\Roaming")),
            "USERPROFILE" => Some(OsString::from(r"C:\Users\test")),
            _ => None,
        };
        let roots = SafetyRoots::load_with_env(temp.path(), None, env).expect("roots");
        assert_eq!(roots.roots().len(), 2);
        assert!(!roots.roots().iter().any(|root| root.contains(".iss")));
    }

    #[test]
    fn malformed_local_config_fails_closed() {
        let temp = tempfile::tempdir().expect("temp repo");
        let config_dir = temp.path().join(".iss");
        fs::create_dir(&config_dir).expect("config dir");
        let config_path = config_dir.join("local.toml");
        fs::write(&config_path, "game_dir = 42\n").expect("local config");

        let env = |_: &str| None;
        let error = SafetyRoots::load_with_env(temp.path(), None, env)
            .expect_err("non-string game_dir must fail closed");
        assert_eq!(error.check(), SafetyCheck::LocalConfig);
        assert_eq!(error.path(), config_path.display().to_string());
        assert!(error.reason().contains("game_dir"));
        assert!(error.remediation().contains(".iss/local.toml"));

        fs::write(&config_path, "not = [valid").expect("local config");
        let error = SafetyRoots::load_with_env(temp.path(), None, env)
            .expect_err("invalid TOML must fail closed");
        assert_eq!(error.check(), SafetyCheck::LocalConfig);
    }

    #[test]
    fn metadata_backup_dir_is_added_without_being_opened() {
        let missing = r"Z:\does\not\exist\NMS-backup";
        let roots = SafetyRoots::from_roots(&[], Some(missing));
        assert_eq!(roots.roots(), &[missing.to_string()]);
        assert_eq!(
            roots.classify(&format!("{missing}\\run-record.json")),
            Decision::Ask
        );
    }

    #[test]
    fn constructs_for_an_existing_direct_child_session_directory() {
        let fixture = Fixture::new();
        let paths = fixture.paths(&Fixture::empty_roots());

        assert_eq!(paths.session_id(), SESSION_ID);
        assert_eq!(
            paths.output_root(),
            fs::canonicalize(&fixture.output).expect("canonical output")
        );
        assert_eq!(
            paths.session_dir(),
            fs::canonicalize(&fixture.session).expect("canonical session")
        );
        assert_eq!(paths.policy().session_id(), SESSION_ID);
    }

    #[test]
    fn missing_output_root_or_session_directory_fails_closed() {
        let roots = Fixture::empty_roots();
        let temp = tempfile::tempdir().expect("temp repo");
        let missing_output = temp.path().join("missing-output");
        let error = SessionPaths::new(&missing_output, SESSION_ID, &roots)
            .expect_err("missing output root must fail");
        assert_eq!(error.check(), SafetyCheck::Path(PathCheck::OutputRoot));
        assert_eq!(error.path(), missing_output.display().to_string());
        assert!(error.reason().contains("canonicalize"));
        assert_ne!(error.remediation(), "");

        let fixture = Fixture::new();
        let error = SessionPaths::new(&fixture.output, "20261206T150000Z-ffff", &roots)
            .expect_err("missing session directory must fail");
        assert_eq!(
            error.check(),
            SafetyCheck::Path(PathCheck::SessionDirectory)
        );
        assert!(error.reason().contains("canonicalize"));
    }

    #[test]
    fn invalid_session_ids_are_rejected_before_filesystem_access() {
        let fixture = Fixture::new();
        let roots = Fixture::empty_roots();
        for id in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:session",
            "CON",
            "trailing.",
        ] {
            let error = SessionPaths::new(&fixture.output, id, &roots)
                .expect_err("invalid session id must fail");
            assert_eq!(
                error.check(),
                SafetyCheck::Path(PathCheck::SessionId),
                "{id}"
            );
            assert_eq!(error.path(), id);
        }
    }

    #[test]
    fn authorizes_run_record_temp_recovery_and_screenshot_destinations() {
        let fixture = Fixture::new();
        fs::create_dir_all(fixture.session.join("companion").join("run-1")).expect("run directory");
        let paths = fixture.paths(&Fixture::empty_roots());

        let record = paths
            .authorize_run_record(Path::new("companion/run-1/run-record.json"))
            .expect("run record");
        assert_eq!(
            record.relative().as_str(),
            "companion/run-1/run-record.json"
        );

        let temp = paths
            .authorize_run_record_temp(Path::new("companion/run-1/run-record.json.tmp"))
            .expect("atomic temp");
        assert_eq!(
            temp.relative().as_str(),
            "companion/run-1/run-record.json.tmp"
        );

        let recovery = paths
            .authorize_recovery(Path::new(
                "companion/run-1/run-record.recovery-20261206T151500Z.json",
            ))
            .expect("recovery record");
        assert_eq!(
            recovery.relative().as_str(),
            "companion/run-1/run-record.recovery-20261206T151500Z.json"
        );

        let screenshot = paths
            .authorize_screenshot(Path::new("companion/run-1/screenshots/shot.png"))
            .expect("screenshot");
        assert_eq!(
            screenshot.relative().as_str(),
            "companion/run-1/screenshots/shot.png"
        );
    }

    #[test]
    fn existing_destinations_are_resolved_before_authorization() {
        let fixture = Fixture::new();
        let run_dir = fixture.session.join("companion").join("run-1");
        fs::create_dir_all(&run_dir).expect("run directory");
        let record = run_dir.join("run-record.json");
        fs::write(&record, b"old").expect("existing record");
        let paths = fixture.paths(&Fixture::empty_roots());

        let authorized = paths
            .authorize_run_record(Path::new("companion/run-1/run-record.json"))
            .expect("existing record is inside the session");
        assert_eq!(
            Path::new(authorized.path()),
            fs::canonicalize(&record).expect("canonical record")
        );
    }

    #[test]
    fn parent_traversal_and_sibling_prefixes_are_refused() {
        let fixture = Fixture::new();
        let escape = fixture.output.join("escape");
        fs::create_dir(&escape).expect("escape directory");
        let sibling = fixture.output.join(format!("{SESSION_ID}-evil"));
        fs::create_dir(&sibling).expect("sibling directory");
        let paths = fixture.paths(&Fixture::empty_roots());

        for destination in [
            PathBuf::from(r"..\escape\run-record.json"),
            escape.join("run-record.json"),
            sibling.join("run-record.json"),
        ] {
            let error = paths
                .authorize_run_record(&destination)
                .expect_err("escape must be refused");
            assert_eq!(
                error.check(),
                SafetyCheck::Path(PathCheck::Containment),
                "{}",
                destination.display()
            );
            assert!(error.path().contains("escape") || error.path().contains("evil"));
            assert_ne!(error.remediation(), "");
        }
    }

    #[test]
    fn session_metadata_and_log_are_never_write_targets() {
        let fixture = Fixture::new();
        let paths = fixture.paths(&Fixture::empty_roots());
        for name in ["session.json", "session.jsonl", "SESSION.JSON"] {
            let error = paths
                .authorize_run_record(Path::new(name))
                .expect_err("session inputs are read-only");
            assert_eq!(
                error.check(),
                SafetyCheck::Path(PathCheck::ProtectedSessionFile)
            );
        }
    }

    #[test]
    fn metadata_backup_dir_blocks_writes_even_inside_the_session() {
        let fixture = Fixture::new();
        let blocked = fixture.session.join("companion").join("run-1");
        fs::create_dir_all(&blocked).expect("run directory");
        let roots = SafetyRoots::from_roots(&[], Some(&blocked.to_string_lossy()));
        let paths = fixture.paths(&roots);

        let error = paths
            .authorize_run_record(Path::new("companion/run-1/run-record.json"))
            .expect_err("metadata backup_dir must refuse writes");
        assert_eq!(error.check(), SafetyCheck::Path(PathCheck::ForbiddenRoot));
    }

    #[test]
    fn protected_name_patterns_refuse_writes_even_inside_the_session() {
        let temp = tempfile::tempdir().expect("temp repo");
        let output = temp.path().join("HelloGames").join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(session.join("companion").join("run-1")).expect("run directory");
        let roots = SafetyRoots::from_roots(&[], None);
        let paths = SessionPaths::new(&output, SESSION_ID, &roots).expect("session paths");

        let error = paths
            .authorize_run_record(Path::new("companion/run-1/run-record.json"))
            .expect_err("protected name pattern must refuse writes");
        assert_eq!(error.check(), SafetyCheck::Path(PathCheck::ForbiddenRoot));
    }

    #[test]
    fn errors_name_path_check_and_remediation() {
        let fixture = Fixture::new();
        let paths = fixture.paths(&Fixture::empty_roots());
        let error = paths
            .authorize_screenshot(Path::new(r"..\escape\shot.png"))
            .expect_err("escape must be refused");
        let text = error.to_string();
        assert!(text.contains(error.path()));
        assert!(text.contains(error.check().as_str()));
        assert!(text.contains(error.reason()));
        assert!(text.contains(error.remediation()));
        assert_ne!(error.remediation(), "");
    }
}
