//! Small platform adapters for the external Companion.
//!
//! Every adapter in this module is local to the Companion process except the
//! single `Process_Runner`, which starts only allowlisted child processes.
//! Key handling reads egui events from the focused window only; clipboard
//! images are read only on an explicit paste; the file picker opens only on an
//! explicit user request; monitor geometry only reads display work areas;
//! known folders and fonts are read-only metadata/file sources; and theme
//! adapters only read per-user display preferences.
//! There is no game-process access, screen capture, global hotkey, or input
//! synthesis.

pub mod clipboard;
pub mod clock;
pub mod file_picker;
pub mod fonts;
pub mod keys;
pub mod known_folders;
pub mod monitor;
pub mod process_runner;
pub mod theme;

pub use clipboard::{
    ArboardClipboardImages, ClipboardImageError, ClipboardImages, RgbaImage, RgbaImageError,
    WindowsClipboardImages,
};
pub use clock::{Clock, SystemClock};
pub use file_picker::{FilePicker, RfdFilePicker};
pub use fonts::{
    FileSystemFontProvider, FontChoice, FontOrigin, FontProvider, FontRole, FontSet,
    MONOSPACE_FONT_CANDIDATES, TestFontFiles, TestFontProvider, UI_FONT_CANDIDATES, discover_fonts,
};
#[cfg(windows)]
pub use fonts::{WindowsFontProvider, WindowsFontProvider as WindowsFonts};
pub use iss_logic::companion_screenshot::{
    CLIPBOARD_SOURCE, COMPANION_DIRECTORY, DEFAULT_SAFE_STEM, MAX_SAFE_STEM_CHARS,
    MAX_SCREENSHOT_NAME_ATTEMPTS, SCREENSHOT_DIRECTORY, ScreenshotAssociation,
    ScreenshotImportMetadata, ScreenshotName, ScreenshotPlan, ScreenshotPlanError,
    ScreenshotSource, format_screenshot_stamp, safe_stem,
};
pub use keys::{
    ANNOTATIONS_ONLY_NOTICE, AnnotationActionKind, AnnotationBinding, AnnotationBindings,
    AnnotationBindingsView, AnnotationButtonModel, AnnotationDecision, AnnotationGate,
    AnnotationIgnoreReason, AnnotationInvocation, AnnotationKey, AnnotationKeyBindingsView,
    AnnotationProposal, AnnotationStep, AnnotationTarget, AppLocalKeys, BindingScope,
    ConfirmationRejection, ConfirmedAnnotation, EguiAppLocalKeys, FOCUS_SCOPE_NOTICE, GateContext,
    KeyDispatch, NO_OBSERVATION_MESSAGE, SelectorAnnotation, annotation_key, dispatch_egui_event,
    requires_fresh_confirmation, resolve_annotation_target, show_annotation_controls,
};
pub use known_folders::{
    CAPTURES_DIRECTORY, DirectoryLister, FilesystemDirectoryLister, KnownFolder, KnownFolderError,
    KnownFolderResolver, KnownScreenshotFolder, STEAM_APP_ID, STEAM_SCREENSHOT_RELATIVE,
    ScreenshotFolderSource, TestDirectoryLister, TestKnownFolderResolver, TestKnownFolders,
    discover_known_screenshot_folders, discover_screenshot_sources,
    discover_steam_screenshot_folders, discover_steam_screenshot_folders_with,
    steam_screenshot_folder,
};
#[cfg(windows)]
pub use known_folders::{WindowsKnownFolderResolver, WindowsKnownFolders};
#[cfg(windows)]
pub use monitor::WindowsMonitorGeometry;
pub use monitor::{MonitorGeometry, MonitorWorkArea};
#[cfg(all(windows, debug_assertions))]
pub use process_runner::spawn_game_launch_stand_in_for_test;
pub use process_runner::{
    AuthorizedReadPath, CHECK_TIMEOUT, CapturedStream, CheckChildResult, CheckChildSpec,
    CheckHandle, ECHO_ARGS_TIMEOUT, GameLaunchHandle, GameLaunchRequest, LaunchError,
    MAX_CAPTURE_BYTES, OutputLine, OutputSink, OutputStream, PROBE_CHECK_TIMEOUT, ProcessExit,
    ProcessRunner, REAL_RUN_TIMEOUT, STANDARD_TIMEOUT, TestCheck, TestProcessRunner, output_sink,
    timeout_for,
};
#[cfg(windows)]
pub use process_runner::{VerifiedPowerShell, WindowsProcessRunner, verify_powershell_path};
pub use theme::{
    AppMode, PlatformTheme, SystemColor, SystemColors, SystemTheme, TestTheme, TestThemeSource,
    ThemeSnapshot, ThemeSource, app_theme_from_registry_value, color_from_colorref,
    high_contrast_from_flags,
};
#[cfg(windows)]
pub use theme::{WindowsTheme, WindowsThemeSource};
