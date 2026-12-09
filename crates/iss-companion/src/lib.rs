//! `iss-companion` library: the developer-only external Probe session Companion.
//!
//! The GUI, platform integration, and session I/O live here. Pure checklist,
//! path, tail, and run-record logic belongs in `iss_logic`. This crate is not a
//! player-facing mod and has no game-process dependency.

pub mod app;
pub mod checklists;
pub mod pipeline;
pub mod platform;
pub mod run_store;
pub mod safety;
pub mod screenshots;
pub mod session_io;
pub mod state_store;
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
pub use state_store::{
    PIPELINE_OUTPUT_DIRECTORY, PipelineOutputCopy, PipelineTransfer, PipelineTransferNote,
    RUN_PIPELINE_DIRECTORY, RUN_PIPELINE_RECORD_FILE, SettingsRead, StateStore, StateStoreError,
    StateWriteReceipt, TRANSFER_NOTE_SCHEMA, TRANSFER_NOTE_SUFFIX, WorkbenchStateStore,
};

pub use app::{
    ActiveRun, ChecklistDraft, CompanionApp, CompanionConfig, GameLaunchFallback,
    PendingObservationView, PreflightDraft, RecoveryReview, RunAccess, RunAccessMode, RunReview,
    SaveReceipt, ScreenshotRetry,
};
pub use checklists::{ChecklistLibrary, ChecklistLoadError, LoadedChecklist};
pub use iss_logic::companion_run::UiPlacement;
pub use iss_logic::companion_view::{
    AccessibleAction, AccessibleControl, AccessibleDialog, AccessibleField, AccessibleView,
    AccessibleViewState, ControlId, ControlRole, DialogFocus, FocusCommand, FocusEffect,
    FocusOrder, FocusOrderError, FocusState, FocusTraversal, PlacementDecision, PlacementReason,
    RequiredElement, StatusText, VisiblePlacement,
};
pub use pipeline::{
    BUILD_MISMATCH_CONFIRMATION_TEXT, CHECK_SELF_LOCK_MESSAGE, FAILURE_TAIL_LINES,
    PROBE_ENV_USER_STEP, PipelineClock, PipelineController, PipelineError, PipelinePoll,
    REAL_RUN_CONFIRMATION_TEXT, RealRunConfirmation, RealRunPass, WorkbenchExecutableLocation,
    classify_workbench_executable, pipeline_summary,
};
#[cfg(windows)]
pub use platform::WindowsMonitorGeometry;
pub use ui::accessibility::{apply_focus_style, focus_indicator};

pub use crate::screenshots::watch::{
    CandidateMeta, CandidateState, CandidateStatus, FilesystemScreenshotLister,
    ScreenshotCandidate, ScreenshotDirectoryLister, ScreenshotWatch, SourceAvailability,
    SourceStatus, Suggestion, TestScreenshotLister, TrayContext, WatchPoll, WatchSource,
};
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
    AttemptOutputView, CloseStateView, IntegrityCategoryView, IntegrityDetail, LiveLogView,
    LogBrowserState, LogEntryView, LogFilter, LogSource, LogViewLayout, LogViewState,
    NEW_OBSERVATIONS_AVAILABLE, PROBE_CHECK_NOTICE, RECORD_LIST_MIN_HEIGHT_SHARE, TruncationView,
    effective_size_percent, probe_check_command, record_summary,
};
pub use ui::model::{
    CurrentStepView, HeaderValue, LatestMarkerView, LatestSnapshotView, ObservationExpectationView,
    PERSISTENCE_CLEANUP_WARNING, PERSISTENCE_SEQUENCE, PhaseView, SessionIdentityView,
    SnapshotRecordView, StepRow, status_symbol, step_rows,
};
pub use ui::observation_summary::{
    ObservationSummaryKind, ObservationSummaryRow, ObservationSummaryView, ledger_from_run_record,
    ledger_from_step_run, observation_summary_for_definition, observation_summary_for_step,
    observation_summary_from_step_run, reference_text,
};
pub use ui::pipeline::{
    APP_LOCAL_REGISTRATION_NOTICE, BuildMismatchView, GAME_LAUNCH_RUNNING_NOTICE, GameLaunchView,
    PipelineStepView, PipelineView, pipeline_view,
};
pub use ui::screenshot_tray::{ScreenshotTrayView, TrayCandidateView, tray_view};
pub use ui::screenshots::{
    SavedScreenshotView, ScreenshotFailureView, ScreenshotPanelView, ScreenshotPromptChoice,
    ScreenshotReferenceChoice,
};
pub use ui::status_bar::{
    StatusBarView, parse_rfc3339_unix_ms, pipeline_step_label, status_bar_view,
};
pub use ui::theme::{AppliedTheme, ThemeMetrics, badge_shape_id, escape_for_family, status_badge};
pub use ui::{SINGLE_COLUMN_BREAKPOINT, WorkbenchTab, is_single_column};
