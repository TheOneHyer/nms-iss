//! Small platform adapters for the external Companion.
//!
//! Every adapter in this module is local to the Companion process. Key
//! handling reads egui events from the focused window only; clipboard images
//! are read only on an explicit paste; the file picker opens only on an
//! explicit user request; and monitor geometry only reads display work areas.
//! There is no game-process access, screen capture, global hotkey, or input
//! synthesis.

pub mod clipboard;
pub mod clock;
pub mod file_picker;
pub mod keys;
pub mod monitor;

pub use clipboard::{
    ArboardClipboardImages, ClipboardImageError, ClipboardImages, RgbaImage, RgbaImageError,
    WindowsClipboardImages,
};
pub use clock::{Clock, SystemClock};
pub use file_picker::{FilePicker, RfdFilePicker};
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
#[cfg(windows)]
pub use monitor::WindowsMonitorGeometry;
pub use monitor::{MonitorGeometry, MonitorWorkArea};
