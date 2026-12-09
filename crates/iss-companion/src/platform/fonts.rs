//! UI and monospace font discovery with an egui-bundled fallback.
//!
//! The production provider reads regular-weight UI and monospace candidates
//! from the Windows fonts known folder. A missing, empty, or unreadable file
//! falls back to the corresponding font family that egui already bundles, so
//! the UI always has a drawable ASCII set. No system font is downloaded,
//! installed, modified, or enumerated beyond the fixed candidate names.
//!
//! Tests inject a [`FontProvider`] over synthetic file names and bytes. They
//! never inspect `C:\Windows\Fonts` or another real user/system font folder.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// Regular-weight UI font candidates, in preference order.
pub const UI_FONT_CANDIDATES: [&str; 3] = ["segoeui.ttf", "arial.ttf", "tahoma.ttf"];
/// Monospace font candidates, in preference order.
pub const MONOSPACE_FONT_CANDIDATES: [&str; 3] = ["consola.ttf", "cour.ttf", "lucon.ttf"];

/// Font family role used by the Workbench.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontRole {
    /// Regular-weight proportional user-interface text.
    Ui,
    /// Monospace `Session_Log` and diagnostic output.
    Monospace,
}

impl FontRole {
    /// Stable role label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Monospace => "monospace",
        }
    }

    /// Candidate file names for this role, in preference order.
    #[must_use]
    pub const fn candidates(self) -> &'static [&'static str] {
        match self {
            Self::Ui => &UI_FONT_CANDIDATES,
            Self::Monospace => &MONOSPACE_FONT_CANDIDATES,
        }
    }
}

impl fmt::Display for FontRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Where a selected font comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontOrigin {
    /// A file in the Windows fonts directory.
    WindowsFile,
    /// The corresponding font already bundled with egui.
    Bundled,
}

impl FontOrigin {
    /// Stable origin label for the settings view.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WindowsFile => "windows-file",
            Self::Bundled => "bundled",
        }
    }
}

/// One selected font, or the bundled fallback for a role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontChoice {
    /// UI or monospace role.
    pub role: FontRole,
    /// Windows file or bundled fallback.
    pub origin: FontOrigin,
    /// Selected file name when `origin` is [`FontOrigin::WindowsFile`].
    pub file_name: Option<String>,
    /// Selected path when a file provider can name it.
    pub path: Option<PathBuf>,
    /// Font bytes when a file was selected. Bundled fonts have no bytes here
    /// because egui supplies them itself.
    pub data: Option<Vec<u8>>,
}

impl FontChoice {
    /// Creates the bundled fallback for `role`.
    #[must_use]
    pub const fn bundled(role: FontRole) -> Self {
        Self {
            role,
            origin: FontOrigin::Bundled,
            file_name: None,
            path: None,
            data: None,
        }
    }

    /// Creates a selected Windows font.
    #[must_use]
    pub fn windows_file(
        role: FontRole,
        file_name: impl Into<String>,
        path: Option<PathBuf>,
        data: Vec<u8>,
    ) -> Self {
        Self {
            role,
            origin: FontOrigin::WindowsFile,
            file_name: Some(file_name.into()),
            path,
            data: Some(data),
        }
    }

    /// True when the caller should use egui's bundled font for this role.
    #[must_use]
    pub const fn is_bundled(&self) -> bool {
        matches!(self.origin, FontOrigin::Bundled)
    }

    /// Text shown in the settings font list.
    #[must_use]
    pub fn display_name(&self) -> String {
        match (&self.file_name, &self.path) {
            (Some(file_name), Some(path)) if path != &PathBuf::from(file_name) => {
                format!("{file_name} ({})", path.display())
            }
            (Some(file_name), _) => file_name.clone(),
            _ => format!("egui bundled {} font", self.role),
        }
    }

    /// Selected bytes, or `None` for the bundled fallback.
    #[must_use]
    pub fn bytes(&self) -> Option<&[u8]> {
        self.data.as_deref()
    }
}

/// The selected UI and monospace fonts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontSet {
    /// Regular-weight proportional UI font.
    pub ui: FontChoice,
    /// Monospace font for the log and diagnostic output.
    pub monospace: FontChoice,
}

impl FontSet {
    /// Both roles falling back to egui's bundled fonts.
    #[must_use]
    pub const fn bundled() -> Self {
        Self {
            ui: FontChoice::bundled(FontRole::Ui),
            monospace: FontChoice::bundled(FontRole::Monospace),
        }
    }

    /// Iterates the selected roles in display order.
    pub fn iter(&self) -> impl Iterator<Item = &FontChoice> {
        [&self.ui, &self.monospace].into_iter()
    }

    /// True when both roles use the bundled fallback.
    #[must_use]
    pub fn is_fully_bundled(&self) -> bool {
        self.ui.is_bundled() && self.monospace.is_bundled()
    }
}

impl Default for FontSet {
    fn default() -> Self {
        Self::bundled()
    }
}

/// Injected font-file source.
///
/// `file_name` is always one of the fixed candidate names, but an
/// implementation should still reject path separators so it cannot be used as
/// an arbitrary file read.
pub trait FontProvider {
    /// Returns the bytes of a non-empty candidate font file.
    fn read_font(&self, file_name: &str) -> Option<Vec<u8>>;

    /// Returns the display path for a candidate, when known.
    fn font_path(&self, file_name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(file_name))
    }
}

impl<F> FontProvider for F
where
    F: Fn(&str) -> Option<Vec<u8>>,
{
    fn read_font(&self, file_name: &str) -> Option<Vec<u8>> {
        self(file_name)
    }
}

/// Reads candidate fonts from one supplied directory.
///
/// This type performs I/O only when [`FontProvider::read_font`] is called.
/// Point it at a temporary directory in tests. Production code uses
/// [`WindowsFontProvider`], which resolves the Windows fonts known folder.
#[derive(Debug, Clone)]
pub struct FileSystemFontProvider {
    directory: PathBuf,
}

impl FileSystemFontProvider {
    /// Creates a provider rooted at `directory`.
    #[must_use]
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    /// Returns the font directory.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

impl FontProvider for FileSystemFontProvider {
    fn read_font(&self, file_name: &str) -> Option<Vec<u8>> {
        if !is_plain_file_name(file_name) {
            return None;
        }
        let bytes = std::fs::read(self.directory.join(file_name)).ok()?;
        if bytes.is_empty() {
            return None;
        }
        Some(bytes)
    }

    fn font_path(&self, file_name: &str) -> Option<PathBuf> {
        is_plain_file_name(file_name).then(|| self.directory.join(file_name))
    }
}

/// Windows fonts-known-folder provider.
#[cfg(windows)]
#[derive(Debug, Clone)]
pub struct WindowsFontProvider {
    directory: Option<PathBuf>,
}

#[cfg(windows)]
impl WindowsFontProvider {
    /// Resolves the Windows fonts directory without reading font files.
    ///
    /// If the known-folder lookup fails, the provider reports no files and
    /// [`discover_fonts`] selects the bundled fallback.
    #[must_use]
    pub fn new() -> Self {
        use windows_sys::Win32::UI::Shell::FOLDERID_Fonts;

        let directory =
            crate::platform::known_folders::resolve_windows_known_folder_guid(&FOLDERID_Fonts).ok();
        Self { directory }
    }

    /// Creates a provider rooted at an injected directory.
    #[must_use]
    pub fn with_directory(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: Some(directory.into()),
        }
    }

    /// Returns the resolved Windows fonts directory, when available.
    #[must_use]
    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }
}

#[cfg(windows)]
impl Default for WindowsFontProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl FontProvider for WindowsFontProvider {
    fn read_font(&self, file_name: &str) -> Option<Vec<u8>> {
        let directory = self.directory.as_ref()?;
        FileSystemFontProvider::new(directory).read_font(file_name)
    }

    fn font_path(&self, file_name: &str) -> Option<PathBuf> {
        let directory = self.directory.as_ref()?;
        FileSystemFontProvider::new(directory).font_path(file_name)
    }
}

/// Synthetic in-memory font provider for tests.
#[derive(Debug, Clone, Default)]
pub struct TestFontProvider {
    files: BTreeMap<String, Vec<u8>>,
}

impl TestFontProvider {
    /// Creates a provider with no font files, so both roles fall back.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one synthetic font file.
    #[must_use]
    pub fn with_font(mut self, file_name: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        self.files.insert(file_name.into(), bytes.into());
        self
    }
}

impl FontProvider for TestFontProvider {
    fn read_font(&self, file_name: &str) -> Option<Vec<u8>> {
        self.files
            .get(file_name)
            .filter(|bytes| !bytes.is_empty())
            .cloned()
    }
}

/// Alias for callers that prefer a test-double name.
pub type TestFontFiles = TestFontProvider;

/// Discovers the first available candidate for each role.
///
/// Selection is independent per role: if a UI font exists but no monospace
/// font does, the result uses the UI file and the monospace bundled fallback.
#[must_use]
pub fn discover_fonts(provider: &dyn FontProvider) -> FontSet {
    FontSet {
        ui: first_available(provider, FontRole::Ui),
        monospace: first_available(provider, FontRole::Monospace),
    }
}

fn first_available(provider: &dyn FontProvider, role: FontRole) -> FontChoice {
    for file_name in role.candidates() {
        if let Some(data) = provider.read_font(file_name) {
            return FontChoice::windows_file(role, *file_name, provider.font_path(file_name), data);
        }
    }
    FontChoice::bundled(role)
}

fn is_plain_file_name(file_name: &str) -> bool {
    let mut components = Path::new(file_name).components();
    matches!(components.next(), Some(Component::Normal(name)) if name == file_name)
        && components.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_roles_use_their_preferred_windows_files() {
        let provider = TestFontProvider::new()
            .with_font("segoeui.ttf", b"ui-font")
            .with_font("consola.ttf", b"mono-font");
        let fonts = discover_fonts(&provider);

        assert_eq!(fonts.ui.role, FontRole::Ui);
        assert_eq!(fonts.ui.origin, FontOrigin::WindowsFile);
        assert_eq!(fonts.ui.file_name.as_deref(), Some("segoeui.ttf"));
        assert_eq!(fonts.ui.bytes(), Some(b"ui-font".as_slice()));
        assert_eq!(fonts.ui.path, Some(PathBuf::from("segoeui.ttf")));
        assert_eq!(fonts.monospace.file_name.as_deref(), Some("consola.ttf"));
        assert_eq!(fonts.monospace.bytes(), Some(b"mono-font".as_slice()));
        assert_eq!(fonts.monospace.role, FontRole::Monospace);
        assert!(!fonts.is_fully_bundled());
    }

    #[test]
    fn missing_or_empty_files_fall_back_per_role() {
        let empty = discover_fonts(&TestFontProvider::new());
        assert_eq!(empty, FontSet::bundled());
        assert!(empty.ui.is_bundled());
        assert!(empty.monospace.is_bundled());
        assert!(empty.ui.display_name().contains("bundled"));

        let ui_only = TestFontProvider::new()
            .with_font("arial.ttf", b"fallback-ui")
            .with_font("consola.ttf", b"");
        let fonts = discover_fonts(&ui_only);
        assert_eq!(fonts.ui.file_name.as_deref(), Some("arial.ttf"));
        assert!(fonts.monospace.is_bundled());
    }

    #[test]
    fn file_provider_reads_only_plain_candidate_names() {
        let temp = tempfile::tempdir().expect("temp fonts");
        std::fs::write(temp.path().join("segoeui.ttf"), b"ui-font").expect("fixture font");
        let provider = FileSystemFontProvider::new(temp.path());
        assert_eq!(provider.read_font("segoeui.ttf"), Some(b"ui-font".to_vec()));
        assert_eq!(
            provider.font_path("segoeui.ttf"),
            Some(temp.path().join("segoeui.ttf"))
        );
        assert_eq!(provider.read_font("..\\Windows\\win.ini"), None);
        assert_eq!(provider.read_font("missing.ttf"), None);
    }
}
