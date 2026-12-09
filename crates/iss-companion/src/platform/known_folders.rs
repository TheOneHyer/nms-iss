//! Read-only known-folder and Steam screenshot-folder discovery.
//!
//! The Windows implementation resolves the current paths of the Screenshots,
//! Captures, and Videos known folders through `SHGetKnownFolderPath`, so a
//! redirected Pictures or Videos folder is honored. Captures falls back to
//! `Videos\Captures` when the Captures lookup fails, matching Windows Game Bar
//! behavior. Steam screenshot folders are the existing per-account
//! `userdata\<account>\760\remote\275850\screenshots` directories.
//!
//! Nothing here opens a screenshot, writes a file, or watches a directory.
//! The resolver and directory-lister traits keep tests on synthetic values or
//! temporary fixtures, never the signed-in user's real folders.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use iss_logic::companion_run::ScreenshotSourceKind;

/// Steam application id for No Man's Sky.
pub const STEAM_APP_ID: &str = "275850";
/// Path below one Steam account directory to its screenshot folder.
pub const STEAM_SCREENSHOT_RELATIVE: [&str; 4] = ["760", "remote", STEAM_APP_ID, "screenshots"];
/// Captures folder name beneath the Videos known folder.
pub const CAPTURES_DIRECTORY: &str = "Captures";

/// A Windows known folder needed by screenshot discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KnownFolder {
    /// `FOLDERID_Screenshots`, where Win+PrtScn saves pictures.
    Screenshots,
    /// `FOLDERID_AppCaptures`, the Game Bar Captures known folder.
    Captures,
    /// `FOLDERID_Videos`, used as the fallback parent of `Captures`.
    Videos,
}

impl KnownFolder {
    /// Every known folder used by this module, in lookup order.
    pub const ALL: [Self; 3] = [Self::Screenshots, Self::Captures, Self::Videos];

    /// Stable label for diagnostics and tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Screenshots => "screenshots",
            Self::Captures => "captures",
            Self::Videos => "videos",
        }
    }
}

impl fmt::Display for KnownFolder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Failure to resolve one known folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFolderError {
    /// Folder that could not be resolved.
    pub folder: KnownFolder,
    /// Platform or injected-resolver explanation.
    pub reason: String,
}

impl KnownFolderError {
    /// Creates a resolver failure.
    #[must_use]
    pub fn new(folder: KnownFolder, reason: impl Into<String>) -> Self {
        Self {
            folder,
            reason: reason.into(),
        }
    }

    /// Returns the affected folder.
    #[must_use]
    pub const fn folder(&self) -> KnownFolder {
        self.folder
    }

    /// Returns the failure explanation.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl fmt::Display for KnownFolderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} known folder is unavailable: {}",
            self.folder, self.reason
        )
    }
}

impl std::error::Error for KnownFolderError {}

/// Injected source of Windows known-folder paths.
///
/// The production implementation asks Windows for the current user's paths.
/// Tests use [`TestKnownFolderResolver`] or a closure, so no real profile
/// folder is consulted.
pub trait KnownFolderResolver {
    /// Resolves `folder` to its current absolute path.
    fn resolve(&self, folder: KnownFolder) -> Result<PathBuf, KnownFolderError>;

    /// Resolves `folder`, returning `None` for any failure.
    fn resolve_optional(&self, folder: KnownFolder) -> Option<PathBuf> {
        self.resolve(folder).ok()
    }
}

impl<F> KnownFolderResolver for F
where
    F: Fn(KnownFolder) -> Result<PathBuf, KnownFolderError>,
{
    fn resolve(&self, folder: KnownFolder) -> Result<PathBuf, KnownFolderError> {
        self(folder)
    }
}

/// Windows `SHGetKnownFolderPath` implementation.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsKnownFolderResolver;

#[cfg(windows)]
impl WindowsKnownFolderResolver {
    /// Creates a resolver. Resolution happens only when [`Self::resolve`] is
    /// called; construction performs no I/O.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
impl KnownFolderResolver for WindowsKnownFolderResolver {
    fn resolve(&self, folder: KnownFolder) -> Result<PathBuf, KnownFolderError> {
        use windows_sys::Win32::UI::Shell::{
            FOLDERID_AppCaptures, FOLDERID_Screenshots, FOLDERID_Videos,
        };

        let folder_id = match folder {
            KnownFolder::Screenshots => &FOLDERID_Screenshots,
            KnownFolder::Captures => &FOLDERID_AppCaptures,
            KnownFolder::Videos => &FOLDERID_Videos,
        };
        resolve_windows_known_folder_guid(folder_id)
            .map_err(|reason| KnownFolderError::new(folder, reason))
    }
}

/// Alias for the Windows known-folder resolver.
#[cfg(windows)]
pub type WindowsKnownFolders = WindowsKnownFolderResolver;

/// Shared `SHGetKnownFolderPath` helper for platform adapters.
///
/// The caller supplies a known-folder GUID. The returned Windows string is
/// copied before the COM allocation is freed. No path is opened or enumerated.
#[cfg(windows)]
pub(crate) fn resolve_windows_known_folder_guid(
    folder_id: &windows_sys::core::GUID,
) -> Result<PathBuf, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr;
    use std::slice;

    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    const MAX_PATH_CHARS: usize = 32_768;

    let mut raw_path = ptr::null_mut();
    // SAFETY: `folder_id` is a live GUID and `raw_path` is a writable out
    // pointer. A zero flag requests the current (possibly redirected) path
    // for the current user, and a null token means the current user.
    let result = unsafe { SHGetKnownFolderPath(folder_id, 0, ptr::null_mut(), &raw mut raw_path) };
    if result != 0 {
        return Err(format!(
            "SHGetKnownFolderPath failed with HRESULT 0x{result:08X}"
        ));
    }
    if raw_path.is_null() {
        return Err("SHGetKnownFolderPath returned a null path".to_owned());
    }

    // SAFETY: success returns a CoTaskMemAlloc-allocated, NUL-terminated wide
    // string. The bounded scan avoids an unbounded read if Windows ever
    // violates that contract.
    let length = (0..MAX_PATH_CHARS)
        .take_while(|offset| unsafe { *raw_path.add(*offset) != 0 })
        .count();
    let path = if length == MAX_PATH_CHARS {
        Err(format!(
            "known-folder path is not NUL-terminated within {MAX_PATH_CHARS} characters"
        ))
    } else {
        // SAFETY: `raw_path` remains allocated until CoTaskMemFree below and
        // the length was measured above within the same allocation.
        let wide = unsafe { slice::from_raw_parts(raw_path, length) };
        Ok(PathBuf::from(OsString::from_wide(wide)))
    };

    // SAFETY: this is the exact allocation returned by
    // SHGetKnownFolderPath, freed once after all reads are complete.
    unsafe { CoTaskMemFree(raw_path.cast()) };
    path
}

/// In-memory known-folder resolver for tests.
#[derive(Debug, Clone, Default)]
pub struct TestKnownFolderResolver {
    results: BTreeMap<KnownFolder, Result<PathBuf, KnownFolderError>>,
}

impl TestKnownFolderResolver {
    /// Creates an empty resolver in which every lookup is unavailable.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a successful synthetic folder path.
    #[must_use]
    pub fn with_folder(mut self, folder: KnownFolder, path: impl Into<PathBuf>) -> Self {
        self.results.insert(folder, Ok(path.into()));
        self
    }

    /// Adds a synthetic lookup failure.
    #[must_use]
    pub fn with_failure(mut self, folder: KnownFolder, reason: impl Into<String>) -> Self {
        self.results
            .insert(folder, Err(KnownFolderError::new(folder, reason)));
        self
    }

    /// Adds a failure with the standard "not available" reason.
    #[must_use]
    pub fn with_unavailable(self, folder: KnownFolder) -> Self {
        self.with_failure(folder, "not available in the synthetic resolver")
    }
}

impl KnownFolderResolver for TestKnownFolderResolver {
    fn resolve(&self, folder: KnownFolder) -> Result<PathBuf, KnownFolderError> {
        self.results.get(&folder).cloned().unwrap_or_else(|| {
            Err(KnownFolderError::new(
                folder,
                "no synthetic value was provided",
            ))
        })
    }
}

/// Alias for callers that prefer the shorter test-double name.
pub type TestKnownFolders = TestKnownFolderResolver;

/// One discovered screenshot source folder and its source kind.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScreenshotFolderSource {
    /// How the folder was discovered.
    pub kind: ScreenshotSourceKind,
    /// Folder to watch later, always read-only.
    pub path: PathBuf,
}

impl ScreenshotFolderSource {
    /// Creates a discovered source.
    #[must_use]
    pub fn new(kind: ScreenshotSourceKind, path: impl Into<PathBuf>) -> Self {
        Self {
            kind,
            path: path.into(),
        }
    }

    /// Returns the source kind.
    #[must_use]
    pub const fn kind(&self) -> ScreenshotSourceKind {
        self.kind
    }

    /// Returns the folder path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Alias for the discovered-source value.
pub type KnownScreenshotFolder = ScreenshotFolderSource;

/// Resolves the Windows Screenshots and Game Bar Captures candidates.
///
/// Screenshots and Captures are independent candidates. If the Captures
/// lookup fails, the candidate is `Captures` beneath the Videos known folder.
/// A successful Captures lookup does not require a Videos lookup. Resolved
/// paths are returned even when the folder does not exist; a later watcher
/// marks a missing or unreadable folder unavailable.
#[must_use]
pub fn discover_known_screenshot_folders(
    resolver: &dyn KnownFolderResolver,
) -> Vec<ScreenshotFolderSource> {
    let mut sources = Vec::new();
    if let Ok(path) = resolver.resolve(KnownFolder::Screenshots) {
        sources.push(ScreenshotFolderSource::new(
            ScreenshotSourceKind::WindowsScreenshots,
            path,
        ));
    }

    match resolver.resolve(KnownFolder::Captures) {
        Ok(path) => sources.push(ScreenshotFolderSource::new(
            ScreenshotSourceKind::Captures,
            path,
        )),
        Err(_) => {
            if let Ok(videos) = resolver.resolve(KnownFolder::Videos) {
                sources.push(ScreenshotFolderSource::new(
                    ScreenshotSourceKind::Captures,
                    videos.join(CAPTURES_DIRECTORY),
                ));
            }
        }
    }
    sources
}

/// Alias for [`discover_known_screenshot_folders`].
#[must_use]
pub fn discover_screenshot_sources(
    resolver: &dyn KnownFolderResolver,
) -> Vec<ScreenshotFolderSource> {
    discover_known_screenshot_folders(resolver)
}

/// Returns the Steam screenshot folder for one account directory.
#[must_use]
pub fn steam_screenshot_folder(account_directory: &Path) -> PathBuf {
    let mut path = account_directory.to_path_buf();
    for component in STEAM_SCREENSHOT_RELATIVE {
        path.push(component);
    }
    path
}

/// Read-only directory metadata used by Steam discovery.
///
/// Implementations must not descend recursively. The default filesystem
/// implementation returns direct child directories only and does not follow
/// symbolic links.
pub trait DirectoryLister {
    /// Lists direct child directories of `directory`.
    fn child_directories(&self, directory: &Path) -> io::Result<Vec<PathBuf>>;

    /// Returns true only when `path` is an existing directory.
    fn is_directory(&self, path: &Path) -> bool;
}

/// Real read-only filesystem lister used by the production adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct FilesystemDirectoryLister;

impl DirectoryLister for FilesystemDirectoryLister {
    fn child_directories(&self, directory: &Path) -> io::Result<Vec<PathBuf>> {
        let mut directories = Vec::new();
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_dir() && !file_type.is_symlink() {
                directories.push(entry.path());
            }
        }
        directories.sort();
        Ok(directories)
    }

    fn is_directory(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
    }
}

/// In-memory directory lister for deterministic tests.
#[derive(Debug, Clone, Default)]
pub struct TestDirectoryLister {
    directories: BTreeSet<PathBuf>,
    listings: BTreeMap<PathBuf, Vec<PathBuf>>,
    failures: BTreeMap<PathBuf, io::ErrorKind>,
}

impl TestDirectoryLister {
    /// Creates an empty synthetic directory tree.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks one synthetic path as an existing directory.
    #[must_use]
    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directories.insert(directory.into());
        self
    }

    /// Adds a synthetic direct-child listing.
    #[must_use]
    pub fn with_listing(
        mut self,
        directory: impl Into<PathBuf>,
        children: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        self.listings
            .insert(directory.into(), children.into_iter().collect());
        self
    }

    /// Makes a synthetic directory lookup fail.
    #[must_use]
    pub fn with_failure(mut self, directory: impl Into<PathBuf>, kind: io::ErrorKind) -> Self {
        self.failures.insert(directory.into(), kind);
        self
    }
}

impl DirectoryLister for TestDirectoryLister {
    fn child_directories(&self, directory: &Path) -> io::Result<Vec<PathBuf>> {
        if let Some(kind) = self.failures.get(directory) {
            return Err(io::Error::new(*kind, "synthetic directory failure"));
        }
        self.listings
            .get(directory)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "synthetic directory is absent"))
    }

    fn is_directory(&self, path: &Path) -> bool {
        self.directories.contains(path)
    }
}

/// Lists existing Steam screenshot folders beneath `steam_dir/userdata`.
///
/// Every direct account directory is considered. Only accounts whose
/// `760\remote\275850\screenshots` path is itself a directory are returned.
/// Missing `userdata` produces an empty list; other enumeration failures are
/// returned so the caller can show the folder as unavailable.
pub fn discover_steam_screenshot_folders_with(
    steam_dir: &Path,
    lister: &dyn DirectoryLister,
) -> io::Result<Vec<PathBuf>> {
    let userdata = steam_dir.join("userdata");
    let accounts = match lister.child_directories(&userdata) {
        Ok(accounts) => accounts,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut folders = Vec::new();
    for account in accounts {
        if !lister.is_directory(&account) {
            continue;
        }
        let candidate = steam_screenshot_folder(&account);
        if lister.is_directory(&candidate) {
            folders.push(candidate);
        }
    }
    folders.sort();
    folders.dedup();
    Ok(folders)
}

/// Production form of [`discover_steam_screenshot_folders_with`].
///
/// This performs metadata reads only. Tests should use a temporary Steam tree
/// or the synthetic [`TestDirectoryLister`] instead of a real Steam install.
pub fn discover_steam_screenshot_folders(steam_dir: &Path) -> io::Result<Vec<PathBuf>> {
    discover_steam_screenshot_folders_with(steam_dir, &FilesystemDirectoryLister)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_folder_discovery_uses_screenshots_and_captures() {
        let resolver = TestKnownFolderResolver::new()
            .with_folder(KnownFolder::Screenshots, r"D:\Pictures\Screenshots")
            .with_folder(KnownFolder::Captures, r"E:\Captures");
        let sources = discover_known_screenshot_folders(&resolver);
        assert_eq!(
            sources,
            vec![
                ScreenshotFolderSource::new(
                    ScreenshotSourceKind::WindowsScreenshots,
                    r"D:\Pictures\Screenshots"
                ),
                ScreenshotFolderSource::new(ScreenshotSourceKind::Captures, r"E:\Captures"),
            ]
        );
    }

    #[test]
    fn captures_falls_back_to_videos_captures_only_on_failure() {
        let fallback = TestKnownFolderResolver::new()
            .with_unavailable(KnownFolder::Captures)
            .with_folder(KnownFolder::Videos, r"D:\Videos");
        assert_eq!(
            discover_known_screenshot_folders(&fallback),
            vec![ScreenshotFolderSource::new(
                ScreenshotSourceKind::Captures,
                Path::new(r"D:\Videos").join(CAPTURES_DIRECTORY)
            )]
        );

        let direct = TestKnownFolderResolver::new()
            .with_folder(KnownFolder::Captures, r"D:\Direct")
            .with_folder(KnownFolder::Videos, r"D:\Videos");
        assert_eq!(
            discover_known_screenshot_folders(&direct),
            vec![ScreenshotFolderSource::new(
                ScreenshotSourceKind::Captures,
                r"D:\Direct"
            )]
        );
    }

    #[test]
    fn steam_enumeration_uses_only_existing_account_screenshot_directories() {
        let steam = Path::new(r"C:\SyntheticSteam");
        let userdata = steam.join("userdata");
        let account = userdata.join("123");
        let no_screenshots = userdata.join("456");
        let file = userdata.join("not-an-account");
        let candidate = steam_screenshot_folder(&account);
        let absent = steam_screenshot_folder(&no_screenshots);
        let lister = TestDirectoryLister::new()
            .with_directory(&account)
            .with_directory(&no_screenshots)
            .with_directory(&candidate)
            .with_listing(
                &userdata,
                vec![account, no_screenshots, file.clone(), absent],
            );

        assert_eq!(
            discover_steam_screenshot_folders_with(steam, &lister).expect("synthetic listing"),
            vec![candidate]
        );
        assert!(!lister.is_directory(&file));
    }

    #[test]
    fn steam_enumeration_handles_missing_and_unreadable_userdata() {
        let steam = Path::new(r"C:\SyntheticSteam");
        let missing = TestDirectoryLister::new();
        assert_eq!(
            discover_steam_screenshot_folders_with(steam, &missing)
                .expect("missing userdata is an empty candidate set"),
            Vec::<PathBuf>::new()
        );

        let denied = TestDirectoryLister::new()
            .with_failure(steam.join("userdata"), io::ErrorKind::PermissionDenied);
        assert_eq!(
            discover_steam_screenshot_folders_with(steam, &denied)
                .expect_err("unreadable userdata is reported")
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn closure_resolver_is_injectable() {
        let resolver = |folder| match folder {
            KnownFolder::Videos => Ok(PathBuf::from(r"D:\Videos")),
            other => Err(KnownFolderError::new(other, "synthetic")),
        };
        assert_eq!(
            resolver.resolve(KnownFolder::Videos),
            Ok(PathBuf::from(r"D:\Videos"))
        );
        assert!(
            discover_known_screenshot_folders(&resolver)
                .iter()
                .any(|source| source.kind == ScreenshotSourceKind::Captures)
        );
    }
}
