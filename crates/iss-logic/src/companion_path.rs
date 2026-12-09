//! Pure write-confinement decisions for the Probe session Companion.
//!
//! The Companion may only write its `Run_Record`, the atomic temporary file used
//! to replace that record, and screenshot evidence beneath an existing
//! `Session_Directory`. This module makes that decision without touching the
//! filesystem: the app supplies canonical paths, and this module checks the
//! session id, the direct-child `Session_Directory`, containment of the
//! destination, and the forbidden game/saves/backup roots through
//! [`path_guard::classify`].
//!
//! The authorized path wrappers have private constructors and can only be
//! minted by [`PathPolicy`]. Errors name the rejected path, the failed check,
//! and a remediation; no path is ever offered as a less-restrictive fallback.

use std::fmt;

use crate::path_guard::{self, Decision};

/// Path-segment name patterns that stay protected when a game, saves, or
/// backup folder is relocated. This mirrors the `save-game-guard` hook.
pub const COMPANION_NAME_PATTERNS: [&str; 3] = ["HelloGames", "No Man's Sky", "NMS-Save-Backups"];

/// `Session_Metadata` is a read-only input and never a Companion write target.
const SESSION_METADATA_FILE: &str = "session.json";
/// `Session_Log` is a read-only input and never a Companion write target.
const SESSION_LOG_FILE: &str = "session.jsonl";

const REMEDIATION_SESSION_ID: &str = "attach to the Session_Directory created by the Probe_Runner and use its session id; do not choose another output location";
const REMEDIATION_OUTPUT_ROOT: &str = "configure the existing probes/output directory created by the Probe_Runner; the Companion does not create or relocate it";
const REMEDIATION_SESSION_DIR: &str = "select the Session_Directory that is the direct child of the configured output root and is named by the session id; do not use a link or an alternate directory";
const REMEDIATION_RELATIVE: &str = "use a canonical relative evidence path beneath the Session_Directory; do not traverse to another directory";
const REMEDIATION_CONTAINMENT: &str = "keep the write inside the attached Session_Directory; the Companion does not offer an alternate write location";
const REMEDIATION_PROTECTED_FILE: &str = "Session_Metadata and Session_Log are read-only inputs; write only the Run_Record, its atomic temporary file, or screenshot evidence beneath the companion run directory";
const REMEDIATION_FORBIDDEN: &str = "choose a Session_Directory beneath the configured probes/output root that is not a game, saves, or backup location; the Companion will not write to a protected root";

/// The safety check that rejected a Companion path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathCheck {
    /// The session id is not one safe path component.
    SessionId,
    /// The configured output root is empty or unresolved.
    OutputRoot,
    /// The `Session_Directory` is not the direct child named by the session id.
    SessionDirectory,
    /// The destination's relative path is not a canonical evidence path.
    RelativePath,
    /// The destination is not strictly beneath the `Session_Directory`.
    Containment,
    /// The destination is `Session_Metadata` or the `Session_Log`.
    ProtectedSessionFile,
    /// The destination is under a forbidden game, saves, or backup root.
    ForbiddenRoot,
}

impl PathCheck {
    /// Returns a short human-readable name for the failed check.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SessionId => "session-id validation",
            Self::OutputRoot => "output-root validation",
            Self::SessionDirectory => "session-directory validation",
            Self::RelativePath => "relative-path validation",
            Self::Containment => "session-directory containment",
            Self::ProtectedSessionFile => "read-only session file protection",
            Self::ForbiddenRoot => "forbidden-root classification",
        }
    }
}

impl fmt::Display for PathCheck {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A refused Companion path with the failed check and an actionable remedy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathError {
    path: String,
    check: PathCheck,
    reason: String,
    remediation: &'static str,
}

impl PathError {
    fn new(
        path: impl Into<String>,
        check: PathCheck,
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

    /// Returns the rejected path exactly as it was supplied.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the safety check that failed.
    #[must_use]
    pub const fn check(&self) -> PathCheck {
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

impl fmt::Display for PathError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {} failed: {}; remediation: {}",
            self.path, self.check, self.reason, self.remediation
        )
    }
}

impl std::error::Error for PathError {}

/// Validates that `session_id` is one safe path component.
///
/// A valid id is non-empty and contains no path separator, drive/UNC prefix,
/// `.`/`..` segment, control character, trailing dot or space, or reserved
/// Windows device name.
pub fn validate_session_id(session_id: &str) -> Result<(), PathError> {
    let reject = |reason: &'static str| {
        Err(PathError::new(
            session_id,
            PathCheck::SessionId,
            reason,
            REMEDIATION_SESSION_ID,
        ))
    };

    if session_id.is_empty() {
        return reject("the session id is empty");
    }
    if session_id == "." || session_id == ".." {
        return reject("the session id must not be a dot segment");
    }
    if session_id.contains('/') || session_id.contains('\\') {
        return reject("the session id must not contain path separators");
    }
    if session_id.contains(':') {
        return reject("the session id must not contain a drive or alternate-stream prefix");
    }
    if session_id.chars().any(char::is_control) {
        return reject("the session id must not contain control characters");
    }
    if session_id.ends_with('.') || session_id.ends_with(' ') {
        return reject("the session id must not end with a dot or space");
    }
    if is_reserved_device_name(session_id) {
        return reject("the session id must not be a reserved Windows device name");
    }
    Ok(())
}

/// A Session_Directory-relative evidence path minted by [`PathPolicy`].
///
/// The constructor is private: a relative path can only be obtained after the
/// canonical destination has passed the confinement and forbidden-root checks,
/// so an unauthorized relative path cannot be presented as evidence.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelativeEvidencePath {
    relative: String,
}

impl RelativeEvidencePath {
    /// Validates a canonical relative path. Only [`PathPolicy`] calls this.
    pub(crate) fn parse(relative: &str, rejected_path: &str) -> Result<Self, PathError> {
        let reject = |reason: &'static str| {
            Err(PathError::new(
                rejected_path,
                PathCheck::RelativePath,
                reason,
                REMEDIATION_RELATIVE,
            ))
        };

        if relative.is_empty() {
            return reject("the relative evidence path is empty");
        }
        if relative.starts_with('/') {
            return reject("the relative evidence path must not be absolute");
        }
        for component in relative.split('/') {
            if component.is_empty() {
                return reject("the relative evidence path must not contain empty components");
            }
            if component == "." || component == ".." {
                return reject("the relative evidence path must not contain dot segments");
            }
            if component.contains(':') {
                return reject(
                    "the relative evidence path must not contain a drive or alternate-stream prefix",
                );
            }
            if component.chars().any(char::is_control) {
                return reject("the relative evidence path must not contain control characters");
            }
            if component.ends_with('.') || component.ends_with(' ') {
                return reject(
                    "the relative evidence path components must not end with a dot or space",
                );
            }
            if is_reserved_device_name(component) {
                return reject(
                    "the relative evidence path must not contain a reserved Windows device name",
                );
            }
        }

        Ok(Self {
            relative: relative.to_string(),
        })
    }

    /// Returns the validated relative path with `/` separators.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.relative
    }

    /// Iterates over the relative path's components.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.relative.split('/')
    }
}

/// The canonical output root, `Session_Directory`, and forbidden roots for one
/// attached session.
///
/// Construction performs the pure session-id and direct-child checks. Write
/// authorization additionally requires the destination to be strictly beneath
/// the `Session_Directory`, to leave `Session_Metadata` and the `Session_Log` alone,
/// and to be allowed by [`path_guard::classify`]. The app supplies canonical
/// paths; this type performs no I/O and never resolves links itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathPolicy {
    output_root: String,
    session_dir: String,
    session_id: String,
    forbidden_roots: Vec<String>,
}

impl PathPolicy {
    /// Builds a policy from app-supplied canonical paths.
    ///
    /// `session_dir` must be the direct child of `output_root` whose name is a
    /// valid session id. `forbidden_roots` are the game, saves, backup, and
    /// metadata `backup_dir` roots collected by the app; they may be empty.
    pub fn new(
        output_root: &str,
        session_dir: &str,
        forbidden_roots: &[&str],
    ) -> Result<Self, PathError> {
        let output_root_normalized = normalize_path(output_root);
        if output_root_normalized.is_empty() {
            return Err(PathError::new(
                output_root,
                PathCheck::OutputRoot,
                "the output root is empty or unresolved",
                REMEDIATION_OUTPUT_ROOT,
            ));
        }

        let session_dir_normalized = normalize_path(session_dir);
        if session_dir_normalized.is_empty() {
            return Err(PathError::new(
                session_dir,
                PathCheck::SessionDirectory,
                "the Session_Directory is empty or unresolved",
                REMEDIATION_SESSION_DIR,
            ));
        }

        let Some(parent) = parent_path(&session_dir_normalized) else {
            return Err(PathError::new(
                session_dir,
                PathCheck::SessionDirectory,
                "the Session_Directory has no parent output root",
                REMEDIATION_SESSION_DIR,
            ));
        };
        let session_id = file_name(&session_dir_normalized)
            .unwrap_or_default()
            .to_string();
        if session_id.is_empty() {
            return Err(PathError::new(
                session_dir,
                PathCheck::SessionDirectory,
                "the Session_Directory has no session-id component",
                REMEDIATION_SESSION_DIR,
            ));
        }
        if !parent.eq_ignore_ascii_case(&output_root_normalized) {
            return Err(PathError::new(
                session_dir,
                PathCheck::SessionDirectory,
                format!(
                    "the Session_Directory must be the direct child {session_id:?} of the output root"
                ),
                REMEDIATION_SESSION_DIR,
            ));
        }

        if let Err(error) = validate_session_id(&session_id) {
            return Err(PathError::new(
                session_dir,
                PathCheck::SessionId,
                format!(
                    "the Session_Directory name {session_id:?} is not a valid session id: {}",
                    error.reason()
                ),
                error.remediation(),
            ));
        }

        let forbidden_roots = forbidden_roots
            .iter()
            .map(|root| normalize_path(root))
            .filter(|root| !root.is_empty())
            .collect();

        Ok(Self {
            output_root: output_root_normalized,
            session_dir: session_dir_normalized,
            session_id,
            forbidden_roots,
        })
    }

    /// Returns the normalized output root.
    #[must_use]
    pub fn output_root(&self) -> &str {
        &self.output_root
    }

    /// Returns the normalized `Session_Directory`.
    #[must_use]
    pub fn session_dir(&self) -> &str {
        &self.session_dir
    }

    /// Returns the session id taken from the `Session_Directory` name.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Authorizes a canonical `Run_Record` destination.
    ///
    /// The destination must be a file strictly beneath the `Session_Directory`,
    /// must not be `Session_Metadata` or the `Session_Log`, and must not resolve
    /// under a forbidden root. The returned wrapper is the only value the run
    /// store accepts.
    pub fn authorize_run_record(
        &self,
        canonical_destination: &str,
    ) -> Result<AuthorizedRunRecord, PathError> {
        let (path, relative) = self.authorize(canonical_destination)?;
        Ok(AuthorizedRunRecord { path, relative })
    }

    /// Authorizes a canonical screenshot-evidence destination.
    ///
    /// The same confinement and forbidden-root checks as
    /// [`Self::authorize_run_record`] apply. The returned wrapper is the only
    /// value the screenshot store accepts.
    pub fn authorize_screenshot(
        &self,
        canonical_destination: &str,
    ) -> Result<AuthorizedScreenshot, PathError> {
        let (path, relative) = self.authorize(canonical_destination)?;
        Ok(AuthorizedScreenshot { path, relative })
    }

    /// Shared confinement decision for both evidence kinds.
    fn authorize(
        &self,
        canonical_destination: &str,
    ) -> Result<(String, RelativeEvidencePath), PathError> {
        if canonical_destination.is_empty() {
            return Err(PathError::new(
                canonical_destination,
                PathCheck::Containment,
                "the destination is empty or unresolved",
                REMEDIATION_CONTAINMENT,
            ));
        }

        let candidate = normalize_path(canonical_destination);
        let candidate_folded = candidate.to_ascii_lowercase();
        let session_dir_folded = self.session_dir.to_ascii_lowercase();

        let beneath_session_dir = candidate_folded
            .strip_prefix(&session_dir_folded)
            .is_some_and(|rest| rest.starts_with('/'));
        if !beneath_session_dir {
            let reason = if candidate_folded == session_dir_folded {
                "the destination is the Session_Directory itself, not a file inside it"
            } else {
                "the destination is not beneath the Session_Directory"
            };
            return Err(PathError::new(
                canonical_destination,
                PathCheck::Containment,
                reason,
                REMEDIATION_CONTAINMENT,
            ));
        }

        // `to_ascii_lowercase` preserves byte length, so the folded prefix
        // length also slices the case-preserving candidate.
        let relative_start = session_dir_folded.len() + 1;
        let relative =
            RelativeEvidencePath::parse(&candidate[relative_start..], canonical_destination)?;
        let relative_folded = relative.as_str().to_ascii_lowercase();
        if relative_folded == SESSION_METADATA_FILE || relative_folded == SESSION_LOG_FILE {
            return Err(PathError::new(
                canonical_destination,
                PathCheck::ProtectedSessionFile,
                "Session_Metadata and the Session_Log are read-only inputs",
                REMEDIATION_PROTECTED_FILE,
            ));
        }

        let roots: Vec<&str> = self.forbidden_roots.iter().map(String::as_str).collect();
        if path_guard::classify(&candidate, &roots, &COMPANION_NAME_PATTERNS) == Decision::Ask {
            return Err(PathError::new(
                canonical_destination,
                PathCheck::ForbiddenRoot,
                "the destination resolves under a protected game, saves, or backup root",
                REMEDIATION_FORBIDDEN,
            ));
        }

        Ok((canonical_destination.to_string(), relative))
    }
}

/// A canonical `Run_Record` destination authorized by [`PathPolicy`].
///
/// The constructor is private; only [`PathPolicy::authorize_run_record`] can
/// mint this wrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedRunRecord {
    path: String,
    relative: RelativeEvidencePath,
}

impl AuthorizedRunRecord {
    /// Returns the canonical destination to write.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the Session_Directory-relative evidence path for the record.
    #[must_use]
    pub const fn relative(&self) -> &RelativeEvidencePath {
        &self.relative
    }
}

/// A canonical screenshot destination authorized by [`PathPolicy`].
///
/// The constructor is private; only [`PathPolicy::authorize_screenshot`] can
/// mint this wrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedScreenshot {
    path: String,
    relative: RelativeEvidencePath,
}

impl AuthorizedScreenshot {
    /// Returns the canonical destination to write.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the Session_Directory-relative evidence path for the record.
    #[must_use]
    pub const fn relative(&self) -> &RelativeEvidencePath {
        &self.relative
    }
}

/// Returns true when `component` is a reserved Windows device name.
fn is_reserved_device_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let bytes = upper.as_bytes();
    bytes.len() == 4
        && (upper.starts_with("COM") || upper.starts_with("LPT"))
        && matches!(bytes[3], b'1'..=b'9')
}

/// Normalizes a path for comparison while preserving its case.
///
/// Surrounding quotes and Windows verbatim/device prefixes are removed, `\`
/// becomes `/`, `.`/`..` segments are collapsed, and trailing separators are
/// dropped. A leading `//` (UNC) or `/` (rooted) is preserved.
pub(crate) fn normalize_path(value: &str) -> String {
    let mut text = value;
    while has_matching_quotes(text) {
        text = &text[1..text.len() - 1];
    }

    let slashed = text.replace('\\', "/");
    let body = if let Some(after) = slashed
        .strip_prefix("//?/")
        .or_else(|| slashed.strip_prefix("//./"))
    {
        if after
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC/"))
        {
            format!("//{}", &after[4..])
        } else {
            after.to_string()
        }
    } else {
        slashed
    };

    let unc = body.starts_with("//");
    let rooted = !unc && body.starts_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in body.trim_start_matches('/').split('/') {
        match segment {
            "" | "." => {}
            ".." => match segments.last() {
                None | Some(&"..") => segments.push(".."),
                Some(last) if is_drive(last) => {}
                Some(_) => {
                    segments.pop();
                }
            },
            _ => segments.push(segment),
        }
    }

    let mut normalized = String::new();
    if unc {
        normalized.push_str("//");
    } else if rooted {
        normalized.push('/');
    }
    normalized.push_str(&segments.join("/"));
    normalized
}

/// Returns the parent of a normalized path, or `None` for a bare component.
fn parent_path(path: &str) -> Option<&str> {
    let index = path.rfind('/')?;
    if index == 0 {
        Some(&path[..1])
    } else {
        Some(&path[..index])
    }
}

/// Returns the final component of a normalized path.
fn file_name(path: &str) -> Option<&str> {
    let index = path.rfind('/')?;
    Some(&path[index + 1..])
}

/// Returns true when `text` starts and ends with the same quote character.
fn has_matching_quotes(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
}

/// Returns true for a Windows drive prefix such as `C:`.
fn is_drive(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = r"C:\Repos\probes\output";
    const SESSION: &str = r"C:\Repos\probes\output\20261206T150000Z-3fa2";

    fn policy() -> PathPolicy {
        PathPolicy::new(OUTPUT, SESSION, &[]).expect("valid session paths")
    }

    #[test]
    fn accepts_runner_style_session_ids() {
        for id in [
            "20261206T150000Z-3fa2",
            "session-1",
            "with space",
            "COM10",
            "file.txt",
            ".hidden",
        ] {
            assert!(validate_session_id(id).is_ok(), "{id:?} should be valid");
        }
    }

    #[test]
    fn rejects_session_ids_that_are_not_one_safe_component() {
        for id in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:session",
            "C:\\session",
            "\\\\server\\share",
            "trailing.",
            "trailing ",
            "CON",
            "con.txt",
            "COM1",
            "lpt9.log",
            "bad\u{0}id",
            "bad\u{1f}id",
        ] {
            let error = validate_session_id(id).expect_err(id);
            assert_eq!(error.check(), PathCheck::SessionId);
            assert_eq!(error.path(), id);
            assert_ne!(error.remediation(), "");
        }
    }

    #[test]
    fn policy_requires_direct_child_session_directory() {
        assert!(PathPolicy::new(OUTPUT, SESSION, &[]).is_ok());
        // Case, separator, trailing-separator, and verbatim variants are the
        // same canonical location.
        assert!(
            PathPolicy::new(
                "c:/repos/PROBES/output/",
                r"\\?\C:\Repos\Probes\Output\20261206T150000Z-3FA2",
                &[],
            )
            .is_ok()
        );
        // A nested directory is not a direct child.
        assert!(PathPolicy::new(OUTPUT, &format!("{SESSION}\\nested"), &[]).is_err());
        // The output root itself is not a session directory.
        assert!(PathPolicy::new(OUTPUT, OUTPUT, &[]).is_err());
        // A sibling whose name shares the session id's prefix is unrelated.
        let sibling = format!("{OUTPUT}\\20261206T150000Z-3fa2-evil");
        let policy = PathPolicy::new(OUTPUT, &sibling, &[]).expect("valid different session");
        assert!(
            policy
                .authorize_run_record(&format!("{sibling}\\x"))
                .is_ok()
        );
        assert!(
            policy
                .authorize_run_record(&format!("{SESSION}\\x"))
                .is_err()
        );
    }

    #[test]
    fn authorizes_files_beneath_session_directory() {
        let authorized = policy()
            .authorize_run_record(&format!("{SESSION}\\companion\\run-1\\run-record.json"))
            .expect("run record is inside the session directory");
        assert_eq!(
            authorized.path(),
            format!("{SESSION}\\companion\\run-1\\run-record.json")
        );
        assert_eq!(
            authorized.relative().as_str(),
            "companion/run-1/run-record.json"
        );

        let screenshot = policy()
            .authorize_screenshot(&format!(
                "{SESSION}\\companion\\run-1\\screenshots\\shot.png"
            ))
            .expect("screenshot is inside the session directory");
        assert_eq!(
            screenshot.relative().as_str(),
            "companion/run-1/screenshots/shot.png"
        );
    }

    #[test]
    fn refuses_parent_traversal_and_sibling_prefixes() {
        let policy = policy();
        for destination in [
            format!("{SESSION}\\..\\other\\run-record.json"),
            format!("{SESSION}\\..\\..\\elsewhere\\run-record.json"),
            format!("{SESSION}-evil\\run-record.json"),
            SESSION.to_string(),
        ] {
            let error = policy
                .authorize_run_record(&destination)
                .expect_err("escape must be refused");
            assert_eq!(error.check(), PathCheck::Containment, "{destination}");
            assert_eq!(error.path(), destination);
        }
    }

    #[test]
    fn refuses_session_metadata_and_log_targets() {
        for name in ["session.json", "session.jsonl", "SESSION.JSON"] {
            let destination = format!("{SESSION}\\{name}");
            let error = policy()
                .authorize_run_record(&destination)
                .expect_err("session input must be read-only");
            assert_eq!(error.check(), PathCheck::ProtectedSessionFile);
        }
    }

    #[test]
    fn forbidden_roots_refuse_even_inside_the_session_directory() {
        let policy = PathPolicy::new(OUTPUT, SESSION, &[r"C:\Repos\probes"]).expect("policy");
        let error = policy
            .authorize_run_record(&format!("{SESSION}\\companion\\run-1\\run-record.json"))
            .expect_err("forbidden root must refuse");
        assert_eq!(error.check(), PathCheck::ForbiddenRoot);
        assert!(error.remediation().contains("will not write"));
    }

    #[test]
    fn name_patterns_refuse_relocated_protected_folders() {
        let output = r"D:\relocated\HelloGames\output";
        let session = format!("{output}\\20261206T150000Z-3fa2");
        let policy = PathPolicy::new(output, &session, &[]).expect("policy");
        let error = policy
            .authorize_screenshot(&format!(
                "{session}\\companion\\run-1\\screenshots\\shot.png"
            ))
            .expect_err("protected name pattern must refuse");
        assert_eq!(error.check(), PathCheck::ForbiddenRoot);
    }

    #[test]
    fn verbatim_canonical_paths_compare_with_plain_roots() {
        let output = r"\\?\C:\Repos\probes\output";
        let session = r"\\?\C:\Repos\probes\output\20261206T150000Z-3fa2";
        let blocked = r"C:\Repos\probes\output\20261206T150000Z-3fa2\blocked";
        let policy = PathPolicy::new(output, session, &[blocked]).expect("policy");

        assert!(
            policy
                .authorize_run_record(
                    r"\\?\C:\Repos\probes\output\20261206T150000Z-3fa2\companion\run-1\run-record.json",
                )
                .is_ok()
        );
        let error = policy
            .authorize_screenshot(
                r"\\?\C:\Repos\probes\output\20261206T150000Z-3fa2\blocked\shot.png",
            )
            .expect_err("forbidden root must refuse");
        assert_eq!(error.check(), PathCheck::ForbiddenRoot);
    }

    #[test]
    fn errors_name_path_check_and_remediation() {
        let destination = format!("{SESSION}\\..\\escape\\shot.png");
        let error = policy()
            .authorize_screenshot(&destination)
            .expect_err("escape must be refused");
        let text = error.to_string();
        assert!(text.contains(error.path()));
        assert!(text.contains(error.check().as_str()));
        assert!(text.contains(error.reason()));
        assert!(text.contains(error.remediation()));
        assert_ne!(error.remediation(), "");
    }

    #[test]
    fn relative_evidence_paths_reject_escapes_and_device_names() {
        for bad in [
            "",
            "/abs",
            "../escape",
            "a/../../b",
            "a/./b",
            "a//b",
            "a/",
            "C:/x",
            "a/CON/b",
            "a/file. ",
            "a/file.",
            "a/x:y",
            "a/bad\u{7f}",
        ] {
            assert!(
                RelativeEvidencePath::parse(bad, bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
        for good in [
            "companion/run-1/run-record.json",
            "companion/run-1/screenshots/shot.png",
        ] {
            let parsed = RelativeEvidencePath::parse(good, good).expect("valid relative path");
            assert_eq!(parsed.as_str(), good);
            assert!(parsed.components().count() >= 2);
        }
    }
}
