//! `iss-companion` library: the developer-only external Probe session Companion.
//!
//! The GUI, platform integration, and session I/O live here. Pure checklist,
//! path, tail, and run-record logic belongs in `iss_logic`. This crate is not a
//! player-facing mod and has no game-process dependency.

pub mod app;
pub mod checklists;
pub mod platform;
pub mod run_store;
pub mod safety;
pub mod session_io;
pub mod ui;

pub use run_store::{
    AtomicReplace, CurrentRecord, DamagedRecord, DedupeReport, FailedScreenshot, FsRunStoreIo,
    LoadOutcome, MAX_SCREENSHOT_BYTES, MAX_SCREENSHOT_DIMENSION, MergeCounts,
    PlatformAtomicReplace, RecoveryOutcome, ResumeMergeReport, ResumeOutcome, RunClock,
    RunIdGenerator, RunPaths, RunStore, RunStoreError, RunStoreIo, RunTimestamp, SaveOutcome,
    SavedScreenshot, ScreenshotImportError, ScreenshotImportOutcome, ScreenshotPreview,
    ScreenshotPreviewError, ScreenshotPreviewPixels, SystemRunClock, TempArtifact, TempFileWriter,
    TempInspection, append_annotation_unique, append_anomaly_unique, append_cross_check_unique,
    append_gap_unique, append_screenshot_unique, dedupe_record, generate_run_id, merge_resume,
};

pub use session_io::{
    AffectedLineRange, AttachmentMode, ByteRange, CatalogError, ChecklistSelection,
    DirectorySelection, FileIdentity, FileObservation, IntervalTicker, RfdSessionDirectoryPicker,
    SessionAttachment, SessionCatalog, SessionDirectoryPicker, SystemTailClock, TailClock,
    TailConfig, TailEvent, TailPollEvent, TailPollOutcome, TailPoller, TailState, TailStatus,
    TailStatusReport, TailStatusTransition, TailTime, TruncationInfo, TruncationReason,
};

pub use app::{
    ActiveRun, ChecklistDraft, CompanionApp, CompanionConfig, RecoveryReview, RunAccess,
    RunAccessMode, RunReview, SaveReceipt, ScreenshotRetry,
};
pub use checklists::{ChecklistLibrary, ChecklistLoadError, LoadedChecklist};
pub use iss_logic::companion_run::UiPlacement;
pub use iss_logic::companion_view::{
    AccessibleAction, AccessibleControl, AccessibleDialog, AccessibleField, AccessibleView,
    AccessibleViewState, ControlId, ControlRole, DialogFocus, FocusCommand, FocusEffect,
    FocusOrder, FocusOrderError, FocusState, FocusTraversal, PlacementDecision, PlacementReason,
    RequiredElement, StatusText, VisiblePlacement,
};
#[cfg(windows)]
pub use platform::WindowsMonitorGeometry;
pub use ui::accessibility::{apply_focus_style, focus_indicator};

pub use platform::{
    ANNOTATIONS_ONLY_NOTICE, AnnotationActionKind, AnnotationBinding, AnnotationBindings,
    AnnotationBindingsView, AnnotationButtonModel, AnnotationDecision, AnnotationGate,
    AnnotationIgnoreReason, AnnotationInvocation, AnnotationKey, AnnotationKeyBindingsView,
    AnnotationProposal, AnnotationStep, AnnotationTarget, AppLocalKeys, ArboardClipboardImages,
    BindingScope, CLIPBOARD_SOURCE, COMPANION_DIRECTORY, ClipboardImageError, ClipboardImages,
    Clock, ConfirmationRejection, ConfirmedAnnotation, DEFAULT_SAFE_STEM, EguiAppLocalKeys,
    FOCUS_SCOPE_NOTICE, FilePicker, GateContext, KeyDispatch, MAX_SAFE_STEM_CHARS,
    MAX_SCREENSHOT_NAME_ATTEMPTS, MonitorGeometry, MonitorWorkArea, NO_OBSERVATION_MESSAGE,
    RfdFilePicker, RgbaImage, RgbaImageError, SCREENSHOT_DIRECTORY, ScreenshotAssociation,
    ScreenshotImportMetadata, ScreenshotName, ScreenshotPlan, ScreenshotPlanError,
    ScreenshotSource, SelectorAnnotation, SystemClock, WindowsClipboardImages, annotation_key,
    dispatch_egui_event, format_screenshot_stamp, requires_fresh_confirmation,
    resolve_annotation_target, safe_stem, show_annotation_controls,
};
pub use ui::completion::{
    RecoveryReviewView, RunAccessView, RunCompletionView, RunReviewView, StepCompletionView,
};
pub use ui::editors::{
    AnnotationDialog, AnnotationDialogMode, AnomalyDraft, AnomalyEditorView, CrossCheckDraft,
    CrossCheckEditorView, EditorState, FieldDraft, FieldEditorView, TextDraft,
};
pub use ui::log_view::{
    CloseStateView, IntegrityCategoryView, IntegrityDetail, LiveLogView, LogEntryView,
    LogViewState, NEW_OBSERVATIONS_AVAILABLE, PROBE_CHECK_NOTICE, TruncationView,
    probe_check_command, record_summary,
};
pub use ui::model::{
    CurrentStepView, HeaderValue, LatestMarkerView, LatestSnapshotView, ObservationExpectationView,
    PERSISTENCE_CLEANUP_WARNING, PERSISTENCE_SEQUENCE, PhaseView, SessionIdentityView,
    SnapshotRecordView, StepRow, status_symbol, step_rows,
};
pub use ui::screenshots::{
    SavedScreenshotView, ScreenshotFailureView, ScreenshotPanelView, ScreenshotPromptChoice,
    ScreenshotReferenceChoice,
};
