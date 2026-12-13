#![allow(clippy::doc_markdown)]

//! eframe application shell for the external Probe session Companion.
//!
//! `CompanionApp` owns the session catalog, loaded checklist definitions, the
//! optional active run, and the read-only tail. It performs no direct
//! filesystem writes: every mutation of durable state goes through
//! [`RunStore`]. Navigation changes only `RunRecord::current_step`; `Session_Log`
//! records and focus/navigation events never change a step status.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::pipeline::{PipelineClock, PipelineController, RealRunPass};
use crate::platform::{
    AppLocalKeys, ArboardClipboardImages, ClipboardImages, DirectoryLister, FilePicker,
    FilesystemDirectoryLister, FontSet, GameLaunchHandle, GameLaunchRequest, KnownFolderResolver,
    MonitorGeometry, MonitorWorkArea, ProcessRunner, RfdFilePicker, ScreenshotAssociation,
    ScreenshotFolderSource, ScreenshotSource, ThemeSource,
};
use crate::run_store::{
    LoadOutcome, RunClock, RunIdGenerator, RunStore, RunStoreError, RunTimestamp, SaveOutcome,
    ScreenshotImportOutcome, ScreenshotPreviewPixels, SystemRunClock,
};
use crate::safety::{SafetyRoots, SessionPaths};
use crate::screenshots::watch::{
    ScreenshotDirectoryLister, ScreenshotWatch, SourceStatus, TrayContext, WatchSource,
    discover_screenshot_sources_with, read_steam_dir_from_local_config, source_key,
    unix_ms_from_rfc3339,
};
use crate::session_io::{
    AttachmentMode, ChecklistSelection, SessionAttachment, SessionCatalog, TAIL_POLL_INTERVAL_MS,
    TailPoller,
};
use crate::state_store::WorkbenchStateStore;
use crate::ui::editors::{
    AnnotationDialog, AnnotationDialogMode, AnomalyDraft, AnomalyEditorView, CrossCheckDraft,
    CrossCheckEditorView, EditorState, FieldDraft, FieldEditorView,
};
use crate::ui::log_view::{LiveLogView, LogBrowserState, LogViewState, probe_check_command};
use crate::ui::model::{CurrentStepView, StepRow, step_rows};
use crate::ui::observation_summary::{self, ObservationSummaryView};
use crate::ui::status_bar::{self, StatusBarView};
use eframe::egui;
use iss_logic::companion_annotation::{
    AnnotationActionKind, AnnotationBinding, AnnotationDecision, AnnotationIgnoreReason,
    AnnotationProposal, AnnotationStep, AnnotationTarget, GateContext, NO_OBSERVATION_MESSAGE,
};
use iss_logic::companion_checklist::SelectorGroup;
use iss_logic::companion_checklist::{
    ChecklistDefinition, ChecklistStep, CrossCheckPrompt, DefinitionId, FieldSource, Phase,
    ScreenshotPrompt, StepField,
};
use iss_logic::companion_run::{
    self, Anomaly, CompletionOffer, CompletionStatus, CrossCheckOutcome, CrossCheckRecord,
    FieldInput, FieldValidation, GapSummary, NavigationEntry, ObservationRecordRef,
    ObservationReference, Provenance, Revision, RunRecord, SaveStatus, ScreenshotSourceKind,
    ScreenshotSourceMeta, SessionEvidence, SessionHeaderEvidence, SessionIntegrityState,
    SessionMetadataEvidence, ValueOrigin, is_rfc3339_timestamp, next_evidence_id,
    resolve_log_field, resolve_metadata_field, validate_field, validate_field_input,
};
use iss_logic::companion_run::{CheckerResult, CheckerTrigger, SessionEnd, SessionEndCause};
use iss_logic::companion_selector::{
    self, MarkerReference, MarkerSelection, latest, latest_marker, latest_reference,
    matching_records, plausible_candidates, resolve_references, resolve_references_with_marker,
};
use iss_logic::companion_session::SessionEntry;
use iss_logic::companion_tail::TailStatusReport;
use iss_logic::companion_view::{
    self, AccessibleAction, AccessibleControl, AccessibleDialog, AccessibleField, AccessibleView,
    AccessibleViewState, FocusOrder, PlacementDecision, RequiredElement, StatusText,
};
use iss_logic::session_log::Record;
use iss_logic::session_log::RecordBody;
use iss_logic::workbench_checker;
use iss_logic::workbench_registration::{
    self, AutoDecision, CurrentStep, ObservationKey, RecordSource, Registrable, Registration,
    RegistrationLedger, RegistrationRevision, RegistrationRule, StepState,
};
use iss_logic::workbench_state::{
    LogPlacement, LogViewerSettings, ScreenshotSourceSetting, Spacing, WorkbenchSettings,
};
use iss_logic::workbench_theme::Theme;
use serde_json::{Value, json};

use crate::checklists::{ChecklistLibrary, LoadedChecklist};

/// Startup configuration. Paths may be relative to the caller's working
/// directory; the app never creates the output root or checklist directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionConfig {
    pub output_root: PathBuf,
    pub checklists_dir: PathBuf,
    pub repo_root: PathBuf,
    pub initial_session: Option<String>,
}

impl CompanionConfig {
    #[must_use]
    pub fn new(
        output_root: impl Into<PathBuf>,
        checklists_dir: impl Into<PathBuf>,
        repo_root: impl Into<PathBuf>,
    ) -> Self {
        Self {
            output_root: output_root.into(),
            checklists_dir: checklists_dir.into(),
            repo_root: repo_root.into(),
            initial_session: None,
        }
    }

    /// Defaults used by `iss-companion` when only `--repo-root` is supplied.
    #[must_use]
    pub fn from_repo_root(repo_root: impl Into<PathBuf>) -> Self {
        let repo_root = repo_root.into();
        Self {
            output_root: repo_root.join("probes").join("output"),
            checklists_dir: repo_root.join("docs").join("testing").join("checklists"),
            repo_root,
            initial_session: None,
        }
    }

    #[must_use]
    pub fn with_initial_session(mut self, session: Option<String>) -> Self {
        self.initial_session = session;
        self
    }
}

/// The user's compatible checklist and Probe context before opening a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChecklistDraft {
    pub checklist_name: Option<String>,
    pub probe: Option<String>,
}

/// Save outcome shown in the header. `saved_at` is present only after the
/// atomic replace succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveReceipt {
    pub status: SaveStatus,
    pub saved_at: Option<String>,
    pub error: Option<String>,
}

impl SaveReceipt {
    fn from_outcome(outcome: &SaveOutcome) -> Self {
        Self {
            status: outcome.status(),
            saved_at: outcome.saved_at.clone(),
            error: outcome.unsaved_reason().map(ToString::to_string),
        }
    }
}

/// How the open `Run_Record` may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAccessMode {
    /// Normal resumable run; explicit saves may replace the `Run_Record`.
    ReadWrite,
    /// Review only. No `Run_Record` or screenshot write is allowed.
    ReadOnly,
    /// Explicit migration preview: the old record is preserved and a new run
    /// must be created before evidence entry continues.
    Migration,
}

impl RunAccessMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadWrite => "read-write",
            Self::ReadOnly => "read-only",
            Self::Migration => "migration",
        }
    }

    #[must_use]
    pub const fn is_read_only(self) -> bool {
        matches!(self, Self::ReadOnly | Self::Migration)
    }
}

/// Why a run is read-only or migration-only, including both checklist
/// identities involved in a version mismatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAccess {
    pub mode: RunAccessMode,
    pub reason: String,
    pub recorded_checklist: Option<DefinitionId>,
    pub available_checklist: Option<DefinitionId>,
}

impl RunAccess {
    #[must_use]
    pub fn read_write() -> Self {
        Self {
            mode: RunAccessMode::ReadWrite,
            reason: String::new(),
            recorded_checklist: None,
            available_checklist: None,
        }
    }

    #[must_use]
    pub fn read_only(
        reason: impl Into<String>,
        recorded_checklist: DefinitionId,
        available_checklist: Option<DefinitionId>,
    ) -> Self {
        Self {
            mode: RunAccessMode::ReadOnly,
            reason: reason.into(),
            recorded_checklist: Some(recorded_checklist),
            available_checklist,
        }
    }

    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.mode.is_read_only()
    }
}

/// One explicitly opened checklist run.
pub struct ActiveRun {
    pub attachment: SessionAttachment,
    pub definition: ChecklistDefinition,
    pub definition_id: DefinitionId,
    pub store: RunStore,
    pub record: RunRecord,
    pub tail: TailPoller,
    /// Display/pause state for the live log. Pause holds only the displayed
    /// position/count; `tail` keeps reading and preserving evidence.
    pub log_view: LogViewState,
    /// Last explicitly selected/restored step. Log activity never changes it.
    pub current_step: String,
    pub last_save: Option<SaveReceipt>,
    pub notice: Option<String>,
    /// Read-write, read-only, or explicit migration state. Read-only runs never
    /// write their old `Run_Record`.
    pub access: RunAccess,
}

impl ActiveRun {
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.access.is_read_only()
    }

    #[must_use]
    pub fn save_status_text(&self) -> String {
        if self.is_read_only() {
            return format!(
                "Run record read-only ({}): {}",
                self.access.mode.as_str(),
                self.access.reason
            );
        }
        match &self.last_save {
            Some(receipt) if receipt.status == SaveStatus::Saved => format!(
                "Run record saved{}",
                receipt
                    .saved_at
                    .as_deref()
                    .map_or_else(String::new, |saved_at| format!(" at {saved_at}"))
            ),
            Some(receipt) => format!(
                "Run record UNSAVED: {}",
                receipt
                    .error
                    .as_deref()
                    .unwrap_or("the latest change is not durable")
            ),
            None => "Run record save status: not yet saved".to_owned(),
        }
    }
}

/// A preserved source and association available for an explicit retry.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotRetry {
    pub failure_id: String,
    pub step_id: String,
    pub prompt_id: String,
    pub association: ScreenshotAssociation,
    pub caption: Option<String>,
    pub source: Option<ScreenshotSource>,
    pub source_path: Option<PathBuf>,
    pub error: String,
}

/// An existing run that cannot be silently resumed.
pub struct RunReview {
    pub store: RunStore,
    pub record: RunRecord,
    pub reason: String,
    pub available: Option<LoadedChecklist>,
}

/// A damaged/interrupted run awaiting explicit recovery confirmation.
pub struct RecoveryReview {
    pub store: RunStore,
    pub loaded: LoadOutcome,
    pub run_id: String,
    pub message: String,
}

/// The three explicit pre-flight checks the user must make before a dry run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreflightDraft {
    pub nms_closed: bool,
    pub test_save_identified: bool,
    pub only_test_slot: bool,
}

impl PreflightDraft {
    #[must_use]
    pub const fn is_complete(self) -> bool {
        self.nms_closed && self.test_save_identified && self.only_test_slot
    }
}

/// One in-flight `probe-check` child. The child is started only after an
/// explicit user action or the automatic Session_End/attach triggers.
#[derive(Debug)]
struct CheckerRun {
    handle: crate::platform::CheckHandle,
    trigger: CheckerTrigger,
    started_at: String,
    args: Vec<String>,
    log_length: u64,
    log_sha256: String,
    stdout: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    stderr: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    raw_stdout_ref: String,
    raw_stderr_ref: String,
}

/// A failed Game_Launch with the manual fallback command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLaunchFallback {
    pub reason: String,
    pub user_step: String,
}

/// A Pending_Observation shown in the current-step view.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingObservationView {
    pub reference: ObservationReference,
    pub reason: String,
    pub suggested_step: Option<String>,
    pub backlog: bool,
    pub source_label: String,
}

/// The eframe `App`. Construction only reads the checklist directory and
/// session catalog; no `Session_Directory` or `Run_Record` is created until the
/// user explicitly opens a run.
#[allow(clippy::struct_excessive_bools)]
pub struct CompanionApp {
    config: CompanionConfig,
    library: ChecklistLibrary,
    catalog: SessionCatalog,
    selected_directory: Option<String>,
    draft: ChecklistDraft,
    active_run: Option<ActiveRun>,
    status_message: Option<String>,
    tail_status: Option<TailStatusReport>,
    next_tail_poll: Option<Instant>,
    /// UI-local collapse state for the current step's Observation_Summary.
    observation_summary_expanded: bool,
    /// UI-local expansion state for the status bar's inline session details.
    status_details_expanded: bool,
    /// Selected tab in the below-720-point single-column layout.
    narrow_tab: crate::ui::WorkbenchTab,
    /// In-progress editor buffers. Kept outside `ActiveRun` so log polling and
    /// step navigation never rewrite them.
    editors: EditorState,
    /// The run whose editor buffers are currently loaded.
    editor_run_id: Option<String>,
    /// Latest focused/text-input state supplied by eframe for app-local keys.
    companion_focused: bool,
    text_input_active: bool,
    /// Screenshot source/association selection and explicit-action state.
    screenshot_step: Option<String>,
    screenshot_prompt: Option<String>,
    screenshot_reference: Option<ObservationReference>,
    screenshot_retries: BTreeMap<String, ScreenshotRetry>,
    screenshot_previews: BTreeMap<String, Result<egui::TextureHandle, String>>,
    screenshot_error: Option<String>,
    /// Screenshot ids whose durable `Run_Record` save has not succeeded yet.
    unsaved_screenshots: BTreeSet<String>,
    /// Last explicit completion validation/persistence error.
    completion_error: Option<String>,
    /// Read-only monitor work areas used for placement validation.
    monitor_work_areas: Vec<MonitorWorkArea>,
    /// True when a test injected the monitor geometry, so live queries must
    /// not overwrite it.
    monitor_work_areas_injected: bool,
    /// The run whose placement has already been applied to this window.
    placement_run_id: Option<String>,
    /// Set while a restore/center command is in flight so the old rectangle
    /// is not immediately saved back over the restored placement.
    placement_restore_pending: bool,
    /// Set when an annotation dialog opens so focus enters the modal once.
    annotation_dialog_focus_pending: bool,
    /// Target of the in-flight restore/center command.
    placement_target: Option<PlacementDecision>,
    /// Frames waited for the window manager to apply the placement command.
    placement_wait_frames: u8,
    /// An incompatible existing run awaiting read-only/migration choice.
    run_review: Option<RunReview>,
    /// A damaged existing run awaiting recovery confirmation.
    recovery_review: Option<RecoveryReview>,
    /// Guided Pipeline controller, absent when state authorization failed.
    pipeline: Option<PipelineController>,
    /// Why the Pipeline could not be initialized.
    pipeline_error: Option<String>,
    /// A real run that passed validation and is waiting for its Run_Record.
    pending_pipeline_attach: Option<RealRunPass>,
    /// Injected process launcher used by the Pipeline.
    process_runner: Arc<dyn ProcessRunner>,
    /// Injected clock shared by Pipeline ids and run ids.
    pipeline_clock: PipelineClock,
    /// Read-only screenshot source watcher and its tray state.
    screenshot_watch: ScreenshotWatch,
    /// Injected direct-file lister used by the watcher.
    screenshot_lister: Arc<dyn ScreenshotDirectoryLister>,
    /// Injected known-folder resolver used only by explicit discovery.
    screenshot_known_folders: Arc<dyn KnownFolderResolver>,
    /// Injected account-directory lister used only by explicit discovery.
    screenshot_directory_lister: Arc<dyn DirectoryLister>,
    /// Explicit Steam directory override for tests or a caller that already
    /// read the doctor configuration. `None` reads `.iss/local.toml` on demand.
    screenshot_steam_dir: Option<PathBuf>,
    /// Last discovery result, shown by the settings view.
    screenshot_discovered_sources: Vec<ScreenshotFolderSource>,
    /// Persisted settings used for screenshot sources.
    screenshot_settings: WorkbenchSettings,
    /// Non-fatal settings/discovery diagnostic.
    screenshot_settings_error: Option<String>,
    /// Log_Viewer filter/source/selection state. This is UI-local and is not
    /// written to a Run_Record.
    log_browser: LogBrowserState,
    /// Pause/follow state used while viewing Pipeline Attempt output before a
    /// run is attached.
    attempt_log_view: LogViewState,
    /// Preview cache for tray candidates, keyed by candidate id.
    screenshot_candidate_previews: BTreeMap<String, Result<egui::TextureHandle, String>>,
    /// Next allowed automatic watch poll.
    next_screenshot_poll: Option<Instant>,
    /// Injected Windows theme source for Light/Dark/System and high contrast.
    theme_source: Arc<dyn ThemeSource>,
    /// Discovered UI and monospace fonts. Injected by tests when needed.
    font_set: FontSet,
    /// Revision of the font set, used to avoid reinstalling fonts each frame.
    font_revision: u64,
    /// Theme last applied to the egui context.
    applied_theme: Option<crate::ui::theme::AppliedTheme>,
    /// Live/backlog classification for records read this session.
    record_sources: BTreeMap<u64, RecordSource>,
    /// Cached registration ledger; invalidated after manual/auto edits.
    registration_cache: std::cell::RefCell<Option<RegistrationLedger>>,
    /// Unix-ms time of the last poll that read new Session_Log bytes.
    last_log_bytes_unix_ms: Option<u64>,
    /// True after Session_End was recorded and its automatic checker started.
    session_end_handled: bool,
    /// True after an attach-time checker run was started for this run.
    attach_checker_started: bool,
    /// True when the session was already closed at attach/resume.
    attach_closed: bool,
    /// In-flight probe-check child.
    checker_run: Option<CheckerRun>,
    /// Last human-readable checker/session-end status.
    checker_notice: Option<String>,
    /// Active Game_Launch observation handle.
    game_launch_handle: Option<GameLaunchHandle>,
    /// Failed Game_Launch with the manual USER STEP fallback.
    game_launch_error: Option<GameLaunchFallback>,
    /// UI-local pre-flight checkboxes.
    preflight_draft: PreflightDraft,
}

impl CompanionApp {
    #[must_use]
    pub fn new(config: CompanionConfig) -> Self {
        let library = ChecklistLibrary::load(&config.checklists_dir);
        let catalog = SessionCatalog::new(&config.output_root, library.summaries());
        let monitor_work_areas = {
            #[cfg(windows)]
            {
                crate::platform::WindowsMonitorGeometry.work_areas()
            }
            #[cfg(not(windows))]
            {
                Vec::new()
            }
        };
        let mut app = Self {
            config,
            library,
            catalog,
            selected_directory: None,
            draft: ChecklistDraft::default(),
            active_run: None,
            status_message: None,
            tail_status: None,
            next_tail_poll: None,
            observation_summary_expanded: false,
            status_details_expanded: false,
            narrow_tab: crate::ui::WorkbenchTab::default(),
            editors: EditorState::default(),
            editor_run_id: None,
            companion_focused: false,
            text_input_active: false,
            screenshot_step: None,
            screenshot_prompt: None,
            screenshot_reference: None,
            screenshot_retries: BTreeMap::new(),
            screenshot_previews: BTreeMap::new(),
            screenshot_error: None,
            unsaved_screenshots: BTreeSet::new(),
            completion_error: None,
            monitor_work_areas,
            monitor_work_areas_injected: false,
            placement_run_id: None,
            placement_restore_pending: false,
            placement_target: None,
            placement_wait_frames: 0,
            annotation_dialog_focus_pending: false,
            run_review: None,
            recovery_review: None,
            pipeline: None,
            pipeline_error: None,
            pending_pipeline_attach: None,
            process_runner: default_process_runner(),
            pipeline_clock: PipelineClock::default(),
            screenshot_watch: ScreenshotWatch::new(Arc::new(
                crate::screenshots::watch::FilesystemScreenshotLister,
            )),
            screenshot_lister: Arc::new(crate::screenshots::watch::FilesystemScreenshotLister),
            screenshot_known_folders: default_known_folder_resolver(),
            screenshot_directory_lister: Arc::new(FilesystemDirectoryLister),
            screenshot_steam_dir: None,
            screenshot_discovered_sources: Vec::new(),
            screenshot_settings: WorkbenchSettings::default(),
            screenshot_settings_error: None,
            log_browser: LogBrowserState::default(),
            attempt_log_view: LogViewState::new(),
            screenshot_candidate_previews: BTreeMap::new(),
            next_screenshot_poll: None,
            theme_source: default_theme_source(),
            font_set: default_font_set(),
            font_revision: 0,
            applied_theme: None,
            record_sources: BTreeMap::new(),
            registration_cache: std::cell::RefCell::new(None),
            last_log_bytes_unix_ms: None,
            session_end_handled: false,
            attach_checker_started: false,
            attach_closed: false,
            checker_run: None,
            checker_notice: None,
            game_launch_handle: None,
            game_launch_error: None,
            preflight_draft: PreflightDraft::default(),
        };
        app.initialize_pipeline();
        app.initialize_screenshot_settings();
        if !app.library.errors().is_empty() {
            app.status_message = Some(format!(
                "{} Checklist_Definition file(s) could not be loaded; see the checklist directory.",
                app.library.errors().len()
            ));
        }
        if let Some(session) = app.config.initial_session.clone()
            && let Err(error) = app.select_session(&session)
        {
            app.status_message = Some(error);
        }
        app
    }

    /// Opens the Pipeline state store and restores the latest unfinished
    /// Pipeline. A failure leaves the rest of the Companion usable and is
    /// reported through [`Self::pipeline_error`].
    fn initialize_pipeline(&mut self) {
        let safety_roots = match SafetyRoots::load(&self.config.repo_root, None) {
            Ok(roots) => roots,
            Err(error) => {
                self.pipeline = None;
                self.pipeline_error = Some(format!(
                    "write-safety checks could not be established for the Workbench Pipeline: {error}"
                ));
                return;
            }
        };
        let state = match WorkbenchStateStore::open_with_safety_roots(
            &self.config.repo_root,
            &safety_roots,
        ) {
            Ok(state) => state,
            Err(error) => {
                self.pipeline = None;
                self.pipeline_error = Some(format!(
                    "the Workbench state directory is unavailable: {error}"
                ));
                return;
            }
        };
        match PipelineController::new(
            &self.config.repo_root,
            &self.config.output_root,
            state,
            Arc::clone(&self.process_runner),
            self.pipeline_clock.clone(),
        ) {
            Ok(controller) => {
                self.pipeline = Some(controller);
                self.pipeline_error = None;
            }
            Err(error) => {
                self.pipeline = None;
                self.pipeline_error = Some(format!("the Pipeline could not be restored: {error}"));
            }
        }
    }

    #[must_use]
    pub fn config(&self) -> &CompanionConfig {
        &self.config
    }

    #[must_use]
    pub fn library(&self) -> &ChecklistLibrary {
        &self.library
    }

    #[must_use]
    pub fn catalog(&self) -> &SessionCatalog {
        &self.catalog
    }

    /// The guided Pipeline controller, when its state directory is usable.
    #[must_use]
    pub fn pipeline(&self) -> Option<&PipelineController> {
        self.pipeline.as_ref()
    }

    /// Mutable Pipeline access for the Pipeline view and tests.
    pub fn pipeline_mut(&mut self) -> Option<&mut PipelineController> {
        self.pipeline.as_mut()
    }

    /// Why the Pipeline is unavailable, if initialization failed.
    #[must_use]
    pub fn pipeline_error(&self) -> Option<&str> {
        self.pipeline_error.as_deref()
    }

    /// Replaces the Process_Runner used by future Pipeline children.
    pub fn set_process_runner(
        &mut self,
        runner: impl ProcessRunner + 'static,
    ) -> Result<(), String> {
        self.set_shared_process_runner(Arc::new(runner))
    }

    /// Replaces the Process_Runner with an already shared implementation.
    pub fn set_shared_process_runner(
        &mut self,
        runner: Arc<dyn ProcessRunner>,
    ) -> Result<(), String> {
        if let Some(pipeline) = self.pipeline.as_mut() {
            pipeline
                .set_runner(Arc::clone(&runner))
                .map_err(|error| error.to_string())?;
        }
        self.process_runner = runner;
        Ok(())
    }

    /// Replaces the clock used by future Pipeline and run ids.
    pub fn set_pipeline_clock(&mut self, clock: impl RunClock + 'static) -> Result<(), String> {
        let clock = PipelineClock::new(clock);
        if let Some(pipeline) = self.pipeline.as_mut() {
            pipeline
                .set_clock(clock.clone())
                .map_err(|error| error.to_string())?;
        }
        self.pipeline_clock = clock;
        Ok(())
    }

    /// Selects the Pipeline Probe. A change preserves the old Pipeline.
    pub fn select_pipeline_probe(&mut self, probe: &str) -> Result<(), String> {
        self.pipeline_mut_required()?
            .select_probe(probe)
            .map_err(|error| error.to_string())
    }

    /// Acknowledges the Pipeline pre-flight checks.
    pub fn acknowledge_pipeline_preflight(&mut self, text: &str) -> Result<(), String> {
        self.pipeline_mut_required()?
            .acknowledge_preflight(text)
            .map_err(|error| error.to_string())
    }

    /// Starts the `./dev check` Pipeline step.
    pub fn run_pipeline_check(&mut self) -> Result<(), String> {
        if self.checker_running() {
            return Err("a probe-check Check_Child is already running".to_owned());
        }
        self.pipeline_mut_required()?
            .run_check()
            .map_err(|error| error.to_string())?;
        self.poll_pipeline()
    }

    /// Starts the `./dev test-probes` Pipeline step.
    pub fn run_pipeline_test_probes(&mut self) -> Result<(), String> {
        if self.checker_running() {
            return Err("a probe-check Check_Child is already running".to_owned());
        }
        self.pipeline_mut_required()?
            .run_test_probes()
            .map_err(|error| error.to_string())?;
        self.poll_pipeline()
    }

    /// Starts the dry-run `probe-run` Pipeline step.
    pub fn run_pipeline_dry_run(&mut self) -> Result<(), String> {
        if self.checker_running() {
            return Err("a probe-check Check_Child is already running".to_owned());
        }
        self.pipeline_mut_required()?
            .run_dry_run()
            .map_err(|error| error.to_string())?;
        self.poll_pipeline()
    }

    /// Records the Build_Mismatch confirmation from the latest dry-run result.
    pub fn confirm_pipeline_build_mismatch(&mut self, text: &str) -> Result<(), String> {
        self.pipeline_mut_required()?
            .confirm_build_mismatch(text)
            .map_err(|error| error.to_string())
    }

    /// Records the explicit real-run confirmation.
    pub fn confirm_pipeline_real_run(&mut self) -> Result<(), String> {
        self.pipeline_mut_required()?
            .confirm_real_run()
            .map_err(|error| error.to_string())
    }

    /// Starts the real `probe-run` after its explicit confirmation.
    pub fn run_pipeline_real(&mut self) -> Result<(), String> {
        if self.checker_running() {
            return Err("a probe-check Check_Child is already running".to_owned());
        }
        self.pipeline_mut_required()?
            .run_real()
            .map_err(|error| error.to_string())?;
        self.pending_pipeline_attach = None;
        self.poll_pipeline()
    }

    /// Requests cancellation of the current Check_Child.
    pub fn cancel_pipeline_attempt(&mut self) -> Result<(), String> {
        self.pipeline_mut_required()?
            .cancel()
            .map_err(|error| error.to_string())
    }

    /// Drains streamed Pipeline output for the UI.
    pub fn drain_pipeline_output(&mut self) -> Vec<crate::platform::OutputLine> {
        self.pipeline
            .as_mut()
            .map_or_else(Vec::new, PipelineController::drain_output)
    }

    /// Polls the Pipeline and, when a real run has passed, performs the
    /// metadata identity check, creates the Run_Record, and copies the
    /// Pipeline evidence into it.
    pub fn poll_pipeline(&mut self) -> Result<(), String> {
        let poll = {
            let pipeline = self.pipeline_mut_required()?;
            pipeline.poll().map_err(|error| error.to_string())?
        };
        if let Some(notice) = poll.notice {
            self.status_message = Some(notice);
        }
        if let Some(pass) = poll.real_run {
            self.pending_pipeline_attach = Some(pass.clone());
            if let Err(error) = self.attach_pipeline_run(&pass) {
                self.status_message = Some(error.clone());
                return Err(error);
            }
        }
        Ok(())
    }

    /// Retries a real-run attach that previously failed after validation.
    pub fn retry_pipeline_attach(&mut self) -> Result<(), String> {
        if self.pending_pipeline_attach.is_none() {
            self.pending_pipeline_attach = self
                .pipeline
                .as_ref()
                .and_then(PipelineController::pending_real_run_from_record);
        }
        let pass = self
            .pending_pipeline_attach
            .clone()
            .ok_or_else(|| "no validated real run is waiting to attach".to_owned())?;
        self.attach_pipeline_run(&pass)
    }

    fn pipeline_mut_required(&mut self) -> Result<&mut PipelineController, String> {
        self.pipeline.as_mut().ok_or_else(|| {
            self.pipeline_error
                .clone()
                .unwrap_or_else(|| "the Workbench Pipeline is unavailable".to_owned())
        })
    }

    fn attach_pipeline_run(&mut self, pass: &RealRunPass) -> Result<(), String> {
        let result = self.attach_pipeline_run_inner(pass);
        if let Err(reason) = &result
            && let Some(pipeline) = self.pipeline.as_mut()
        {
            let _ = pipeline.mark_run_record_failed(reason.clone());
        }
        result
    }

    #[allow(clippy::too_many_lines)]
    fn attach_pipeline_run_inner(&mut self, pass: &RealRunPass) -> Result<(), String> {
        self.catalog
            .refresh()
            .map_err(|error| format!("the new Session_Directory could not be read: {error}"))?;
        let entry = self
            .catalog
            .entries()
            .iter()
            .find(|entry| entry.directory_name == pass.plan.session_id)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "Session_Directory {} from the Runner_Result was not found under {}",
                    pass.plan.session_id,
                    self.catalog.output_root().display()
                )
            })?;
        let metadata_id = entry.session_id().ok_or_else(|| {
            format!(
                "session.json in {} has no valid session id; expected {}",
                pass.plan.session_dir, pass.plan.session_id
            )
        })?;
        if metadata_id != pass.plan.session_id || !entry.identity.metadata_matches_directory() {
            let reason = format!(
                "session identity mismatch: Runner_Result session id {}, Session_Directory {}, session.json session id {}",
                pass.plan.session_id, entry.directory_name, metadata_id
            );
            return Err(reason);
        }

        let probe = pass
            .result
            .probes
            .first()
            .cloned()
            .ok_or_else(|| "the Runner_Result has no Probe".to_owned())?;
        let mut checklist_names: Vec<String> = entry
            .compatible_checklists
            .iter()
            .filter(|checklist| checklist.probes.iter().any(|candidate| candidate == &probe))
            .map(|checklist| checklist.name.clone())
            .collect();
        checklist_names.sort();
        checklist_names.dedup();
        let checklist_name = match checklist_names.as_slice() {
            [only] => only.clone(),
            [] => {
                return Err(format!(
                    "no compatible Checklist_Definition covers Probe `{probe}`"
                ));
            }
            _ => {
                return Err(format!(
                    "more than one Checklist_Definition covers Probe `{probe}`; choose one explicitly"
                ));
            }
        };
        let loaded = self
            .library
            .find_for_probe(&checklist_name, &probe)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "Checklist_Definition `{checklist_name}` for Probe `{probe}` is missing or ambiguous"
                )
            })?;
        let attachment = self
            .catalog
            .attach(
                &entry,
                Some(&ChecklistSelection::for_probe(
                    checklist_name.clone(),
                    probe.clone(),
                )),
            )
            .map_err(|error| error.to_string())?;
        let safety_roots = {
            let base =
                SafetyRoots::load(&self.config.repo_root, entry.backup_dir()).map_err(|error| {
                    format!("write-safety checks could not be established: {error}")
                })?;
            if let Some(result_backup) = pass.plan.backup_dir.as_deref() {
                let mut roots = base.roots().to_vec();
                roots.push(result_backup.to_owned());
                let root_refs: Vec<&str> = roots.iter().map(String::as_str).collect();
                SafetyRoots::from_roots(&root_refs, None)
            } else {
                base
            }
        };
        let paths = SessionPaths::new(
            self.catalog.output_root(),
            &entry.directory_name,
            &safety_roots,
        )
        .map_err(|error| format!("Session_Directory was rejected: {error}"))?;

        let mut active = build_new_run(&paths, &entry, &loaded, attachment)?;
        let transfer = {
            let pipeline = self.pipeline.as_mut().ok_or_else(|| {
                self.pipeline_error
                    .clone()
                    .unwrap_or_else(|| "the Workbench Pipeline is unavailable".to_owned())
            })?;
            pipeline
                .complete_run_record(&paths, &mut active.record)
                .map_err(|error| error.to_string())?
        };
        let receipt = save_run(&mut active);
        if receipt.status != SaveStatus::Saved {
            let reason = receipt
                .error
                .clone()
                .unwrap_or_else(|| "the Run_Record could not be saved".to_owned());
            let _ = self
                .pipeline
                .as_mut()
                .map(|pipeline| pipeline.mark_run_record_failed(reason.clone()));
            return Err(reason);
        }
        active.last_save = Some(receipt);
        active.notice = Some(format!(
            "Attached to {} and copied the Pipeline record to {}.",
            pass.plan.session_id,
            transfer.copy_path.display()
        ));

        let mut tail = new_tail(&paths, &entry);
        let outcome = tail.poll_once();
        let catch_up = outcome.catch_up;
        self.tail_status = Some(outcome.status);
        active.tail = tail;
        self.selected_directory = Some(entry.directory_name.clone());
        self.draft = ChecklistDraft {
            checklist_name: Some(checklist_name),
            probe: Some(probe),
        };
        self.active_run = Some(active);
        self.run_review = None;
        self.recovery_review = None;
        self.pending_pipeline_attach = None;
        self.status_message = None;
        self.next_tail_poll = Some(Instant::now() + Duration::from_millis(TAIL_POLL_INTERVAL_MS));
        let run_id = self
            .active_run
            .as_ref()
            .map_or_else(String::new, |run| run.record.run_id.clone());
        if self.editor_run_id.as_deref() != Some(run_id.as_str()) {
            self.editors = EditorState::default();
            self.editor_run_id = Some(run_id);
        }
        self.screenshot_step = self.active_run.as_ref().map(|run| run.current_step.clone());
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        self.unsaved_screenshots.clear();
        self.reset_session_tracking();
        self.process_catch_up_records(catch_up);
        self.maybe_start_attach_checker();
        Ok(())
    }

    #[must_use]
    pub fn selected_directory(&self) -> Option<&str> {
        self.selected_directory.as_deref()
    }

    #[must_use]
    pub fn selected_entry(&self) -> Option<&SessionEntry> {
        let directory = self.selected_directory.as_deref()?;
        self.catalog
            .entries()
            .iter()
            .find(|entry| entry.directory_name == directory)
    }

    /// Display path for the selected session. It is never created or opened
    /// for writing by this method.
    #[must_use]
    pub fn selected_session_dir(&self) -> Option<String> {
        self.selected_entry()
            .map(|entry| self.catalog.entry_directory(entry).display().to_string())
    }

    #[must_use]
    pub fn draft(&self) -> &ChecklistDraft {
        &self.draft
    }

    #[must_use]
    pub fn active_run(&self) -> Option<&ActiveRun> {
        self.active_run.as_ref()
    }

    /// The current step's Observation_Summary, or `None` without an open run.
    #[must_use]
    pub fn observation_summary(&self) -> Option<ObservationSummaryView> {
        let run = self.active_run.as_ref()?;
        observation_summary::observation_summary_for_definition(
            &run.definition,
            &run.record,
            &run.current_step,
            !self.observation_summary_expanded,
        )
    }

    /// The Registration_Ledger rebuilt from the durable run annotations.
    ///
    /// The cached copy also retains in-session undo/reassign supersession
    /// history, which has no separate Run_Record field. Resume rebuilds current
    /// registrations and pending observations from the durable annotations.
    #[must_use]
    pub fn registration_ledger(&self) -> RegistrationLedger {
        if let Some(cached) = self.registration_cache.borrow().as_ref() {
            return cached.clone();
        }
        let ledger = self.build_registration_ledger();
        *self.registration_cache.borrow_mut() = Some(ledger.clone());
        ledger
    }

    /// Drops the cached ledger after an annotation change.
    pub fn invalidate_registration_cache(&self) {
        *self.registration_cache.borrow_mut() = None;
    }

    fn build_registration_ledger(&self) -> RegistrationLedger {
        let Some(run) = self.active_run.as_ref() else {
            return RegistrationLedger::new();
        };
        let mut current = Vec::new();
        for step in &run.record.steps {
            for annotation in &step.annotations {
                let selector = run.definition.selectors.get(&annotation.reference.selector);
                let grouped =
                    selector.is_some_and(|selector| selector.group != SelectorGroup::None);
                let mut registration = Registration::new(
                    annotation.id.clone(),
                    step.step_id.clone(),
                    annotation.reference.clone(),
                    annotation.provenance,
                    registration_rule_from_label(annotation.rule.as_deref()),
                    annotation
                        .revisions
                        .last()
                        .map_or_else(String::new, |revision| revision.at.clone()),
                )
                .with_grouped(grouped);
                if grouped {
                    registration
                        .via_marker
                        .clone_from(&annotation.reference.marker);
                }
                registration.revisions = Self::registration_revisions(annotation);
                current.push(registration);
            }
        }
        RegistrationLedger::from_parts(
            current,
            run.record.superseded_registrations.clone(),
            run.record.pending_observations.clone(),
        )
    }

    /// Rebuilds registration step revisions from the durable annotation
    /// revision list. Auto-registration creation entries use a different JSON
    /// shape and are skipped.
    fn registration_revisions(annotation: &companion_run::Annotation) -> Vec<RegistrationRevision> {
        annotation
            .revisions
            .iter()
            .filter_map(|revision| {
                let previous = revision
                    .previous
                    .get("registration_step")
                    .and_then(Value::as_str)?
                    .to_owned();
                let new = revision
                    .new
                    .get("registration_step")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Some(RegistrationRevision::new(
                    revision.at.clone(),
                    previous,
                    new,
                    revision.reason.clone(),
                    revision.provenance.unwrap_or_default(),
                ))
            })
            .collect()
    }

    /// Whether the Observation_Summary is expanded.
    #[must_use]
    pub const fn observation_summary_expanded(&self) -> bool {
        self.observation_summary_expanded
    }

    /// Expands or collapses the Observation_Summary.
    pub fn set_observation_summary_expanded(&mut self, expanded: bool) {
        self.observation_summary_expanded = expanded;
    }

    /// Toggles the Observation_Summary between its one-line and full forms.
    pub fn toggle_observation_summary(&mut self) {
        self.observation_summary_expanded = !self.observation_summary_expanded;
    }

    /// Whether the inline session details are expanded.
    #[must_use]
    pub const fn status_details_expanded(&self) -> bool {
        self.status_details_expanded
    }

    /// Expands or collapses the status bar's inline session details.
    pub fn set_status_details_expanded(&mut self, expanded: bool) {
        self.status_details_expanded = expanded;
    }

    /// The selected tab for the below-720-point single-column layout.
    #[must_use]
    pub const fn narrow_tab(&self) -> crate::ui::WorkbenchTab {
        self.narrow_tab
    }

    /// Selects the visible tab in the single-column layout.
    pub fn set_narrow_tab(&mut self, tab: crate::ui::WorkbenchTab) {
        self.narrow_tab = tab;
    }

    /// Current injected clock value used by the status bar.
    #[must_use]
    pub fn status_clock_now_unix_ms(&self) -> u64 {
        self.pipeline_clock.now().unix_ms
    }

    /// Builds the status bar for the current clock value.
    #[must_use]
    pub fn status_bar_view(&self) -> StatusBarView {
        self.status_bar_view_at(self.status_clock_now_unix_ms())
    }

    /// Builds the status bar with an explicit clock sample.
    #[must_use]
    pub fn status_bar_view_at(&self, now_unix_ms: u64) -> StatusBarView {
        status_bar::status_bar_view(self, now_unix_ms)
    }

    /// Mutable access for the task-specific editors. Navigation callers should
    /// still use [`Self::navigate_to_step`] so the current step is persisted.
    pub fn active_run_mut(&mut self) -> Option<&mut ActiveRun> {
        self.active_run.as_mut()
    }

    #[must_use]
    pub fn editors(&self) -> &EditorState {
        &self.editors
    }

    pub fn editors_mut(&mut self) -> &mut EditorState {
        &mut self.editors
    }

    #[must_use]
    pub fn has_unsaved_editor_changes(&self) -> bool {
        self.editors.has_unsaved_changes()
    }

    pub fn set_window_input_state(&mut self, focused: bool, text_input_active: bool) {
        self.companion_focused = focused;
        self.text_input_active = text_input_active;
    }

    #[must_use]
    pub fn annotation_dialog(&self) -> Option<AnnotationDialog> {
        self.editors.annotation.clone()
    }

    /// Returns and clears the one-shot request to focus the first control of
    /// a newly opened annotation dialog.
    pub fn take_annotation_dialog_focus_request(&mut self) -> bool {
        let pending = self.annotation_dialog_focus_pending;
        self.annotation_dialog_focus_pending = false;
        pending
    }

    #[must_use]
    pub fn tail_status(&self) -> Option<&TailStatusReport> {
        self.tail_status.as_ref()
    }

    /// Builds the live log/integrity view from the real tail state. Returns
    /// `None` until a checklist run is open.
    #[must_use]
    pub fn live_log_view(&self) -> Option<LiveLogView> {
        let run = self.active_run.as_ref()?;
        let status = self
            .tail_status
            .clone()
            .unwrap_or_else(|| run.tail.tail().status_report());
        Some(LiveLogView::new_with_context(
            run.tail.tail(),
            &status,
            &run.log_view,
            Some(&run.definition),
            Some(run.record.probe.as_str()),
            self.probe_check_command(),
            Some(run.current_step.as_str()),
        ))
    }

    /// The exact documented `probe-check` command for the selected
    /// `session.jsonl`. This is display/copy text only; it is never executed.
    #[must_use]
    pub fn probe_check_command(&self) -> Option<String> {
        let entry = self.selected_entry()?;
        let log_path = self.catalog.entry_directory(entry).join("session.jsonl");
        Some(probe_check_command(&self.config.repo_root, &log_path))
    }

    /// Pauses or resumes only the displayed log position/count. The underlying
    /// read continues and every parsed record remains in the tail.
    pub fn set_log_paused(&mut self, paused: bool) {
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        let total = run.tail.tail().records().len();
        run.tail.set_paused(paused);
        run.log_view.set_paused(paused, total);
        self.tail_status = Some(run.tail.tail().status_report());
    }

    pub fn toggle_log_pause(&mut self) {
        let paused = self
            .active_run
            .as_ref()
            .is_some_and(|run| run.log_view.is_paused());
        self.set_log_paused(!paused);
    }

    /// Records the user's scroll position without moving it. New records
    /// arriving while scrolled away only raise the indicator.
    pub fn set_log_following(&mut self, at_bottom: bool) {
        if let Some(run) = self.active_run.as_mut() {
            run.log_view.set_following(at_bottom);
        }
    }

    /// Records the real rendered scroll offset for reading-position checks.
    pub fn set_log_scroll_y(&mut self, scroll_y: f32) {
        if let Some(run) = self.active_run.as_mut() {
            run.log_view.set_scroll_y(scroll_y);
        }
    }

    /// Explicit action for the `new observations available` indicator.
    pub fn show_latest_log_records(&mut self) {
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        let total = run.tail.tail().records().len();
        run.tail.set_paused(false);
        run.log_view.show_latest(total);
        self.tail_status = Some(run.tail.tail().status_report());
    }

    #[must_use]
    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    pub fn set_status_message(&mut self, message: impl Into<String>) {
        self.status_message = Some(message.into());
    }

    #[must_use]
    pub fn save_status_text(&self) -> Option<String> {
        let run = self.active_run.as_ref()?;
        let base = run.save_status_text();
        if self.editors.has_unsaved_changes() {
            if base.contains("UNSAVED") {
                Some(base)
            } else {
                Some(format!("{base}; UNSAVED editor changes"))
            }
        } else {
            Some(base)
        }
    }

    #[must_use]
    pub fn active_notice(&self) -> Option<&str> {
        self.active_run.as_ref()?.notice.as_deref()
    }

    // ------------------------------------------------------------------
    // Accessibility model (task 10.5)
    // ------------------------------------------------------------------

    /// Builds the pure accessibility input for the current app state.
    #[allow(clippy::too_many_lines)]
    #[must_use]
    pub fn accessibility_view_state(&self) -> AccessibleViewState {
        let mut state = AccessibleViewState {
            has_session: self.selected_entry().is_some(),
            session_count: self.catalog.entries().len(),
            needs_probe_choice: self.eligible_probes_for_draft().len() > 1,
            has_review: self.run_review.is_some(),
            has_recovery: self.recovery_review.is_some(),
            ..AccessibleViewState::default()
        };
        let Some(run) = &self.active_run else {
            return state;
        };
        state.has_run = true;
        state.step_count = run.definition.steps.len();
        state.has_pending_observations = run.log_view.pending_new() > 0;
        state.annotation_actions = AppLocalKeys::from_definition(&run.definition)
            .bindings()
            .actions()
            .iter()
            .map(|action| {
                AccessibleAction::new(
                    action.id.clone(),
                    action.accessible_name(),
                    action.scope_text(),
                )
            })
            .collect();
        if let Some(step) = run
            .definition
            .steps
            .iter()
            .find(|step| step.id == run.current_step)
        {
            state.fields = step
                .fields
                .iter()
                .map(|field| {
                    AccessibleField::new(field.id.clone(), field.label.clone())
                        .required(field.required)
                        .multiline(
                            field.field_type == iss_logic::companion_checklist::FieldType::Text,
                        )
                        .has_unit(field.unit.is_some())
                })
                .collect();
            state.cross_checks = step
                .cross_checks
                .iter()
                .map(|prompt| prompt.id.clone())
                .collect();
            state.screenshot_prompts = step
                .screenshots
                .iter()
                .map(|prompt| prompt.id.clone())
                .collect();
            state.has_anomalies = true;
            state.has_revisions = true;
            if let Some(step_run) = run.record.step(&step.id) {
                state.has_saved_screenshots = !step_run.screenshots.is_empty();
                for annotation in &step_run.annotations {
                    state.extra_controls.push(AccessibleControl::new(
                        format!("edit-annotation-{}", annotation.id),
                        companion_view::ControlRole::Button,
                        format!("Edit annotation {}", annotation.label),
                    ));
                }
                for screenshot in &step_run.screenshots {
                    state.extra_controls.push(AccessibleControl::new(
                        format!("saved-screenshot-{}-caption", screenshot.id),
                        companion_view::ControlRole::MultilineTextInput,
                        format!("Caption for screenshot {}", screenshot.id),
                    ));
                    state.extra_controls.push(AccessibleControl::new(
                        format!("saved-screenshot-{}-save", screenshot.id),
                        companion_view::ControlRole::Button,
                        format!("Save caption for screenshot {}", screenshot.id),
                    ));
                }
            }
        }
        for failure in self.screenshot_retries.values() {
            state.extra_controls.push(AccessibleControl::new(
                format!("retry-screenshot-{}", failure.failure_id),
                companion_view::ControlRole::Button,
                format!("Retry screenshot {}", failure.failure_id),
            ));
        }
        state.dialog = self.editors.annotation.as_ref().map(|dialog| {
            let mut controls = vec![AccessibleControl::new(
                "annotation-label",
                companion_view::ControlRole::TextInput,
                "Annotation label",
            )];
            for (index, candidate) in dialog.candidates.iter().enumerate() {
                controls.push(AccessibleControl::new(
                    format!("annotation-candidate-{index}"),
                    companion_view::ControlRole::RadioButton,
                    format!(
                        "Annotation candidate {}: {}",
                        index + 1,
                        candidate.reference_text()
                    ),
                ));
            }
            controls.push(AccessibleControl::new(
                "annotation-confirm",
                companion_view::ControlRole::Button,
                "Confirm annotation",
            ));
            controls.push(AccessibleControl::new(
                "annotation-unresolved",
                companion_view::ControlRole::Button,
                "Leave association unresolved",
            ));
            controls.push(AccessibleControl::new(
                "annotation-cancel",
                companion_view::ControlRole::Button,
                "Cancel",
            ));
            let title = match &dialog.mode {
                AnnotationDialogMode::Create => "Confirm annotation",
                AnnotationDialogMode::Edit { .. } => "Revise annotation",
            };
            AccessibleDialog::new("annotation-dialog", title, controls)
        });
        state
    }

    /// The pure accessible controls, focus order, statuses, and required
    /// no-hover elements for the current view.
    #[must_use]
    pub fn accessibility_view(&self) -> AccessibleView {
        AccessibleView::new(&self.accessibility_view_state())
    }

    #[must_use]
    pub fn accessible_controls(&self) -> Vec<AccessibleControl> {
        self.accessibility_view().controls
    }

    #[must_use]
    pub fn focus_order(&self) -> FocusOrder {
        self.accessibility_view().focus_order
    }

    #[must_use]
    pub fn required_view_elements(&self) -> Vec<RequiredElement> {
        companion_view::required_elements()
    }

    /// Non-color status text for the session, log, save, and current step.
    #[must_use]
    pub fn status_texts(&self) -> Vec<StatusText> {
        let mut statuses = Vec::new();
        statuses.push(self.tail_status.as_ref().map_or_else(
            || StatusText::info("Session_Log not attached"),
            |report| StatusText::from_tail_status(report.status),
        ));
        if let Some(run) = &self.active_run {
            statuses.push(run.last_save.as_ref().map_or_else(
                || StatusText::info("Run_Record not yet saved"),
                |receipt| StatusText::from_save_status(receipt.status),
            ));
            if let Some(step) = run.record.step(&run.current_step) {
                statuses.push(StatusText::from_completion(step.status));
            } else {
                statuses.push(StatusText::from_completion(CompletionStatus::NotStarted));
            }
            if run.is_read_only() {
                statuses.push(StatusText::info(format!(
                    "{} mode",
                    run.access.mode.as_str()
                )));
            }
        } else {
            statuses.push(StatusText::info("no checklist run open"));
        }
        statuses
    }

    /// Verifies the accessibility invariants used by the headless checks.
    pub fn validate_accessibility(&self) -> Result<(), Vec<String>> {
        let view = self.accessibility_view();
        let mut errors = Vec::new();
        for control in &view.controls {
            errors.extend(control.validation_errors());
        }
        if !view.all_controls_have_names() {
            errors.push("an interactive control has an empty accessible name".to_owned());
        }
        if !view.focus_reaches_every_control() {
            errors.push(
                "the logical focus order does not cover every control exactly once".to_owned(),
            );
        }
        if !view.focus_order.dialog_is_contained() {
            errors.push("dialog focus is not contained".to_owned());
        }
        if !view.statuses_are_color_independent() {
            errors.push("a status relies on color alone".to_owned());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    // ------------------------------------------------------------------
    // Window placement (task 10.5)
    // ------------------------------------------------------------------

    #[must_use]
    pub fn monitor_work_areas(&self) -> &[MonitorWorkArea] {
        &self.monitor_work_areas
    }

    /// Replaces monitor geometry with test-provided work areas.
    pub fn set_monitor_work_areas(&mut self, work_areas: Vec<MonitorWorkArea>) {
        self.monitor_work_areas = work_areas;
        self.monitor_work_areas_injected = true;
        self.placement_run_id = None;
        self.placement_restore_pending = false;
        self.placement_target = None;
        self.placement_wait_frames = 0;
    }

    /// Reads monitor geometry from an injected source.
    pub fn set_monitor_geometry<G: MonitorGeometry>(&mut self, geometry: &G) {
        self.set_monitor_work_areas(geometry.work_areas());
    }

    /// Refreshes real Windows monitor work areas unless a test supplied them.
    fn refresh_monitor_work_areas(&mut self) {
        if self.monitor_work_areas_injected {
            return;
        }
        #[cfg(windows)]
        {
            let work_areas = crate::platform::WindowsMonitorGeometry.work_areas();
            if !work_areas.is_empty() {
                self.monitor_work_areas = work_areas;
            }
        }
    }

    /// The placement decision for the active run, without applying it.
    #[must_use]
    pub fn placement_decision(&self) -> Option<PlacementDecision> {
        let run = self.active_run.as_ref()?;
        Some(companion_view::visible_placement(
            run.record.ui_placement.as_ref(),
            &self.monitor_work_areas,
        ))
    }

    /// Applies the saved placement to the active run, or centers on the
    /// primary work area when the saved rectangle is not usable.
    pub fn restore_window_placement(&mut self) -> Option<PlacementDecision> {
        self.refresh_monitor_work_areas();
        let decision = self.placement_decision()?;
        let run_id = self.active_run.as_ref()?.record.run_id.clone();
        self.placement_run_id = Some(run_id);
        self.placement_restore_pending = true;
        self.placement_wait_frames = 0;
        self.placement_target = Some(decision.clone());
        Some(decision)
    }

    /// Saves the window rectangle in the active `Run_Record`. Returns false
    /// when there is no run, the run is read-only, or the value is unchanged.
    pub fn save_ui_placement(&mut self, placement: iss_logic::companion_run::UiPlacement) -> bool {
        let Some(run) = self.active_run.as_mut() else {
            return false;
        };
        if run.is_read_only() || run.record.ui_placement.as_ref() == Some(&placement) {
            return false;
        }
        run.record.ui_placement = Some(placement);
        let receipt = save_run(run);
        let saved = receipt.status == SaveStatus::Saved;
        run.last_save = Some(receipt);
        saved
    }

    #[must_use]
    pub fn saved_ui_placement(&self) -> Option<&iss_logic::companion_run::UiPlacement> {
        self.active_run.as_ref()?.record.ui_placement.as_ref()
    }

    /// Applies pending placement restoration and captures user moves/resizes
    /// into the active `Run_Record`. Called once per egui frame.
    pub fn sync_window_placement(&mut self, ctx: &egui::Context) {
        let Some(run_id) = self
            .active_run
            .as_ref()
            .map(|run| run.record.run_id.clone())
        else {
            self.placement_run_id = None;
            self.placement_restore_pending = false;
            self.placement_target = None;
            return;
        };
        if self.placement_run_id.as_deref() != Some(run_id.as_str()) {
            if let Some(decision) = self.restore_window_placement() {
                send_placement_command(ctx, &decision);
            }
            return;
        }
        if self.placement_restore_pending {
            self.placement_wait_frames = self.placement_wait_frames.saturating_add(1);
            if self.placement_wait_frames > 8 {
                self.placement_restore_pending = false;
                self.placement_target = None;
            } else {
                return;
            }
        }
        let Some(placement) = self.capture_ui_placement(ctx) else {
            return;
        };
        let _ = self.save_ui_placement(placement);
    }

    #[allow(clippy::cast_possible_truncation)]
    fn capture_ui_placement(
        &self,
        ctx: &egui::Context,
    ) -> Option<iss_logic::companion_run::UiPlacement> {
        let outer = ctx.input(|input| input.viewport().outer_rect)?;
        let scale = ctx.pixels_per_point();
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let rect = [
            (outer.min.x * scale).round() as i32,
            (outer.min.y * scale).round() as i32,
            (outer.width() * scale).round().max(1.0) as i32,
            (outer.height() * scale).round().max(1.0) as i32,
        ];
        let monitor = self
            .monitor_work_areas
            .iter()
            .find(|monitor| monitor.contains_rect(rect))
            .or_else(|| {
                self.monitor_work_areas
                    .iter()
                    .find(|monitor| monitor.is_usable())
            })?;
        Some(iss_logic::companion_run::UiPlacement::new(
            monitor.device_name.clone(),
            monitor.work_area,
            rect,
        ))
    }

    /// Selects a session for review. This does not open a `Run_Record`.
    pub fn select_session(&mut self, directory_name: &str) -> Result<(), String> {
        let entry = self
            .catalog
            .entries()
            .iter()
            .find(|entry| entry.directory_name == directory_name)
            .cloned()
            .ok_or_else(|| format!("session `{directory_name}` is not in the catalog"))?;
        if self.selected_directory.as_deref() != Some(directory_name) {
            self.active_run = None;
            self.tail_status = None;
            self.next_tail_poll = None;
            self.editors = EditorState::default();
            self.editor_run_id = None;
            self.screenshot_step = None;
            self.screenshot_prompt = None;
            self.screenshot_reference = None;
            self.screenshot_retries.clear();
            self.screenshot_previews.clear();
            self.screenshot_error = None;
            self.unsaved_screenshots.clear();
        }
        self.selected_directory = Some(directory_name.to_owned());
        self.draft = default_draft(&entry);
        self.status_message = None;
        Ok(())
    }

    pub fn refresh_catalog(&mut self) {
        match self.catalog.refresh() {
            Ok(()) => {
                if let Some(selected) = self.selected_directory.clone()
                    && self.selected_entry().is_none()
                {
                    self.selected_directory = None;
                    self.active_run = None;
                    self.tail_status = None;
                    self.status_message = Some(format!(
                        "session `{selected}` is no longer available; its evidence was not deleted"
                    ));
                }
            }
            Err(error) => self.status_message = Some(error.to_string()),
        }
    }

    /// Runs the native picker only from an explicit user action.
    pub fn pick_session_directory(&mut self) {
        match self.catalog.pick_session_directory_with_rfd() {
            crate::session_io::DirectorySelection::Selected(entry) => {
                if let Err(error) = self.select_session(&entry.directory_name) {
                    self.status_message = Some(error);
                }
            }
            crate::session_io::DirectorySelection::Rejected(error) => {
                self.status_message = Some(format!("{}: {}", error.path, error.reason));
            }
            crate::session_io::DirectorySelection::Cancelled => {}
        }
    }

    /// Records the user's compatible checklist choice. Multi-Probe sessions
    /// still require an explicit choice even when only one definition matches.
    pub fn set_checklist_choice(&mut self, name: &str) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        if !entry
            .compatible_checklists
            .iter()
            .any(|checklist| checklist.name == name)
        {
            self.status_message = Some(format!(
                "checklist `{name}` is not compatible with this session"
            ));
            return;
        }
        self.draft.checklist_name = Some(name.to_owned());
        let eligible = eligible_probes(&entry, name);
        self.draft.probe = if eligible.len() == 1 {
            eligible.first().cloned()
        } else if entry.loaded_probes.len() == 1 {
            entry.loaded_probes.first().cloned()
        } else {
            None
        };
        self.status_message = None;
    }

    /// Records the Probe context for a checklist that covers multiple loaded
    /// Probes.
    pub fn set_probe_choice(&mut self, probe: &str) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let Some(name) = self.draft.checklist_name.clone() else {
            self.status_message = Some("select a compatible checklist first".to_owned());
            return;
        };
        if eligible_probes(entry, &name)
            .iter()
            .any(|eligible| eligible == probe)
        {
            self.draft.probe = Some(probe.to_owned());
            self.status_message = None;
        } else {
            self.status_message = Some(format!(
                "Probe `{probe}` is not covered by checklist `{name}`"
            ));
        }
    }

    #[must_use]
    pub fn eligible_probes_for_draft(&self) -> Vec<String> {
        let Some(entry) = self.selected_entry() else {
            return Vec::new();
        };
        let Some(name) = self.draft.checklist_name.as_deref() else {
            return Vec::new();
        };
        eligible_probes(entry, name)
    }

    #[must_use]
    pub fn draft_ready(&self) -> bool {
        self.draft.checklist_name.is_some()
            && (self.draft.probe.is_some() || self.eligible_probes_for_draft().len() == 1)
    }

    /// Explicitly opens or resumes the selected run.
    pub fn open_selected_run(&mut self) {
        if let Err(error) = self.try_open_selected_run() {
            self.status_message = Some(error);
        }
    }

    /// Testable form of [`Self::open_selected_run`].
    #[allow(clippy::too_many_lines)]
    pub fn try_open_selected_run(&mut self) -> Result<(), String> {
        let entry = self
            .selected_entry()
            .cloned()
            .ok_or_else(|| "select a session first".to_owned())?;
        if entry.state.is_read_only() {
            return Err(format!(
                "session state `{}` is read-only; no new Run_Record can be opened",
                entry.state.as_str()
            ));
        }
        let checklist_name = self
            .draft
            .checklist_name
            .clone()
            .ok_or_else(|| "select a compatible checklist first".to_owned())?;
        let eligible = eligible_probes(&entry, &checklist_name);
        let probe = match self.draft.probe.clone() {
            Some(probe) if eligible.iter().any(|candidate| candidate == &probe) => probe,
            Some(probe) => {
                return Err(format!(
                    "Probe `{probe}` is not covered by checklist `{checklist_name}`"
                ));
            }
            None => match eligible.as_slice() {
                [only] => only.clone(),
                [] => {
                    return Err(format!(
                        "checklist `{checklist_name}` covers no loaded Probe"
                    ));
                }
                _ => {
                    return Err(format!(
                        "choose a Probe context for checklist `{checklist_name}`: {}",
                        eligible.join(", ")
                    ));
                }
            },
        };

        let attachment = self
            .catalog
            .attach(
                &entry,
                Some(&ChecklistSelection::for_probe(
                    checklist_name.clone(),
                    probe.clone(),
                )),
            )
            .map_err(|error| error.to_string())?;
        let loaded = self
            .library
            .find_for_probe(&checklist_name, &probe)
            .cloned()
            .ok_or_else(|| {
                format!("checklist `{checklist_name}` for Probe `{probe}` is missing or ambiguous")
            })?;
        let safety_roots = SafetyRoots::load(&self.config.repo_root, entry.backup_dir())
            .map_err(|error| format!("write-safety checks could not be established: {error}"))?;
        let paths = SessionPaths::new(
            self.catalog.output_root(),
            &entry.directory_name,
            &safety_roots,
        )
        .map_err(|error| format!("Session_Directory was rejected: {error}"))?;

        let mut active = match find_resume_run(&paths, &loaded.identity, &probe, &loaded)? {
            ResumeLookup::Exact(existing) => {
                resume_run(existing, &entry, &loaded, attachment.clone())?
            }
            ResumeLookup::Review(review) => {
                let run_id = review.record.run_id.clone();
                self.active_run = None;
                self.run_review = Some(review);
                self.status_message = Some(format!(
                    "run `{run_id}` is preserved for read-only review or explicit migration"
                ));
                return Ok(());
            }
            ResumeLookup::Recovery(recovery) => {
                let run_id = recovery.run_id.clone();
                self.active_run = None;
                self.recovery_review = Some(recovery);
                self.status_message = Some(format!(
                    "run `{run_id}` requires explicit recovery confirmation"
                ));
                return Ok(());
            }
            ResumeLookup::None => new_run(&paths, &entry, &loaded, attachment.clone())?,
        };
        if attachment.mode == AttachmentMode::IntegrityGap {
            active.notice = Some(format!(
                "Session header integrity gap; this run can only be recorded as an integrity gap. {}",
                active.notice.as_deref().unwrap_or_default()
            ));
        }
        let mut tail = new_tail(&paths, &entry);
        let outcome = tail.poll_once();
        let catch_up = outcome.catch_up;
        self.tail_status = Some(outcome.status);
        active.tail = tail;
        let run_id = active.record.run_id.clone();
        if self.editor_run_id.as_deref() != Some(run_id.as_str()) {
            self.editors = EditorState::default();
            self.editor_run_id = Some(run_id);
        }
        self.active_run = Some(active);
        self.run_review = None;
        self.recovery_review = None;
        self.reset_session_tracking();
        self.process_catch_up_records(catch_up);
        self.screenshot_step = Some(
            self.active_run
                .as_ref()
                .map_or_else(String::new, |run| run.current_step.clone()),
        );
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        self.draft.checklist_name = Some(checklist_name);
        self.draft.probe = Some(probe);
        self.status_message = None;
        self.next_tail_poll = Some(Instant::now() + Duration::from_millis(TAIL_POLL_INTERVAL_MS));
        self.maybe_start_attach_checker();
        Ok(())
    }

    /// Explicit navigation. It changes only the current step and persists that
    /// choice; it never changes a step's `Completion_Status`.
    pub fn navigate_to_step(&mut self, step_id: &str) -> Result<(), String> {
        let navigation_at = self.pipeline_clock.now().text;
        let Some(run) = self.active_run.as_mut() else {
            return Err("no checklist run is open".to_owned());
        };
        if !run.definition.steps.iter().any(|step| step.id == step_id) {
            return Err(format!("step `{step_id}` is not in the active checklist"));
        }
        let changed = run.current_step != step_id;
        step_id.clone_into(&mut run.current_step);
        run.record.set_current_step(step_id);
        run.record.ensure_step(step_id);
        self.screenshot_step = Some(step_id.to_owned());
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        if run.is_read_only() {
            self.status_message = Some(format!(
                "read-only review: step `{step_id}` selected without writing the Run_Record"
            ));
            return Ok(());
        }
        if changed {
            run.record
                .navigation_history
                .push(NavigationEntry::new(navigation_at, step_id));
        }
        let receipt = save_run(run);
        let saved = receipt.status == SaveStatus::Saved;
        run.last_save = Some(receipt);
        if saved {
            self.status_message = None;
        } else {
            self.status_message = Some(run.save_status_text());
        }
        Ok(())
    }

    pub fn previous_step(&mut self) -> Result<(), String> {
        let target = self.adjacent_step(-1)?;
        self.navigate_to_step(&target)
    }

    pub fn next_step(&mut self) -> Result<(), String> {
        let target = self.adjacent_step(1)?;
        self.navigate_to_step(&target)
    }

    fn adjacent_step(&self, delta: isize) -> Result<String, String> {
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        let index = run
            .definition
            .steps
            .iter()
            .position(|step| step.id == run.current_step)
            .ok_or_else(|| "the current step is not in the active checklist".to_owned())?;
        let target = index
            .checked_add_signed(delta)
            .filter(|target| *target < run.definition.steps.len())
            .ok_or_else(|| "there is no adjacent step in that direction".to_owned())?;
        Ok(run.definition.steps[target].id.clone())
    }

    #[must_use]
    pub fn current_step_view(&self) -> Option<CurrentStepView> {
        let run = self.active_run.as_ref()?;
        CurrentStepView::new(
            &run.definition,
            &run.record,
            run.tail.tail().records(),
            &run.current_step,
            Some(run.record.probe.as_str()),
        )
    }

    #[must_use]
    pub fn step_rows(&self) -> Vec<StepRow> {
        self.active_run.as_ref().map_or_else(Vec::new, |run| {
            step_rows(&run.definition, &run.record, &run.current_step)
        })
    }

    /// Polls the read-only tail once and updates integrity display only.
    /// New records update the live view's pending/scroll state; they never
    /// change steps, annotations, focus, or an editor value.
    pub fn poll_tail_now(&mut self) {
        let now_unix_ms = self.pipeline_clock.now().unix_ms;
        let (new_records, catch_up, bytes_read) = {
            let Some(run) = self.active_run.as_mut() else {
                self.tail_status = None;
                return;
            };
            let before = run.tail.tail().records().len();
            let outcome = run.tail.poll_once();
            let after = run.tail.tail().records().len();
            run.log_view
                .observe_new_records(after.saturating_sub(before));
            run.record.session_evidence.integrity =
                SessionIntegrityState::from_tail(&run.tail.tail().integrity());
            let records = outcome.records().cloned().collect::<Vec<_>>();
            self.tail_status = Some(outcome.status);
            (records, outcome.catch_up, outcome.bytes_read)
        };
        if bytes_read > 0 {
            self.last_log_bytes_unix_ms = Some(now_unix_ms);
        }
        if !new_records.is_empty() {
            let source = if catch_up {
                RecordSource::Backlog
            } else {
                RecordSource::Live
            };
            self.auto_register_records(&new_records, source);
        }
        self.maybe_start_attach_checker();
        self.poll_session_end_at(now_unix_ms);
    }

    /// Restarts the tail read generation and treats the next batch as Backlog.
    pub fn rescan_tail_now(&mut self) {
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        let _ = run.tail.rescan();
        self.poll_tail_now();
    }

    fn reset_session_tracking(&mut self) {
        self.record_sources.clear();
        self.invalidate_registration_cache();
        self.last_log_bytes_unix_ms = None;
        self.session_end_handled = false;
        self.attach_checker_started = false;
        self.attach_closed = false;
        self.checker_run = None;
        self.checker_notice = None;
        self.game_launch_handle = None;
        self.game_launch_error = None;
        self.preflight_draft = PreflightDraft::default();
    }

    fn process_catch_up_records(&mut self, catch_up: bool) {
        if !catch_up {
            return;
        }
        let records = self
            .active_run
            .as_ref()
            .map_or_else(Vec::new, |run| run.tail.tail().records().to_vec());
        self.attach_closed = self
            .active_run
            .as_ref()
            .is_some_and(|run| run.tail.tail().closed());
        if records.is_empty() {
            return;
        }
        let now = self.pipeline_clock.now().unix_ms;
        self.last_log_bytes_unix_ms = Some(now);
        self.auto_register_records(&records, RecordSource::Backlog);
    }

    /// Records the Live/Backlog source of a Session_Log sequence number.
    #[must_use]
    pub fn record_source(&self, seq: u64) -> Option<RecordSource> {
        self.record_sources.get(&seq).copied()
    }

    /// Every record classified so far, for review and tests.
    #[must_use]
    pub fn record_sources(&self) -> &BTreeMap<u64, RecordSource> {
        &self.record_sources
    }

    #[allow(clippy::too_many_lines)]
    fn auto_register_records(&mut self, records: &[Record], source: RecordSource) {
        for record in records {
            self.record_sources.insert(record.seq, source);
        }
        let mut ledger = self.registration_ledger();
        let at = self.pipeline_clock.now().text;
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        if run.is_read_only() {
            return;
        }
        let mut changed = false;

        for registrable in registration_candidates(run) {
            if !registrable.is_complete() {
                continue;
            }
            let key = ObservationKey::from_reference(registrable.reference());
            if ledger
                .registrations()
                .iter()
                .any(|registration| registration.observation_key() == key)
                || ledger
                    .pending()
                    .iter()
                    .any(|pending| ObservationKey::from_reference(&pending.reference) == key)
            {
                continue;
            }
            let current_step = run
                .definition
                .steps
                .iter()
                .find(|step| step.id == run.current_step);
            let state = StepState {
                writable: !run.is_read_only(),
                complete: run.record.step(&run.current_step).is_some_and(|step| {
                    matches!(
                        step.status,
                        CompletionStatus::Complete
                            | CompletionStatus::CompleteWithGaps
                            | CompletionStatus::NotCovered
                            | CompletionStatus::Blocked
                    )
                }),
            };
            let current = current_step.map(|step| CurrentStep::with_state(step, state));
            let decision = workbench_registration::classify(
                current,
                &registrable,
                &run.definition,
                &ledger,
                source,
            );
            let suggested = workbench_registration::suggested_step(
                &run.current_step,
                &registrable,
                &run.definition,
                &ledger,
            );
            match decision {
                AutoDecision::Register { step, rule } => {
                    let grouped = registrable_group(run, &registrable);
                    let id = next_registration_id(&run.record);
                    let mut registration = Registration::auto_registered(
                        id.clone(),
                        step.clone(),
                        registrable.to_reference(),
                        rule,
                        at.clone(),
                    )
                    .with_grouped(grouped);
                    if grouped {
                        registration
                            .via_marker
                            .clone_from(&registrable.reference().marker);
                    }
                    if ledger.insert(registration) {
                        let label = registration_label(&run.definition, &registrable);
                        let mut annotation = companion_run::Annotation::new(
                            id,
                            label,
                            registrable.into_reference(),
                        )
                        .with_provenance(
                            iss_logic::companion_run::RegistrationProvenance::AutoRegistered,
                        )
                        .with_rule(rule.as_str());
                        annotation.revisions.push(Revision::new(
                            at.clone(),
                            Value::Null,
                            json!({
                                "step": step,
                                "rule": rule.as_str(),
                                "source": "auto-registered",
                            }),
                        ));
                        run.record.ensure_step(&step).add_annotation(annotation);
                        changed = true;
                    }
                }
                AutoDecision::Pending { reason } => {
                    if ledger.record_pending(&registrable, reason, suggested) {
                        changed = true;
                    }
                }
            }
        }

        run.record.pending_observations.clone_from(&ledger.pending);
        *self.registration_cache.borrow_mut() = Some(ledger);
        if changed {
            let receipt = save_run(run);
            let saved = receipt.status == SaveStatus::Saved;
            run.last_save = Some(receipt);
            if !saved {
                self.status_message = Some(run.save_status_text());
            }
        }
    }

    /// All Pending_Observations for the current-step view.
    #[must_use]
    pub fn pending_observations(&self) -> Vec<companion_run::PendingObservation> {
        self.registration_ledger().pending
    }

    /// Pending_Observations with their Live/Backlog source label.
    #[must_use]
    pub fn pending_observation_views(&self) -> Vec<PendingObservationView> {
        self.pending_observations()
            .into_iter()
            .map(|pending| PendingObservationView {
                source_label: if pending.backlog {
                    "Backlog (observed before the Workbench attached)".to_owned()
                } else {
                    "Live".to_owned()
                },
                reference: pending.reference,
                reason: pending.reason,
                suggested_step: pending.suggested_step,
                backlog: pending.backlog,
            })
            .collect()
    }

    /// Assigns a Pending_Observation to a user-chosen step.
    pub fn assign_pending_observation(
        &mut self,
        reference: &ObservationReference,
        step_id: &str,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        let now = self.pipeline_clock.now().text;
        let mut ledger = self.registration_ledger();
        let key = ObservationKey::from_reference(reference);
        if !ledger
            .pending()
            .iter()
            .any(|pending| ObservationKey::from_reference(&pending.reference) == key)
        {
            return Err("the observation is not pending".to_owned());
        }
        let (label, grouped) = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            if !run.definition.steps.iter().any(|step| step.id == step_id) {
                return Err(format!("step `{step_id}` is not in the active checklist"));
            }
            (
                run.definition
                    .selectors
                    .get(&reference.selector)
                    .map_or_else(
                        || reference.selector.clone(),
                        |selector| selector.label.clone(),
                    ),
                run.definition
                    .selectors
                    .get(&reference.selector)
                    .is_some_and(|selector| selector.group != SelectorGroup::None),
            )
        };
        let id = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            next_registration_id(&run.record)
        };
        if !ledger.assign_with_grouping(
            id.clone(),
            step_id,
            reference.clone(),
            grouped,
            now.clone(),
        ) {
            return Err("the observation is already registered".to_owned());
        }
        let mut annotation = companion_run::Annotation::new(id, label, reference.clone())
            .with_provenance(iss_logic::companion_run::RegistrationProvenance::User);
        annotation.revisions.push(Revision::new(
            now,
            Value::Null,
            json!({"step": step_id, "source": "pending-assignment"}),
        ));
        let run = self
            .active_run
            .as_mut()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        run.record.ensure_step(step_id).add_annotation(annotation);
        run.record.pending_observations.clone_from(&ledger.pending);
        run.record
            .superseded_registrations
            .clone_from(&ledger.superseded);
        *self.registration_cache.borrow_mut() = Some(ledger);
        self.persist_active_run()
    }

    /// Alias for [`Self::assign_pending_observation`].
    pub fn assign_pending(
        &mut self,
        reference: &ObservationReference,
        step_id: &str,
    ) -> Result<(), String> {
        self.assign_pending_observation(reference, step_id)
    }

    /// Undoes a registration and returns its observation to Pending.
    pub fn undo_registration(
        &mut self,
        reference: &ObservationReference,
        reason: Option<String>,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        let now = self.pipeline_clock.now().text;
        let mut ledger = self.registration_ledger();
        if !ledger.undo(reference, now, reason) {
            return Err("the observation is not currently registered".to_owned());
        }
        self.apply_ledger_removals(&ledger);
        let run = self
            .active_run
            .as_mut()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        run.record.pending_observations.clone_from(&ledger.pending);
        run.record
            .superseded_registrations
            .clone_from(&ledger.superseded);
        *self.registration_cache.borrow_mut() = Some(ledger);
        self.persist_active_run()
    }

    /// Reassigns a registration to another checklist step.
    pub fn reassign_registration(
        &mut self,
        reference: &ObservationReference,
        new_step: &str,
        reason: Option<String>,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        let now = self.pipeline_clock.now().text;
        let mut ledger = self.registration_ledger();
        if !ledger.reassign(reference, new_step, now, reason) {
            return Err("the observation is not registered to a different step".to_owned());
        }
        self.apply_ledger_reassignment(&ledger);
        let run = self
            .active_run
            .as_mut()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        run.record.pending_observations.clone_from(&ledger.pending);
        run.record
            .superseded_registrations
            .clone_from(&ledger.superseded);
        *self.registration_cache.borrow_mut() = Some(ledger);
        self.persist_active_run()
    }

    fn apply_ledger_removals(&mut self, ledger: &RegistrationLedger) {
        let removed_ids = ledger
            .superseded()
            .iter()
            .map(|entry| entry.registration.id.as_str())
            .collect::<BTreeSet<_>>();
        if let Some(run) = self.active_run.as_mut() {
            for step in &mut run.record.steps {
                step.annotations
                    .retain(|annotation| !removed_ids.contains(annotation.id.as_str()));
            }
        }
    }

    fn apply_ledger_reassignment(&mut self, ledger: &RegistrationLedger) {
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        for registration in ledger.registrations() {
            let mut moved = None;
            let mut source_step = None;
            for step in &mut run.record.steps {
                if let Some(index) = step
                    .annotations
                    .iter()
                    .position(|annotation| annotation.id == registration.id)
                {
                    moved = Some(step.annotations.remove(index));
                    source_step = Some(step.step_id.clone());
                    break;
                }
            }
            if let Some(mut annotation) = moved {
                if source_step.as_deref() != Some(registration.step_id.as_str())
                    && let Some(revision) = registration.revisions.last()
                {
                    let new = revision
                        .new_step
                        .as_ref()
                        .map_or(Value::Null, |step| json!({ "registration_step": step }));
                    let durable = Revision::new(
                        revision.at.clone(),
                        json!({ "registration_step": revision.previous_step }),
                        new,
                    )
                    .with_optional_reason(revision.reason.clone())
                    .with_provenance(revision.provenance);
                    if !annotation.revisions.contains(&durable) {
                        annotation.revisions.push(durable);
                    }
                }
                annotation.provenance = registration.provenance;
                annotation.rule = registration.rule.map(|rule| rule.as_str().to_owned());
                run.record
                    .ensure_step(&registration.step_id)
                    .add_annotation(annotation);
            }
        }
    }

    /// Starts the runner-produced Game_Launch after the prechecks in Requirement
    /// 8.2. The process is never controlled after it starts.
    pub fn launch_game(&mut self) -> Result<(), String> {
        let spec = {
            let pipeline = self.pipeline.as_ref().ok_or_else(|| {
                self.pipeline_error
                    .clone()
                    .unwrap_or_else(|| "the Workbench Pipeline is unavailable".to_owned())
            })?;
            pipeline.game_launch_spec().cloned().ok_or_else(|| {
                "no passed real run has produced a Game_Launch specification".to_owned()
            })?
        };
        let (session_dir, run_record_saved, already_launched) = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            (
                run.store.paths().session_dir().to_path_buf(),
                run.last_save
                    .as_ref()
                    .is_some_and(|receipt| receipt.status == SaveStatus::Saved),
                run.record.game_launch.is_some(),
            )
        };
        let already_launched =
            already_launched || self.session_directory_has_game_launch(&session_dir)?;
        if let Err(reason) = self.validate_game_launch(&spec, run_record_saved, already_launched) {
            self.game_launch_error = Some(GameLaunchFallback {
                reason: reason.clone(),
                user_step: spec.user_step.clone(),
            });
            return Err(reason);
        }
        let request = GameLaunchRequest::new(
            spec.clone(),
            &self.config.repo_root,
            &session_dir,
            run_record_saved,
            already_launched,
        );
        match self.process_runner.spawn_game_launch(&request) {
            Ok(handle) => {
                let at = self.pipeline_clock.now().text;
                let record = PipelineController::game_launch_record(&handle);
                let receipt = {
                    let run = self
                        .active_run
                        .as_mut()
                        .ok_or_else(|| "no checklist run is open".to_owned())?;
                    run.record.game_launch = Some(record);
                    let receipt = save_run(run);
                    run.last_save = Some(receipt.clone());
                    receipt
                };
                if receipt.status != SaveStatus::Saved {
                    let reason = receipt
                        .error
                        .clone()
                        .unwrap_or_else(|| "the Game_Launch record could not be saved".to_owned());
                    self.game_launch_error = Some(GameLaunchFallback {
                        reason: reason.clone(),
                        user_step: spec.user_step.clone(),
                    });
                    return Err(reason);
                }
                self.game_launch_handle = Some(handle);
                self.game_launch_error = None;
                if let Some(pipeline) = self.pipeline.as_mut() {
                    let _ = pipeline.mark_external_step_passed(
                        iss_logic::workbench_pipeline::PipelineStep::GameLaunch,
                        at,
                    );
                }
                Ok(())
            }
            Err(error) => {
                let reason = error.to_string();
                self.game_launch_error = Some(GameLaunchFallback {
                    reason: reason.clone(),
                    user_step: error
                        .user_step()
                        .map_or_else(|| spec.user_step.clone(), str::to_owned),
                });
                Err(reason)
            }
        }
    }

    fn validate_game_launch(
        &self,
        spec: &iss_logic::workbench_runner::GameLaunchSpec,
        run_record_saved: bool,
        already_launched: bool,
    ) -> Result<(), String> {
        if !spec.is_available() {
            return Err(spec
                .reason
                .clone()
                .unwrap_or_else(|| "the runner reported Game_Launch unavailable".to_owned()));
        }
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        if run.is_read_only() {
            return Err("the Run_Record is read-only".to_owned());
        }
        let expected_pymhf = self
            .config
            .repo_root
            .join("probes")
            .join(".venv")
            .join("Scripts")
            .join("pymhf.exe");
        if Path::new(&spec.pymhf_exe) != expected_pymhf {
            return Err(format!(
                "the Game_Launch pyMHF path must be {}; found {}",
                expected_pymhf.display(),
                spec.pymhf_exe
            ));
        }
        let session_dir = run.store.paths().session_dir();
        let expected_mods = session_dir.join("mods");
        let expected_args = vec![
            "run".to_owned(),
            expected_mods.to_string_lossy().into_owned(),
        ];
        if spec.args != expected_args {
            return Err(format!(
                "the Game_Launch arguments must be `run` and {}; found {:?}",
                expected_mods.display(),
                spec.args
            ));
        }
        let config_path = expected_mods.join("pymhf.toml");
        let config_text = fs::read_to_string(&config_path).map_err(|error| {
            format!(
                "cannot read the session pyMHF config {}: {error}",
                config_path.display()
            )
        })?;
        let config: toml::Value = toml::from_str(&config_text).map_err(|error| {
            format!(
                "cannot parse the session pyMHF config {}: {error}",
                config_path.display()
            )
        })?;
        let interactive = config
            .get("pymhf")
            .and_then(toml::Value::as_table)
            .and_then(|table| table.get("interactive_console"))
            .and_then(toml::Value::as_bool);
        if interactive != Some(false) {
            return Err(format!(
                "{} must set interactive_console = false",
                config_path.display()
            ));
        }
        if !run_record_saved {
            return Err("the Run_Record must be saved before Game_Launch".to_owned());
        }
        if already_launched {
            return Err("a Game_Launch is already recorded for this session".to_owned());
        }
        Ok(())
    }

    /// True while the Game_Launch process runs.
    #[must_use]
    pub fn game_launch_running(&self) -> bool {
        self.game_launch_handle
            .as_ref()
            .is_some_and(|handle| handle.try_wait().is_none())
    }

    /// The failed Game_Launch and its manual fallback command.
    #[must_use]
    pub fn game_launch_error(&self) -> Option<&GameLaunchFallback> {
        self.game_launch_error.as_ref()
    }

    /// The pre-flight checkboxes shown by the Pipeline view.
    #[must_use]
    pub const fn preflight_draft(&self) -> PreflightDraft {
        self.preflight_draft
    }

    pub fn set_preflight_draft(&mut self, draft: PreflightDraft) {
        self.preflight_draft = draft;
    }

    /// Acknowledges pre-flight only when all three checks are set.
    pub fn acknowledge_pipeline_preflight_checked(&mut self) -> Result<(), String> {
        if !self.preflight_draft.is_complete() {
            return Err("confirm all three pre-flight checks first".to_owned());
        }
        let text = "NMS is closed; the dedicated Test_Save is identified; only that Test_Save slot will be loaded.";
        self.acknowledge_pipeline_preflight(text)
    }

    /// True while an on-demand or automatic probe-check child is running.
    #[must_use]
    pub fn checker_running(&self) -> bool {
        self.checker_run.is_some()
    }

    /// True when the Game_Launch action may be activated.
    #[must_use]
    pub fn game_launch_action_enabled(&self) -> bool {
        let Some(run) = self.active_run.as_ref() else {
            return false;
        };
        if run.is_read_only() || run.record.game_launch.is_some() {
            return false;
        }
        let Some(pipeline) = self.pipeline.as_ref() else {
            return false;
        };
        let Some(record) = pipeline.record() else {
            return false;
        };
        if !iss_logic::workbench_pipeline::step_enabled(
            record,
            iss_logic::workbench_pipeline::PipelineStep::GameLaunch,
        ) {
            return false;
        }
        let Some(spec) = pipeline.game_launch_spec() else {
            return false;
        };
        let saved = run
            .last_save
            .as_ref()
            .is_some_and(|receipt| receipt.status == SaveStatus::Saved);
        self.validate_game_launch(spec, saved, false).is_ok()
    }

    /// True when any Run_Record in this Session_Directory has recorded a
    /// Game_Launch. Requirement 8.9 limits a session to one launch even when a
    /// later run resumes the same Session_Directory.
    pub fn session_directory_has_game_launch(&self, session_dir: &Path) -> Result<bool, String> {
        let companion = session_dir.join("companion");
        let entries = match fs::read_dir(&companion) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(format!(
                    "the Session_Directory run records could not be listed: {error}"
                ));
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!("a Session_Directory run record could not be read: {error}")
            })?;
            let record_path = entry.path().join("run-record.json");
            let bytes = match fs::read(&record_path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(format!(
                        "{} could not be read: {error}",
                        record_path.display()
                    ));
                }
            };
            let value: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} is malformed: {error}", record_path.display()))?;
            if value
                .get("game_launch")
                .is_some_and(|launch| !launch.is_null())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Probe names available for the Pipeline selection control.
    #[must_use]
    pub fn pipeline_probe_choices(&self) -> Vec<String> {
        let mut probes = self
            .library
            .summaries()
            .into_iter()
            .flat_map(|summary| summary.probes)
            .collect::<Vec<_>>();
        probes.sort();
        probes.dedup();
        probes
    }

    /// True when a validated real run is waiting to create its Run_Record.
    #[must_use]
    pub fn pipeline_attach_pending(&self) -> bool {
        self.pending_pipeline_attach.is_some()
            || self
                .pipeline
                .as_ref()
                .and_then(PipelineController::pending_real_run_from_record)
                .is_some()
    }

    /// Session_End recorded for the attached run.
    #[must_use]
    pub fn session_end(&self) -> Option<&SessionEnd> {
        self.active_run
            .as_ref()
            .and_then(|run| run.record.session_end.as_ref())
    }

    /// Runs the on-demand probe-check on the attached Session_Log.
    pub fn run_probe_check_on_demand(&mut self) -> Result<(), String> {
        self.start_checker(CheckerTrigger::OnDemand)
    }

    /// Alias for [`Self::run_probe_check_on_demand`].
    pub fn run_probe_check(&mut self) -> Result<(), String> {
        self.run_probe_check_on_demand()
    }

    /// Recorded Checker_Results, oldest first.
    #[must_use]
    pub fn checker_results(&self) -> &[CheckerResult] {
        self.active_run
            .as_ref()
            .map_or(&[], |run| run.record.checker_results.as_slice())
    }

    /// Latest Checker_Result, if any.
    #[must_use]
    pub fn latest_checker_result(&self) -> Option<&CheckerResult> {
        self.checker_results().last()
    }

    /// True when `result` no longer matches the current Session_Log bytes.
    #[must_use]
    pub fn checker_result_is_stale(&self, result: &CheckerResult) -> bool {
        self.current_log_identity()
            .is_some_and(|(length, sha256)| workbench_checker::is_stale(result, length, &sha256))
    }

    /// Human-readable checker state for the Pipeline and status views.
    #[must_use]
    pub fn checker_status_text(&self) -> Option<String> {
        if let Some(result) = self.latest_checker_result()
            && self.checker_result_is_stale(result)
        {
            return Some("stale: the session log changed after this probe-check".to_owned());
        }
        if let Some(notice) = self.checker_notice.as_ref() {
            return Some(notice.clone());
        }
        let result = self.latest_checker_result()?;
        Some(match &result.report {
            Some(report) if workbench_checker::checker_passed(result.exit_code, report) => {
                "probe-check passed; a passed check is structural evidence, not a Confidence_Tag"
                    .to_owned()
            }
            Some(_) => "probe-check failed".to_owned(),
            None => "checker error: stdout was not valid probe-check JSON".to_owned(),
        })
    }

    fn current_log_identity(&self) -> Option<(u64, String)> {
        let run = self.active_run.as_ref()?;
        let bytes = fs::read(run.tail.log_path()).ok()?;
        Some((
            u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            iss_logic::companion_checklist::sha256_hex(&bytes),
        ))
    }

    fn start_checker(&mut self, trigger: CheckerTrigger) -> Result<(), String> {
        if self.checker_run.is_some() {
            return Err("a probe-check is already running".to_owned());
        }
        if self
            .pipeline
            .as_ref()
            .is_some_and(PipelineController::is_running)
        {
            return Err("another Check_Child is already running".to_owned());
        }
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        if run.is_read_only() {
            return Err("the Run_Record is read-only".to_owned());
        }
        let log_path = run.tail.log_path().to_path_buf();
        let bytes = fs::read(&log_path)
            .map_err(|error| format!("the Session_Log could not be read: {error}"))?;
        let log_length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let log_sha256 = iss_logic::companion_checklist::sha256_hex(&bytes);
        let session_log = log_path.to_string_lossy().into_owned();
        let task = iss_logic::workbench_runner::DevTask::ProbeCheck {
            session_log: session_log.clone(),
        };
        let mut args = vec!["probe-check".to_owned()];
        args.extend(task.arguments());
        let spec = crate::platform::CheckChildSpec::new(task, &self.config.repo_root);
        let stdout = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let stderr = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let stdout_sink = std::sync::Arc::clone(&stdout);
        let stderr_sink = std::sync::Arc::clone(&stderr);
        let sink = crate::platform::output_sink(move |line| {
            let mut target = match line.stream {
                crate::platform::OutputStream::Stdout => stdout_sink.lock(),
                crate::platform::OutputStream::Stderr => stderr_sink.lock(),
            }
            .unwrap_or_else(std::sync::PoisonError::into_inner);
            target.extend_from_slice(&line.bytes);
        });
        let handle = self.process_runner.run_check_child(&spec, sink);
        let started_at = self.pipeline_clock.now().text;
        let index = run.record.checker_results.len() + 1;
        self.checker_run = Some(CheckerRun {
            handle,
            trigger,
            started_at,
            args,
            log_length,
            log_sha256,
            stdout,
            stderr,
            raw_stdout_ref: format!("pipeline/checker-{index}.stdout.txt"),
            raw_stderr_ref: format!("pipeline/checker-{index}.stderr.txt"),
        });
        Ok(())
    }

    fn poll_checker(&mut self) {
        let Some(running) = self.checker_run.take() else {
            return;
        };
        let Some(result) = running.handle.result() else {
            self.checker_run = Some(running);
            return;
        };
        let stdout = if result.stdout.bytes.is_empty() {
            running
                .stdout
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        } else {
            result.stdout.bytes.clone()
        };
        let stderr = if result.stderr.bytes.is_empty() {
            running
                .stderr
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        } else {
            result.stderr.bytes.clone()
        };
        let report = workbench_checker::parse_probe_check(&String::from_utf8_lossy(&stdout));
        let checker = CheckerResult {
            trigger: running.trigger,
            args: running.args,
            started_at: running.started_at,
            ended_at: result.ended_at,
            exit_code: result.exit_code.unwrap_or(-1),
            log_length: running.log_length,
            log_sha256: running.log_sha256,
            report,
            raw_stdout_ref: running.raw_stdout_ref.clone(),
            raw_stderr_ref: running.raw_stderr_ref.clone(),
        };
        let mut write_error = None;
        if let Some(run) = self.active_run.as_mut() {
            if let Err(error) = run
                .store
                .write_auxiliary_file(&running.raw_stdout_ref, &stdout)
                .and_then(|()| {
                    run.store
                        .write_auxiliary_file(&running.raw_stderr_ref, &stderr)
                })
            {
                write_error = Some(error.to_string());
            }
            run.record.checker_results.push(checker.clone());
            let receipt = save_run(run);
            run.last_save = Some(receipt);
        }
        self.checker_notice = Some(match &checker.report {
            Some(report) if workbench_checker::checker_passed(checker.exit_code, report) => {
                "probe-check passed; a passed check is structural evidence, not a Confidence_Tag"
                    .to_owned()
            }
            Some(_) => "probe-check failed".to_owned(),
            None => "checker error: stdout was not valid probe-check JSON".to_owned(),
        });
        if let Some(error) = write_error {
            self.checker_notice = Some(format!(
                "{}; checker output could not be written: {error}",
                self.checker_notice.clone().unwrap_or_default()
            ));
        }
    }

    fn maybe_start_attach_checker(&mut self) {
        if self.attach_checker_started || !self.attach_closed {
            return;
        }
        let Some(run) = self.active_run.as_ref() else {
            return;
        };
        if !run.tail.tail().closed() {
            return;
        }
        let has_current = self.current_log_identity().is_some_and(|(length, sha256)| {
            run.record
                .checker_results
                .iter()
                .any(|result| !workbench_checker::is_stale(result, length, &sha256))
        });
        if has_current {
            self.attach_checker_started = true;
            // The closed session already has a current Checker_Result; the
            // Session_End recording must not start a duplicate automatic run.
            self.session_end_handled = true;
            return;
        }
        match self.start_checker(CheckerTrigger::Attach) {
            Ok(()) => {
                self.attach_checker_started = true;
                // The attach-time run is the automatic check for this closed
                // session; Session_End records the end without duplicating it.
                self.session_end_handled = true;
                self.poll_checker();
            }
            Err(error) => {
                self.checker_notice = Some(error);
            }
        }
    }

    fn refresh_game_launch_exit(&mut self) {
        let Some(handle) = self.game_launch_handle.as_ref() else {
            return;
        };
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        let before = run
            .record
            .game_launch
            .as_ref()
            .and_then(|launch| launch.ended_at.clone());
        PipelineController::refresh_game_launch_exit(&mut run.record, handle);
        let after = run
            .record
            .game_launch
            .as_ref()
            .and_then(|launch| launch.ended_at.clone());
        if before != after {
            let receipt = save_run(run);
            run.last_save = Some(receipt);
        }
    }

    /// Detects Session_End and runs the automatic checker.
    pub fn poll_session_end_at(&mut self, now_unix_ms: u64) {
        self.refresh_game_launch_exit();
        self.poll_checker();
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        if run.record.session_end.is_some() {
            return;
        }
        let close_record_read = run.tail.tail().closed();
        let launched = run.record.game_launch.is_some();
        let game_launch_exited = self
            .game_launch_handle
            .as_ref()
            .is_some_and(|handle| handle.try_wait().is_some())
            || run
                .record
                .game_launch
                .as_ref()
                .is_some_and(|launch| launch.ended_at.is_some());
        let last_activity = self
            .last_log_bytes_unix_ms
            .or_else(|| run.tail.tail().last_update().map(|time| time.unix_ms))
            .or_else(|| crate::ui::status_bar::parse_rfc3339_unix_ms(&run.record.created_at))
            .unwrap_or(now_unix_ms);
        let idle = std::time::Duration::from_millis(now_unix_ms.saturating_sub(last_activity));
        if !workbench_checker::session_end(close_record_read, launched && game_launch_exited, idle)
        {
            return;
        }
        let cause = if close_record_read {
            SessionEndCause::CloseRecord
        } else {
            SessionEndCause::ProcessExitIdle
        };
        run.record.session_end = Some(SessionEnd {
            at: RunTimestamp::from_unix_ms(now_unix_ms).text,
            cause,
        });
        let _ =
            PipelineController::record_pymhf_logs(&mut run.record, run.store.paths().session_dir());
        let receipt = save_run(run);
        run.last_save = Some(receipt);
        if self.session_end_handled {
            return;
        }
        match self.start_checker(CheckerTrigger::SessionEnd) {
            Ok(()) => {
                self.session_end_handled = true;
                self.poll_checker();
            }
            Err(error) => {
                self.checker_notice = Some(error);
            }
        }
    }

    /// Polls all background work for one UI frame.
    pub fn poll_background_work(&mut self) {
        self.poll_checker();
        self.refresh_game_launch_exit();
        self.maybe_start_attach_checker();
        self.poll_session_end_at(self.pipeline_clock.now().unix_ms);
    }

    fn poll_if_due(&mut self) {
        let now = Instant::now();
        if self.next_tail_poll.is_some_and(|next| now < next) {
            return;
        }
        self.poll_tail_now();
        self.next_tail_poll = Some(now + Duration::from_millis(TAIL_POLL_INTERVAL_MS));
    }
}

impl CompanionApp {
    fn ensure_writable(&self) -> Result<(), String> {
        match self.active_run.as_ref() {
            Some(run) if run.is_read_only() => Err(format!(
                "Run_Record is {} and cannot be changed: {}",
                run.access.mode.as_str(),
                run.access.reason
            )),
            Some(_) => Ok(()),
            None => Err("no checklist run is open".to_owned()),
        }
    }

    fn sync_active_integrity(&mut self) {
        if let Some(run) = self.active_run.as_mut() {
            run.record.session_evidence.integrity =
                SessionIntegrityState::from_tail(&run.tail.tail().integrity());
        }
    }

    fn note_edit(run: &mut ActiveRun, step_id: &str, at: String, reason: Option<String>) {
        run.record.ensure_step(step_id);
        if let Some(step) = run.record.step_mut(step_id) {
            step.reopen_on_edit(at.clone(), reason.clone());
        }
        run.record.reopen_on_edit(at, reason);
    }

    fn persist_active_run(&mut self) -> Result<(), String> {
        self.ensure_writable()?;
        self.sync_active_integrity();
        let receipt = {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            let receipt = save_run(run);
            run.last_save = Some(receipt.clone());
            receipt
        };
        if receipt.status == SaveStatus::Saved {
            self.unsaved_screenshots.clear();
            self.screenshot_previews.retain(|_, result| result.is_ok());
            Ok(())
        } else {
            let message = receipt.error.unwrap_or_else(|| {
                "the latest change is not durable; the previous Run_Record is intact".to_owned()
            });
            self.status_message = Some(message.clone());
            Err(message)
        }
    }

    fn annotation_step(run: &ActiveRun) -> Option<AnnotationStep> {
        run.definition
            .steps
            .iter()
            .find(|step| step.id == run.current_step)
            .map(AnnotationStep::from)
    }

    // ------------------------------------------------------------------
    // Notes and not-covered reason
    // ------------------------------------------------------------------

    #[must_use]
    pub fn notes_editor_text(&mut self, step_id: &str) -> String {
        self.ensure_notes_editor(step_id);
        self.editors
            .notes
            .get(step_id)
            .map_or_else(String::new, |draft| draft.text.clone())
    }

    #[must_use]
    pub fn notes_editor_dirty(&self, step_id: &str) -> bool {
        self.editors
            .notes
            .get(step_id)
            .is_some_and(|draft| draft.dirty)
    }

    fn ensure_notes_editor(&mut self, step_id: &str) {
        if self.editors.notes.contains_key(step_id) {
            return;
        }
        let text = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .map_or_else(String::new, |step| step.notes.clone());
        self.editors
            .notes
            .insert(step_id.to_owned(), crate::ui::editors::TextDraft::new(text));
    }

    pub fn set_notes_editor_text(&mut self, step_id: &str, text: String) {
        self.ensure_notes_editor(step_id);
        if let Some(draft) = self.editors.notes.get_mut(step_id) {
            draft.set(text);
        }
    }

    pub fn save_notes(&mut self, step_id: &str) -> Result<(), String> {
        self.ensure_writable()?;
        self.ensure_notes_editor(step_id);
        let text = self
            .editors
            .notes
            .get(step_id)
            .map_or_else(String::new, |draft| draft.text.clone());
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            let changed = run
                .record
                .step(step_id)
                .is_none_or(|step| step.notes != text);
            if changed {
                Self::note_edit(
                    run,
                    step_id,
                    now.clone(),
                    Some("per-step notes edit".to_owned()),
                );
            }
            run.record
                .ensure_step(step_id)
                .set_notes(now, text, Some("per-step notes".to_owned()));
        }
        self.persist_active_run()?;
        if let Some(draft) = self.editors.notes.get_mut(step_id) {
            draft.mark_saved();
        }
        Ok(())
    }

    #[must_use]
    pub fn not_covered_editor_text(&mut self, step_id: &str) -> String {
        self.ensure_not_covered_editor(step_id);
        self.editors
            .not_covered
            .get(step_id)
            .map_or_else(String::new, |draft| draft.text.clone())
    }

    #[must_use]
    pub fn not_covered_editor_dirty(&self, step_id: &str) -> bool {
        self.editors
            .not_covered
            .get(step_id)
            .is_some_and(|draft| draft.dirty)
    }

    fn ensure_not_covered_editor(&mut self, step_id: &str) {
        if self.editors.not_covered.contains_key(step_id) {
            return;
        }
        let text = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .and_then(|step| step.not_covered_reason.clone())
            .unwrap_or_default();
        self.editors
            .not_covered
            .insert(step_id.to_owned(), crate::ui::editors::TextDraft::new(text));
    }

    pub fn set_not_covered_editor_text(&mut self, step_id: &str, text: String) {
        self.ensure_not_covered_editor(step_id);
        if let Some(draft) = self.editors.not_covered.get_mut(step_id) {
            draft.set(text);
        }
    }

    pub fn save_not_covered_reason(&mut self, step_id: &str) -> Result<(), String> {
        self.ensure_writable()?;
        self.ensure_not_covered_editor(step_id);
        let allowed = self
            .active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .is_some_and(|step| step.allow_not_covered);
        if !allowed {
            let message = format!("step `{step_id}` does not permit a not-covered outcome");
            self.status_message = Some(message.clone());
            return Err(message);
        }
        let reason = self
            .editors
            .not_covered
            .get(step_id)
            .map_or_else(String::new, |draft| draft.text.clone());
        if reason.trim().is_empty() {
            let message = "a not-covered reason is required".to_owned();
            self.status_message = Some(message.clone());
            return Err(message);
        }
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            let changed = run
                .record
                .step(step_id)
                .and_then(|step| step.not_covered_reason.as_deref())
                != Some(reason.as_str());
            if changed {
                Self::note_edit(
                    run,
                    step_id,
                    now.clone(),
                    Some("not-covered reason edit".to_owned()),
                );
            }
            run.record.ensure_step(step_id).set_not_covered_reason(
                now,
                Some(reason),
                Some("not-covered reason".to_owned()),
            );
        }
        self.persist_active_run()?;
        if let Some(draft) = self.editors.not_covered.get_mut(step_id) {
            draft.mark_saved();
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Step_Fields
    // ------------------------------------------------------------------

    #[must_use]
    pub fn field_editor_text(&mut self, step_id: &str, field_id: &str) -> String {
        self.ensure_field_editor(step_id, field_id);
        self.editors
            .fields
            .get(&(step_id.to_owned(), field_id.to_owned()))
            .map_or_else(String::new, |draft| draft.text.clone())
    }

    #[must_use]
    pub fn field_editor_unit(&mut self, step_id: &str, field_id: &str) -> String {
        self.ensure_field_editor(step_id, field_id);
        self.editors
            .fields
            .get(&(step_id.to_owned(), field_id.to_owned()))
            .map_or_else(String::new, |draft| draft.unit.clone())
    }

    pub fn set_field_editor_text(&mut self, step_id: &str, field_id: &str, text: String) {
        self.ensure_field_editor(step_id, field_id);
        if let Some(draft) = self
            .editors
            .fields
            .get_mut(&(step_id.to_owned(), field_id.to_owned()))
        {
            draft.set_text(text);
        }
    }

    pub fn set_field_editor_unit(&mut self, step_id: &str, field_id: &str, unit: String) {
        self.ensure_field_editor(step_id, field_id);
        if let Some(draft) = self
            .editors
            .fields
            .get_mut(&(step_id.to_owned(), field_id.to_owned()))
        {
            draft.set_unit(unit);
        }
    }

    fn ensure_field_editor(&mut self, step_id: &str, field_id: &str) {
        let key = (step_id.to_owned(), field_id.to_owned());
        if self.editors.fields.contains_key(&key) {
            return;
        }
        let Some(run) = self.active_run.as_ref() else {
            return;
        };
        let Some(step) = run.definition.steps.iter().find(|step| step.id == step_id) else {
            return;
        };
        let Some(field) = step.fields.iter().find(|field| field.id == field_id) else {
            return;
        };
        let saved = run
            .record
            .step(step_id)
            .and_then(|step| step.fields.get(field_id));
        let (text, unit) = saved.map_or_else(
            || (String::new(), field.unit.clone().unwrap_or_default()),
            |stored| {
                (
                    editor_value_text(&stored.value),
                    field.unit.clone().unwrap_or_default(),
                )
            },
        );
        self.editors.fields.insert(key, FieldDraft::new(text, unit));
    }

    #[must_use]
    pub fn field_editor_views(&mut self, step_id: &str) -> Vec<FieldEditorView> {
        let Some(step) = self
            .active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .cloned()
        else {
            return Vec::new();
        };
        for field in &step.fields {
            self.ensure_field_editor(step_id, &field.id);
        }
        let Some(run) = self.active_run.as_ref() else {
            return Vec::new();
        };
        step.fields
            .iter()
            .map(|field| self.field_editor_view(run, step_id, field))
            .collect()
    }

    fn field_editor_view(
        &self,
        run: &ActiveRun,
        step_id: &str,
        field: &StepField,
    ) -> FieldEditorView {
        let saved = run
            .record
            .step(step_id)
            .and_then(|step| step.fields.get(&field.id));
        let draft = self
            .editors
            .fields
            .get(&(step_id.to_owned(), field.id.clone()));
        let user_text = draft.map_or_else(String::new, |draft| draft.text.clone());
        let unit_text = draft.map_or_else(
            || field.unit.clone().unwrap_or_default(),
            |draft| draft.unit.clone(),
        );
        let validation = Self::validate_field_for_display(run, field, &user_text, &unit_text);
        let (text, saved_value, provenance, reference, layout_unverified) = match &field.source {
            FieldSource::User => (
                user_text,
                saved.map(|stored| stored.value.clone()),
                saved.map_or(Provenance::User, |stored| stored.provenance),
                saved.and_then(|stored| stored.reference.clone()),
                saved.is_some_and(|stored| stored.layout_unverified),
            ),
            FieldSource::Metadata
            | FieldSource::Log
            | FieldSource::Pipeline { .. }
            | FieldSource::Checker { .. } => {
                if let Some(stored) = saved {
                    (
                        editor_value_text(&stored.value),
                        Some(stored.value.clone()),
                        stored.provenance,
                        stored.reference.clone(),
                        stored.layout_unverified,
                    )
                } else {
                    (
                        validation.text.clone(),
                        validation.source_value.clone(),
                        validation.provenance,
                        validation.reference.clone(),
                        validation.layout_unverified,
                    )
                }
            }
        };
        FieldEditorView {
            field_id: field.id.clone(),
            label: field.label.clone(),
            field_type: field.field_type,
            required: field.required,
            source: field.source.clone(),
            help: field.help.clone(),
            unit: field.unit.clone(),
            allowed: field.allowed.clone(),
            text,
            unit_text,
            saved_value,
            provenance,
            reference,
            layout_unverified,
            errors: validation.errors.iter().map(ToString::to_string).collect(),
            valid: validation.is_valid(),
            dirty: draft.is_some_and(|draft| draft.dirty),
        }
    }

    fn validate_field_for_display(
        run: &ActiveRun,
        field: &StepField,
        user_text: &str,
        unit_text: &str,
    ) -> FieldValidation {
        match &field.source {
            FieldSource::User => validate_field(
                field,
                FieldInput::user(user_text).with_unit(unit_text.to_owned()),
            ),
            FieldSource::Metadata => run.attachment.metadata().map_or_else(
                || {
                    validate_field_input(
                        field,
                        &FieldInput {
                            text: String::new(),
                            value: Some(Value::Null),
                            unit: field.unit.clone(),
                            provenance: Provenance::Metadata,
                            origin: ValueOrigin::MetadataPointer,
                            user_confirmed: false,
                            reference: None,
                            layout_unverified: false,
                        },
                    )
                },
                |metadata| resolve_metadata_field(field, metadata),
            ),
            FieldSource::Log => resolve_log_validation(run, field),
            FieldSource::Pipeline { .. } => validate_field_input(
                field,
                &FieldInput {
                    text: String::new(),
                    value: None,
                    unit: field.unit.clone(),
                    provenance: Provenance::Pipeline,
                    origin: ValueOrigin::PipelineEvidence,
                    user_confirmed: false,
                    reference: None,
                    layout_unverified: false,
                },
            ),
            FieldSource::Checker { .. } => validate_field_input(
                field,
                &FieldInput {
                    text: String::new(),
                    value: None,
                    unit: field.unit.clone(),
                    provenance: Provenance::Checker,
                    origin: ValueOrigin::CheckerResult,
                    user_confirmed: false,
                    reference: None,
                    layout_unverified: false,
                },
            ),
        }
    }

    pub fn save_field(&mut self, step_id: &str, field_id: &str) -> Result<(), String> {
        self.ensure_writable()?;
        let Some(field) = self
            .active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .and_then(|step| step.fields.iter().find(|field| field.id == field_id))
            .cloned()
        else {
            return Err(format!(
                "Step_Field `{field_id}` is not declared by step `{step_id}`"
            ));
        };
        self.ensure_field_editor(step_id, field_id);
        let draft = self
            .editors
            .fields
            .get(&(step_id.to_owned(), field_id.to_owned()))
            .cloned()
            .unwrap_or_default();
        let validation = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            Self::validate_field_for_display(run, &field, &draft.text, &draft.unit)
        };
        let valid = validation.is_valid();
        let stored = validation.clone().into_field_value();
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            let changed = run.record.step(step_id).is_none_or(|step| {
                step.fields.get(field_id).is_none_or(|existing| {
                    existing.value != stored.value
                        || existing.provenance != stored.provenance
                        || existing.reference != stored.reference
                        || existing.layout_unverified != stored.layout_unverified
                })
            });
            if changed {
                Self::note_edit(
                    run,
                    step_id,
                    now.clone(),
                    Some("Step_Field edit".to_owned()),
                );
            }
            run.record.ensure_step(step_id).apply_field_validation(
                &validation,
                now,
                Some("Step_Field editor".to_owned()),
            );
        }
        self.persist_active_run()?;
        if let Some(draft) = self
            .editors
            .fields
            .get_mut(&(step_id.to_owned(), field_id.to_owned()))
        {
            draft.dirty = false;
        }
        if valid {
            Ok(())
        } else {
            let message = format!(
                "Step_Field `{}` was saved with validation errors; the entered text is retained",
                field.label
            );
            self.status_message = Some(message.clone());
            Err(message)
        }
    }
}
impl CompanionApp {
    // ------------------------------------------------------------------
    // Cross_Checks
    // ------------------------------------------------------------------

    fn ensure_cross_check_editor(&mut self, step_id: &str, prompt: &CrossCheckPrompt) {
        let key = (step_id.to_owned(), prompt.id.clone());
        if self.editors.cross_checks.contains_key(&key) {
            return;
        }
        let saved = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .and_then(|step| step.cross_check(&prompt.id))
            .cloned();
        let draft = if let Some(saved) = saved {
            CrossCheckDraft::from_record(&saved)
        } else {
            let (probe_value, probe_reference, probe_error) =
                self.active_run.as_ref().map_or((None, None, None), |run| {
                    resolve_cross_check_probe(run, prompt)
                });
            CrossCheckDraft {
                probe_value,
                probe_reference,
                probe_error,
                ..CrossCheckDraft::default()
            }
        };
        self.editors.cross_checks.insert(key, draft);
    }

    #[must_use]
    pub fn cross_check_editor_views(&mut self, step_id: &str) -> Vec<CrossCheckEditorView> {
        let Some(step) = self
            .active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .cloned()
        else {
            return Vec::new();
        };
        for prompt in &step.cross_checks {
            self.ensure_cross_check_editor(step_id, prompt);
        }
        let Some(run) = self.active_run.as_ref() else {
            return Vec::new();
        };
        let Some(step_run) = run.record.step(step_id) else {
            return Vec::new();
        };
        step.cross_checks
            .iter()
            .filter_map(|prompt| {
                let draft = self
                    .editors
                    .cross_checks
                    .get(&(step_id.to_owned(), prompt.id.clone()))?;
                let saved = step_run.cross_check(&prompt.id);
                let mut assessment_record = saved.cloned().unwrap_or_else(|| {
                    CrossCheckRecord::from_prompt("cc-preview".to_owned(), prompt)
                });
                assessment_record.ui_value = if draft.ui_text.trim().is_empty() {
                    None
                } else {
                    Some(Value::String(draft.ui_text.clone()))
                };
                assessment_record.ui_provenance = Provenance::User;
                assessment_record.probe_value.clone_from(&draft.probe_value);
                assessment_record
                    .reference
                    .clone_from(&draft.probe_reference);
                assessment_record.outcome = draft.outcome;
                assessment_record.discrepancy_note = non_empty(&draft.discrepancy_note);
                let assessment = assessment_record.assess(prompt);
                let observation_state = match &draft.probe_reference {
                    Some(reference) if !reference.records.is_empty() => "observed".to_owned(),
                    _ => "none observed".to_owned(),
                };
                Some(CrossCheckEditorView {
                    prompt: prompt.clone(),
                    ui_text: draft.ui_text.clone(),
                    probe_value_text: draft.probe_value.as_ref().map(editor_value_text),
                    reference: draft.probe_reference.clone(),
                    observation_state,
                    layout_unverified: draft
                        .probe_reference
                        .as_ref()
                        .is_some_and(|reference| reference.layout_unverified),
                    outcome: draft.outcome,
                    discrepancy_note: draft.discrepancy_note.clone(),
                    probe_error: draft.probe_error.clone(),
                    assessment,
                    dirty: draft.dirty,
                    saved: saved.is_some(),
                })
            })
            .collect()
    }

    fn cross_check_draft_mut(
        &mut self,
        step_id: &str,
        prompt_id: &str,
    ) -> Option<&mut CrossCheckDraft> {
        self.editors
            .cross_checks
            .get_mut(&(step_id.to_owned(), prompt_id.to_owned()))
    }

    pub fn set_cross_check_ui_text(&mut self, step_id: &str, prompt_id: &str, text: String) {
        if let Some(draft) = self.cross_check_draft_mut(step_id, prompt_id)
            && draft.ui_text != text
        {
            draft.ui_text = text;
            draft.dirty = true;
        }
    }

    pub fn set_cross_check_discrepancy_note(
        &mut self,
        step_id: &str,
        prompt_id: &str,
        note: String,
    ) {
        if let Some(draft) = self.cross_check_draft_mut(step_id, prompt_id)
            && draft.discrepancy_note != note
        {
            draft.discrepancy_note = note;
            draft.dirty = true;
        }
    }

    pub fn set_cross_check_outcome(
        &mut self,
        step_id: &str,
        prompt_id: &str,
        outcome: CrossCheckOutcome,
    ) {
        if let Some(draft) = self.cross_check_draft_mut(step_id, prompt_id)
            && draft.outcome != Some(outcome)
        {
            draft.outcome = Some(outcome);
            draft.dirty = true;
        }
    }

    pub fn refresh_cross_check_probe(&mut self, step_id: &str, prompt_id: &str) {
        let Some(prompt) = self
            .active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .and_then(|step| {
                step.cross_checks
                    .iter()
                    .find(|prompt| prompt.id == prompt_id)
            })
            .cloned()
        else {
            return;
        };
        self.poll_tail_now();
        self.ensure_cross_check_editor(step_id, &prompt);
        let resolved = self
            .active_run
            .as_ref()
            .map(|run| resolve_cross_check_probe(run, &prompt));
        if let (Some(draft), Some((value, reference, error))) =
            (self.cross_check_draft_mut(step_id, prompt_id), resolved)
        {
            draft.probe_value = value;
            draft.probe_reference = reference;
            draft.probe_error = error;
            draft.dirty = true;
        }
    }

    #[allow(clippy::too_many_lines)]
    pub fn save_cross_check(&mut self, step_id: &str, prompt_id: &str) -> Result<(), String> {
        self.ensure_writable()?;
        let Some(prompt) = self
            .active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .and_then(|step| {
                step.cross_checks
                    .iter()
                    .find(|prompt| prompt.id == prompt_id)
            })
            .cloned()
        else {
            return Err(format!(
                "Cross_Check `{prompt_id}` is not declared by step `{step_id}`"
            ));
        };
        self.ensure_cross_check_editor(step_id, &prompt);
        let draft = self
            .editors
            .cross_checks
            .get(&(step_id.to_owned(), prompt_id.to_owned()))
            .cloned()
            .unwrap_or_default();
        let now = SystemRunClock.now().text;
        let save_result: Result<(), String> = (|| {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            let ui_value = Value::String(draft.ui_text.clone());
            let changed = run.record.step(step_id).is_none_or(|step| {
                step.cross_check(prompt_id).is_none_or(|record| {
                    record.ui_value.as_ref() != Some(&ui_value)
                        || record.outcome != draft.outcome
                        || record.discrepancy_note != non_empty(&draft.discrepancy_note)
                        || draft
                            .probe_value
                            .as_ref()
                            .is_some_and(|value| record.probe_value.as_ref() != Some(value))
                        || draft
                            .probe_reference
                            .as_ref()
                            .is_some_and(|reference| record.reference.as_ref() != Some(reference))
                })
            });
            if changed {
                Self::note_edit(
                    run,
                    step_id,
                    now.clone(),
                    Some("Cross_Check edit".to_owned()),
                );
            }
            let step = run.record.ensure_step(step_id);
            let existing = step.cross_check(prompt_id).cloned();
            let mut record = existing.unwrap_or_else(|| {
                let id = next_evidence_id(
                    companion_run::CROSS_CHECK_ID_PREFIX,
                    step.cross_checks
                        .iter()
                        .map(|cross_check| cross_check.id.as_str()),
                );
                CrossCheckRecord::from_prompt(id, &prompt)
            });
            if record.ui_value.as_ref() != Some(&ui_value) {
                record
                    .set_ui_value_from_user(now.clone(), ui_value, None)
                    .map_err(|error| error.to_string())?;
            }
            if let (Some(value), Some(reference)) = (&draft.probe_value, &draft.probe_reference) {
                let changed = record.probe_value.as_ref() != Some(value)
                    || record.reference.as_ref() != Some(reference);
                if changed {
                    record
                        .set_probe_value(now.clone(), value.clone(), reference.clone(), None)
                        .map_err(|error| error.to_string())?;
                }
            }
            record.set_discrepancy_note(now.clone(), non_empty(&draft.discrepancy_note), None);
            if let Some(outcome) = draft.outcome
                && record.outcome != Some(outcome)
            {
                record
                    .select_outcome(&prompt, now.clone(), outcome, None)
                    .map_err(|error| error.to_string())?;
            }
            if step.cross_check(prompt_id).is_some() {
                if let Some(existing) = step.cross_check_mut(prompt_id) {
                    *existing = record;
                }
            } else {
                step.add_cross_check(record);
            }
            Ok(())
        })();
        if let Err(error) = save_result {
            let message = error;
            if let Some(draft) = self.cross_check_draft_mut(step_id, prompt_id) {
                draft.probe_error = Some(message.clone());
            }
            self.status_message = Some(message.clone());
            return Err(message);
        }
        self.persist_active_run()?;
        if let Some(draft) = self.cross_check_draft_mut(step_id, prompt_id) {
            draft.dirty = false;
            draft.probe_error = None;
        }
        Ok(())
    }
}

impl CompanionApp {
    // ------------------------------------------------------------------
    // Anomalies
    // ------------------------------------------------------------------

    fn ensure_anomaly_editor(&mut self) {
        if self.editors.anomaly.initialized {
            return;
        }
        let step_id = self
            .active_run
            .as_ref()
            .map_or_else(String::new, |run| run.current_step.clone());
        self.editors.anomaly = AnomalyDraft::new_for_step(step_id, SystemRunClock.now().text);
    }

    #[must_use]
    pub fn anomaly_editor_view(&mut self) -> AnomalyEditorView {
        self.ensure_anomaly_editor();
        let Some(run) = self.active_run.as_ref() else {
            return AnomalyEditorView {
                draft: self.editors.anomaly.clone(),
                steps: Vec::new(),
                references: Vec::new(),
                existing: Vec::new(),
            };
        };
        let steps = run
            .definition
            .steps
            .iter()
            .map(|step| (step.id.clone(), step.title.clone()))
            .collect();
        let existing = run
            .record
            .steps
            .iter()
            .flat_map(|step| {
                step.anomalies
                    .iter()
                    .map(move |anomaly| (step.step_id.clone(), anomaly.clone()))
            })
            .collect();
        let references = self.anomaly_reference_choices();
        AnomalyEditorView {
            draft: self.editors.anomaly.clone(),
            steps,
            references,
            existing,
        }
    }

    fn anomaly_reference_choices(&self) -> Vec<(String, ObservationReference)> {
        let Some(run) = self.active_run.as_ref() else {
            return Vec::new();
        };
        let mut choices = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for (selector_id, selector) in &run.definition.selectors {
            if selector.kind == "marker" {
                if let Some(marker) =
                    latest_marker(run.tail.tail().records(), selector.probe.as_deref())
                    && let Ok(reference) =
                        marker_observation_reference(run, selector_id, &marker.reference(), None)
                {
                    let key = format!("{selector_id}:{}", marker.seq);
                    if seen.insert(key) {
                        choices.push((
                            format!("Marker #{} ({selector_id})", marker.number),
                            reference,
                        ));
                    }
                }
                continue;
            }
            if let Some(reference) = latest_reference(
                run.tail.tail().records(),
                &run.record.session_id,
                selector_id,
                selector,
            ) {
                let key = format!(
                    "{selector_id}:{}",
                    reference
                        .records
                        .iter()
                        .map(|record| record.seq.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                );
                if seen.insert(key) {
                    choices.push((
                        format!("{} ({selector_id})", selector.label),
                        run_reference_from_selector(&reference),
                    ));
                }
            }
        }
        if let Some(step) = run.record.step(&run.current_step) {
            for annotation in &step.annotations {
                if annotation.reference.is_empty() {
                    continue;
                }
                let key = format!(
                    "annotation:{}:{}",
                    annotation.id,
                    annotation
                        .reference
                        .records
                        .iter()
                        .map(|record| record.seq.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                );
                if seen.insert(key) {
                    choices.push((
                        format!("Annotation `{}`: {}", annotation.id, annotation.label),
                        annotation.reference.clone(),
                    ));
                }
            }
        }
        choices
    }

    fn set_anomaly_draft(&mut self, update: impl FnOnce(&mut AnomalyDraft)) {
        self.ensure_anomaly_editor();
        update(&mut self.editors.anomaly);
        self.editors.anomaly.dirty = true;
        self.editors.anomaly.error = None;
    }

    pub fn set_anomaly_timestamp(&mut self, at: String) {
        self.set_anomaly_draft(|draft| draft.at = at);
    }

    pub fn set_anomaly_step(&mut self, step_id: String) {
        self.set_anomaly_draft(|draft| draft.step_id = step_id);
    }

    pub fn set_anomaly_description(&mut self, description: String) {
        self.set_anomaly_draft(|draft| draft.description = description);
    }

    pub fn set_anomaly_effect(&mut self, effect: String) {
        self.set_anomaly_draft(|draft| draft.effect_on_coverage = effect);
    }

    pub fn set_anomaly_reference(&mut self, reference: Option<ObservationReference>) {
        self.set_anomaly_draft(|draft| draft.reference = reference);
    }

    pub fn set_anomaly_resolved(&mut self, resolved: bool) {
        self.set_anomaly_draft(|draft| draft.resolved = resolved);
    }

    pub fn set_anomaly_correction_reason(&mut self, reason: String) {
        self.set_anomaly_draft(|draft| draft.correction_reason = reason);
    }

    pub fn begin_anomaly_edit(&mut self, step_id: &str, anomaly_id: &str) {
        let Some(anomaly) = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .and_then(|step| {
                step.anomalies
                    .iter()
                    .find(|anomaly| anomaly.id == anomaly_id)
            })
            .cloned()
        else {
            return;
        };
        self.editors.anomaly = AnomalyDraft::from_anomaly(step_id, &anomaly);
    }

    pub fn reset_anomaly_editor(&mut self) {
        let step_id = self
            .active_run
            .as_ref()
            .map_or_else(String::new, |run| run.current_step.clone());
        self.editors.anomaly = AnomalyDraft::new_for_step(step_id, SystemRunClock.now().text);
    }

    #[allow(clippy::too_many_lines)]
    pub fn save_anomaly(&mut self) -> Result<(), String> {
        self.ensure_writable()?;
        self.ensure_anomaly_editor();
        let draft = self.editors.anomaly.clone();
        if !is_rfc3339_timestamp(draft.at.trim()) {
            let message = "anomaly timestamp must be valid RFC 3339".to_owned();
            self.editors.anomaly.error = Some(message.clone());
            return Err(message);
        }
        if draft.description.trim().is_empty() {
            let message = "anomaly description is required".to_owned();
            self.editors.anomaly.error = Some(message.clone());
            return Err(message);
        }
        if draft.effect_on_coverage.trim().is_empty() {
            let message = "effect on evidence coverage is required".to_owned();
            self.editors.anomaly.error = Some(message.clone());
            return Err(message);
        }
        let step_exists = self.active_run.as_ref().is_some_and(|run| {
            run.definition
                .steps
                .iter()
                .any(|step| step.id == draft.step_id)
        });
        if !step_exists {
            let message = format!("step `{}` is not in the active checklist", draft.step_id);
            self.editors.anomaly.error = Some(message.clone());
            return Err(message);
        }
        let now = SystemRunClock.now().text;
        let reason = non_empty(&draft.correction_reason);
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            if let Some(editing_id) = &draft.editing_id {
                let mut found = None;
                for step in &mut run.record.steps {
                    if let Some(index) = step
                        .anomalies
                        .iter()
                        .position(|anomaly| anomaly.id == *editing_id)
                    {
                        found = Some((step.step_id.clone(), step.anomalies.remove(index)));
                        break;
                    }
                }
                let Some((previous_step, mut anomaly)) = found else {
                    let message = format!("anomaly `{editing_id}` no longer exists");
                    self.editors.anomaly.error = Some(message.clone());
                    return Err(message);
                };
                if previous_step != draft.step_id {
                    Self::note_edit(
                        run,
                        &previous_step,
                        now.clone(),
                        Some("anomaly moved to another step".to_owned()),
                    );
                }
                Self::note_edit(
                    run,
                    &draft.step_id,
                    now.clone(),
                    Some("anomaly edit".to_owned()),
                );
                let previous = anomaly_revision_value(&previous_step, &anomaly);
                anomaly.at.clone_from(&draft.at);
                anomaly.description.clone_from(&draft.description);
                anomaly
                    .effect_on_coverage
                    .clone_from(&draft.effect_on_coverage);
                anomaly.reference.clone_from(&draft.reference);
                anomaly.resolved = draft.resolved;
                let new_value = anomaly_revision_value(&draft.step_id, &anomaly);
                anomaly.revisions.push(
                    Revision::new(now.clone(), previous, new_value)
                        .with_optional_reason(reason.clone()),
                );
                run.record.ensure_step(&draft.step_id).add_anomaly(anomaly);
            } else {
                let id = next_evidence_id(
                    companion_run::ANOMALY_ID_PREFIX,
                    run.record
                        .steps
                        .iter()
                        .flat_map(|step| step.anomalies.iter())
                        .map(|anomaly| anomaly.id.as_str()),
                );
                let mut anomaly = Anomaly::new(
                    id,
                    draft.at.clone(),
                    draft.description.clone(),
                    draft.effect_on_coverage.clone(),
                );
                anomaly.reference.clone_from(&draft.reference);
                anomaly.resolved = draft.resolved;
                Self::note_edit(
                    run,
                    &draft.step_id,
                    now.clone(),
                    Some("anomaly added".to_owned()),
                );
                run.record.ensure_step(&draft.step_id).add_anomaly(anomaly);
            }
        }
        self.persist_active_run()?;
        self.editors.anomaly = if let Some(editing_id) = draft.editing_id {
            self.active_run
                .as_ref()
                .and_then(|run| run.record.step(&draft.step_id))
                .and_then(|step| {
                    step.anomalies
                        .iter()
                        .find(|anomaly| anomaly.id == editing_id)
                })
                .map_or_else(
                    || AnomalyDraft::new_for_step(draft.step_id.clone(), SystemRunClock.now().text),
                    |anomaly| AnomalyDraft::from_anomaly(draft.step_id.clone(), anomaly),
                )
        } else {
            AnomalyDraft::new_for_step(draft.step_id, SystemRunClock.now().text)
        };
        Ok(())
    }
}

impl CompanionApp {
    // ------------------------------------------------------------------
    // App-local annotation actions and refresh-then-confirm dialogs
    // ------------------------------------------------------------------

    pub fn begin_annotation_action(&mut self, action_id: &str) {
        if let Err(error) = self.ensure_writable() {
            self.status_message = Some(error);
            return;
        }
        if self.editors.annotation.is_some() {
            return;
        }
        let Some(run) = self.active_run.as_ref() else {
            self.status_message = Some("open a checklist run before annotating".to_owned());
            return;
        };
        let Some(step) = Self::annotation_step(run) else {
            self.status_message = Some("select a checklist step before annotating".to_owned());
            return;
        };
        let keys = AppLocalKeys::from_definition(&run.definition);
        let Some(action) = keys.bindings().action(action_id).cloned() else {
            self.status_message = Some(format!("annotation action `{action_id}` is unavailable"));
            return;
        };
        let displayed = companion_annotation_target(run, &action);
        let decision = keys.invoke_button(
            &GateContext {
                companion_focused: true,
                modal_open: false,
                text_input_active: false,
                current_step: Some(step.clone()),
            },
            action_id,
        );
        self.apply_annotation_decision(decision, displayed.as_ref());
    }

    /// Handles one egui event for the app-local annotation keys. The caller
    /// supplies the focused-window and text-input state; a different window's
    /// key events never reach this method.
    pub fn handle_annotation_key_event(
        &mut self,
        event: &egui::Event,
        companion_focused: bool,
        text_input_active: bool,
    ) -> bool {
        let Some(run) = self.active_run.as_ref() else {
            return false;
        };
        let Some(step) = Self::annotation_step(run) else {
            return false;
        };
        let keys = AppLocalKeys::from_definition(&run.definition);
        let context = GateContext {
            companion_focused,
            modal_open: self.editors.annotation.is_some(),
            text_input_active,
            current_step: Some(step),
        };
        let dispatch = keys.dispatch(&context, event);
        let Some(AnnotationDecision::RefreshRequired { action }) = dispatch.decision else {
            return dispatch.consumed;
        };
        let displayed = companion_annotation_target(run, &action);
        self.apply_annotation_decision(
            AnnotationDecision::RefreshRequired { action },
            displayed.as_ref(),
        );
        dispatch.consumed
    }

    fn apply_annotation_decision(
        &mut self,
        decision: AnnotationDecision,
        displayed: Option<&AnnotationTarget>,
    ) {
        match decision {
            AnnotationDecision::RefreshRequired { action } => {
                let Some(run) = self.active_run.as_ref() else {
                    return;
                };
                let Some(step) = Self::annotation_step(run) else {
                    return;
                };
                // The mandatory synchronous refresh precedes any target
                // confirmation. The displayed target was captured before it.
                self.poll_tail_now();
                let Some(run) = self.active_run.as_ref() else {
                    return;
                };
                let keys = AppLocalKeys::from_definition(&run.definition);
                let refreshed = companion_annotation_target(run, &action);
                let decision = keys.refreshed(&action, &step, displayed, refreshed.as_ref());
                self.apply_refreshed_annotation(decision, action, step);
            }
            AnnotationDecision::Ignored(reason) => self.report_annotation_ignored(&reason),
            _ => {}
        }
    }

    fn apply_refreshed_annotation(
        &mut self,
        decision: AnnotationDecision,
        action: AnnotationBinding,
        step: AnnotationStep,
    ) {
        match decision {
            AnnotationDecision::ConfirmTarget { proposal } => {
                self.open_annotation_dialog(action, step, None, proposal, None);
            }
            AnnotationDecision::ReconfirmTarget { previous, proposal } => {
                let message = Some(if previous.is_some() {
                    "The refreshed target differs from the target shown before the action; confirm the new target."
                        .to_owned()
                } else {
                    "The refreshed target differs from the target shown before the action (previously none observed); confirm the new target."
                        .to_owned()
                });
                self.open_annotation_dialog(action, step, previous, proposal, message);
            }
            AnnotationDecision::NoObservation { message, .. } => {
                let label = action.label.clone();
                self.editors.annotation = Some(AnnotationDialog {
                    mode: AnnotationDialogMode::Create,
                    action,
                    step,
                    proposal: None,
                    previous: None,
                    candidates: Vec::new(),
                    selected_candidate: None,
                    label,
                    message: Some(message),
                });
                self.annotation_dialog_focus_pending = true;
            }
            AnnotationDecision::Ignored(reason) => self.report_annotation_ignored(&reason),
            AnnotationDecision::ConfirmationRejected { reason, .. } => {
                self.status_message =
                    Some(format!("annotation confirmation was rejected: {reason:?}"));
            }
            AnnotationDecision::Save { .. } | AnnotationDecision::RefreshRequired { .. } => {}
        }
    }

    fn open_annotation_dialog(
        &mut self,
        action: AnnotationBinding,
        step: AnnotationStep,
        previous: Option<AnnotationTarget>,
        proposal: AnnotationProposal,
        message: Option<String>,
    ) {
        let mut candidates = self.active_run.as_ref().map_or_else(Vec::new, |run| {
            annotation_candidates(run, &action, &step.id)
        });
        if !candidates
            .iter()
            .any(|candidate| candidate == &proposal.target)
        {
            candidates.push(proposal.target.clone());
        }
        let selected_candidate = (candidates.len() == 1).then_some(0);
        self.editors.annotation = Some(AnnotationDialog {
            mode: AnnotationDialogMode::Create,
            action,
            step,
            proposal: Some(proposal),
            previous,
            candidates,
            selected_candidate,
            label: String::new(),
            message,
        });
        // The label starts as the gate's proposed label and remains editable.
        if let Some(dialog) = &mut self.editors.annotation
            && let Some(proposal) = &dialog.proposal
        {
            dialog.label.clone_from(&proposal.proposed_label);
        }
        self.annotation_dialog_focus_pending = true;
    }

    fn report_annotation_ignored(&mut self, reason: &AnnotationIgnoreReason) {
        self.status_message = Some(format!("annotation action ignored: {reason}"));
    }

    pub fn begin_edit_annotation(&mut self, step_id: &str, annotation_id: &str) {
        if let Err(error) = self.ensure_writable() {
            self.status_message = Some(error);
            return;
        }
        let Some(run) = self.active_run.as_ref() else {
            return;
        };
        let Some(annotation) = run
            .record
            .step(step_id)
            .and_then(|step| {
                step.annotations
                    .iter()
                    .find(|annotation| annotation.id == annotation_id)
            })
            .cloned()
        else {
            return;
        };
        self.poll_tail_now();
        let Some(run) = self.active_run.as_ref() else {
            return;
        };
        let keys = AppLocalKeys::from_definition(&run.definition);
        let Some(action) = keys
            .bindings()
            .actions()
            .iter()
            .find(|action| action.selector == annotation.reference.selector)
            .cloned()
        else {
            self.status_message = Some(format!(
                "no annotation action is available for selector `{}`",
                annotation.reference.selector
            ));
            return;
        };
        let step = AnnotationStep {
            id: step_id.to_owned(),
            title: run
                .definition
                .steps
                .iter()
                .find(|step| step.id == step_id)
                .map_or_else(String::new, |step| step.title.clone()),
        };
        let target = annotation_target_from_reference(&annotation.reference);
        let mut candidates = annotation_candidates(run, &action, step_id);
        if let Some(target) = &target
            && !candidates.iter().any(|candidate| candidate == target)
        {
            candidates.push(target.clone());
        }
        let selected_candidate = target
            .as_ref()
            .and_then(|target| candidates.iter().position(|candidate| candidate == target));
        let proposal = target.map(|target| AnnotationProposal {
            action: action.clone(),
            target,
            step: step.clone(),
            proposed_label: annotation.label.clone(),
        });
        let message = proposal
            .is_none()
            .then(|| "This annotation has an unresolved association; choose a candidate or leave it unresolved.".to_owned());
        self.editors.annotation = Some(AnnotationDialog {
            mode: AnnotationDialogMode::Edit {
                annotation_id: annotation.id,
            },
            action,
            step,
            proposal,
            previous: None,
            candidates,
            selected_candidate,
            label: annotation.label,
            message,
        });
        self.annotation_dialog_focus_pending = true;
    }

    pub fn set_annotation_dialog_label(&mut self, label: String) {
        if let Some(dialog) = &mut self.editors.annotation {
            dialog.label = label;
        }
    }

    pub fn set_annotation_candidate(&mut self, selected: Option<usize>) {
        if let Some(dialog) = &mut self.editors.annotation {
            dialog.selected_candidate = selected;
        }
    }

    pub fn close_annotation_dialog(&mut self) {
        self.editors.annotation = None;
    }

    #[allow(clippy::too_many_lines)]
    pub fn confirm_annotation_dialog(&mut self) -> Result<(), String> {
        self.ensure_writable()?;
        let Some(dialog) = self.editors.annotation.clone() else {
            return Err("no annotation confirmation is open".to_owned());
        };
        if dialog.label.trim().is_empty() {
            self.set_annotation_dialog_error("annotation label is required");
            return Err("annotation label is required".to_owned());
        }
        let target = if dialog.candidates.is_empty() {
            let Some(proposal) = &dialog.proposal else {
                return Err(NO_OBSERVATION_MESSAGE.to_owned());
            };
            proposal.target.clone()
        } else {
            let Some(index) = dialog.selected_candidate else {
                let message = "select a candidate or leave the association unresolved".to_owned();
                self.set_annotation_dialog_error(&message);
                return Err(message);
            };
            let Some(target) = dialog.candidates.get(index).cloned() else {
                let message = "the selected candidate is no longer available".to_owned();
                self.set_annotation_dialog_error(&message);
                return Err(message);
            };
            target
        };
        let mut proposal = dialog
            .proposal
            .clone()
            .unwrap_or_else(|| AnnotationProposal {
                action: dialog.action.clone(),
                target: target.clone(),
                step: dialog.step.clone(),
                proposed_label: dialog.label.clone(),
            });
        if !dialog.action.accepts(&target) {
            let message = "the selected candidate belongs to another action".to_owned();
            self.set_annotation_dialog_error(&message);
            return Err(message);
        }
        proposal.proposed_label.clone_from(&dialog.label);
        proposal.target = target.clone();
        let decision = {
            let Some(run) = self.active_run.as_ref() else {
                return Err("no checklist run is open".to_owned());
            };
            let keys = AppLocalKeys::from_definition(&run.definition);
            keys.confirm(&proposal, &target)
        };
        let AnnotationDecision::Save { annotation } = decision else {
            let message =
                "the annotation target changed before confirmation; review it again".to_owned();
            self.set_annotation_dialog_error(&message);
            return Err(message);
        };
        let reference = {
            let Some(run) = self.active_run.as_ref() else {
                return Err("no checklist run is open".to_owned());
            };
            match reference_for_annotation_target(
                run,
                &annotation.target,
                dialog.action.probe.as_deref(),
            ) {
                Ok(reference) => reference,
                Err(message) => {
                    self.set_annotation_dialog_error(&message);
                    return Err(message);
                }
            }
        };
        if let Some(existing) = self.registration_ledger().current_registration(&reference)
            && existing.step_id != dialog.step.id
        {
            let message = format!(
                "this observation is already registered to step `{}`; reassign it instead",
                existing.step_id
            );
            self.set_annotation_dialog_error(&message);
            return Err(message);
        }
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            Self::note_edit(
                run,
                &dialog.step.id,
                now.clone(),
                Some("annotation edit".to_owned()),
            );
            let step = run.record.ensure_step(&dialog.step.id);
            match &dialog.mode {
                AnnotationDialogMode::Create => {
                    if let Some(existing) = step
                        .annotations
                        .iter_mut()
                        .find(|existing| existing.reference == reference)
                    {
                        existing.revise(
                            now,
                            annotation.label,
                            reference,
                            Some("app-local registration confirmed".to_owned()),
                        );
                        existing.provenance =
                            iss_logic::companion_run::RegistrationProvenance::User;
                        existing.rule = None;
                    } else {
                        if step.annotations.iter().any(|existing| {
                            existing.label == annotation.label && existing.reference == reference
                        }) {
                            let message =
                                "this label is already saved for the confirmed observation"
                                    .to_owned();
                            self.set_annotation_dialog_error(&message);
                            return Err(message);
                        }
                        let id = next_evidence_id(
                            companion_run::ANNOTATION_ID_PREFIX,
                            step.annotations
                                .iter()
                                .map(|annotation| annotation.id.as_str()),
                        );
                        step.add_annotation_at(
                            now,
                            companion_run::Annotation::new(id, annotation.label, reference),
                        );
                    }
                }
                AnnotationDialogMode::Edit { annotation_id } => {
                    let Some(existing) = step
                        .annotations
                        .iter_mut()
                        .find(|existing| existing.id == *annotation_id)
                    else {
                        let message = format!("annotation `{annotation_id}` no longer exists");
                        self.set_annotation_dialog_error(&message);
                        return Err(message);
                    };
                    if existing.label != annotation.label || existing.reference != reference {
                        existing.revise(
                            now,
                            annotation.label,
                            reference,
                            Some("annotation correction".to_owned()),
                        );
                    }
                }
            }
        }
        self.invalidate_registration_cache();
        self.persist_active_run()?;
        self.editors.annotation = None;
        Ok(())
    }

    pub fn save_unresolved_annotation(&mut self) -> Result<(), String> {
        self.ensure_writable()?;
        let Some(dialog) = self.editors.annotation.clone() else {
            return Err("no annotation confirmation is open".to_owned());
        };
        if dialog.label.trim().is_empty() {
            let message = "annotation label is required".to_owned();
            self.set_annotation_dialog_error(&message);
            return Err(message);
        }
        if dialog.candidates.is_empty() {
            let message = NO_OBSERVATION_MESSAGE.to_owned();
            self.set_annotation_dialog_error(&message);
            return Err(message);
        }
        let kind = match dialog.action.kind {
            AnnotationActionKind::Marker => "marker",
            AnnotationActionKind::ProbeSnapshot => "observation",
        };
        let reference = ObservationReference::new(
            self.active_run
                .as_ref()
                .map_or_else(String::new, |run| run.record.session_id.clone()),
            dialog.action.selector.clone(),
            dialog
                .action
                .probe
                .clone()
                .unwrap_or_else(|| "unresolved".to_owned()),
            kind,
        );
        let candidate_values = dialog
            .candidates
            .iter()
            .filter_map(AnnotationTarget::observation_reference)
            .cloned()
            .collect::<Vec<_>>();
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            Self::note_edit(
                run,
                &dialog.step.id,
                now.clone(),
                Some("annotation edit".to_owned()),
            );
            let step = run.record.ensure_step(&dialog.step.id);
            match &dialog.mode {
                AnnotationDialogMode::Create => {
                    let id = next_evidence_id(
                        companion_run::ANNOTATION_ID_PREFIX,
                        step.annotations
                            .iter()
                            .map(|annotation| annotation.id.as_str()),
                    );
                    let mut annotation =
                        companion_run::Annotation::new(id, dialog.label.clone(), reference);
                    annotation.revisions.push(Revision::new(
                        now.clone(),
                        Value::Null,
                        json!({
                            "label": dialog.label,
                            "association": "unresolved",
                            "candidates": candidate_values,
                        }),
                    ));
                    step.add_annotation_at(now, annotation);
                }
                AnnotationDialogMode::Edit { annotation_id } => {
                    let Some(existing) = step
                        .annotations
                        .iter_mut()
                        .find(|existing| existing.id == *annotation_id)
                    else {
                        return Err(format!("annotation `{annotation_id}` no longer exists"));
                    };
                    existing.revise(
                        now,
                        dialog.label,
                        reference,
                        Some("association left unresolved".to_owned()),
                    );
                    existing.revisions.push(Revision::new(
                        SystemRunClock.now().text,
                        Value::Null,
                        json!({
                            "association": "unresolved",
                            "candidates": candidate_values,
                        }),
                    ));
                }
            }
        }
        self.invalidate_registration_cache();
        self.persist_active_run()?;
        self.editors.annotation = None;
        Ok(())
    }

    fn set_annotation_dialog_error(&mut self, message: &str) {
        if let Some(dialog) = &mut self.editors.annotation {
            dialog.message = Some(message.to_owned());
        }
        self.status_message = Some(message.to_owned());
    }
}

impl CompanionApp {
    // ------------------------------------------------------------------
    // Completion, gaps, and review modes
    // ------------------------------------------------------------------

    #[must_use]
    pub fn run_access_view(&self) -> Option<crate::ui::completion::RunAccessView> {
        let run = self.active_run.as_ref()?;
        Some(crate::ui::completion::RunAccessView {
            mode: run.access.mode.as_str().to_owned(),
            read_only: run.is_read_only(),
            reason: run.access.reason.clone(),
            recorded_checklist: run.access.recorded_checklist.clone(),
            available_checklist: run.access.available_checklist.clone(),
        })
    }

    #[must_use]
    pub fn run_review_view(&self) -> Option<crate::ui::completion::RunReviewView> {
        let review = self.run_review.as_ref()?;
        Some(crate::ui::completion::RunReviewView {
            run_id: review.record.run_id.clone(),
            reason: review.reason.clone(),
            recorded_checklist: review.record.checklist.clone(),
            available_checklist: review
                .available
                .as_ref()
                .map(|loaded| loaded.identity.clone()),
            migration_available: review.available.is_some(),
        })
    }

    #[must_use]
    pub fn recovery_review_view(&self) -> Option<crate::ui::completion::RecoveryReviewView> {
        let recovery = self.recovery_review.as_ref()?;
        let range = recovery
            .loaded
            .recovery_plan
            .recoverable_range
            .as_ref()
            .map(|range| format!("lines {}..={}", range.start_line, range.end_line));
        let preserved_files = recovery
            .loaded
            .recovery_plan
            .preserved_files
            .iter()
            .map(|file| file.preserved_path.clone())
            .collect::<Vec<_>>();
        Some(crate::ui::completion::RecoveryReviewView {
            run_id: recovery.run_id.clone(),
            message: recovery.message.clone(),
            recoverable_range: range,
            preserved_files,
            can_recover: recovery.loaded.recoverable_record().is_some(),
        })
    }

    fn ensure_step_completion_reason(&mut self, step_id: &str) {
        if self.editors.step_completion_reasons.contains_key(step_id) {
            return;
        }
        let reason = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .and_then(step_terminal_reason)
            .unwrap_or_default();
        self.editors.step_completion_reasons.insert(
            step_id.to_owned(),
            crate::ui::editors::TextDraft::new(reason),
        );
    }

    #[must_use]
    pub fn step_completion_reason_text(&mut self, step_id: &str) -> String {
        self.ensure_step_completion_reason(step_id);
        self.editors
            .step_completion_reasons
            .get(step_id)
            .map_or_else(String::new, |draft| draft.text.clone())
    }

    pub fn set_step_completion_reason_text(&mut self, step_id: &str, text: String) {
        self.ensure_step_completion_reason(step_id);
        if let Some(draft) = self.editors.step_completion_reasons.get_mut(step_id) {
            draft.set(text);
        }
    }

    #[must_use]
    pub fn step_completion_reason_dirty(&self, step_id: &str) -> bool {
        self.editors
            .step_completion_reasons
            .get(step_id)
            .is_some_and(|draft| draft.dirty)
    }

    fn ensure_run_completion_reason(&mut self) {
        if self.editors.run_completion_reason.dirty
            || !self.editors.run_completion_reason.text.is_empty()
        {
            return;
        }
        if let Some(reason) = self
            .active_run
            .as_ref()
            .and_then(|run| run_terminal_reason(&run.record))
        {
            self.editors.run_completion_reason = crate::ui::editors::TextDraft::new(reason);
        }
    }

    #[must_use]
    pub fn run_completion_reason_text(&mut self) -> String {
        self.ensure_run_completion_reason();
        self.editors.run_completion_reason.text.clone()
    }

    pub fn set_run_completion_reason_text(&mut self, text: String) {
        self.ensure_run_completion_reason();
        self.editors.run_completion_reason.set(text);
    }

    #[must_use]
    pub fn step_completion_view(&mut self) -> Option<crate::ui::completion::StepCompletionView> {
        self.sync_active_integrity();
        let (step, step_run, read_only) = {
            let run = self.active_run.as_ref()?;
            let step = run
                .definition
                .steps
                .iter()
                .find(|step| step.id == run.current_step)?
                .clone();
            let step_run = run
                .record
                .step(&step.id)
                .cloned()
                .unwrap_or_else(|| companion_run::StepRun::new(step.id.clone()));
            (step, step_run, run.is_read_only())
        };
        let readiness = companion_run::step_readiness(&step, &step_run);
        let recorded_reason = step_terminal_reason(&step_run);
        let required_gap_count = readiness.required_gaps().len();
        let step_id = step.id.clone();
        self.ensure_step_completion_reason(&step_id);
        Some(crate::ui::completion::StepCompletionView {
            step_id: step_id.clone(),
            status: step_run.status,
            ready: readiness.ready,
            gap_summary: readiness.gap_summary(),
            required_gap_count,
            can_complete: readiness.ready && !read_only,
            can_complete_with_gaps: !readiness.ready && !read_only,
            can_mark_not_covered: step.allow_not_covered && !read_only,
            reason_text: self.step_completion_reason_text(&step_id),
            reason_dirty: self.step_completion_reason_dirty(&step_id),
            recorded_reason,
            error: self.completion_error.clone(),
        })
    }

    #[must_use]
    pub fn run_completion_view(&mut self) -> Option<crate::ui::completion::RunCompletionView> {
        self.sync_active_integrity();
        let (readiness, offer, violations, recorded_reason, read_only, status) = {
            let run = self.active_run.as_ref()?;
            (
                run.record.readiness(&run.definition),
                run.record.completion_offer(&run.definition),
                run.record
                    .persistence_order_violations(&run.definition)
                    .into_iter()
                    .map(|violation| violation.reason)
                    .collect::<Vec<_>>(),
                run_terminal_reason(&run.record),
                run.is_read_only(),
                run.record.completion,
            )
        };
        self.ensure_run_completion_reason();
        Some(crate::ui::completion::RunCompletionView {
            status,
            gap_summary: readiness.gap_summary(),
            required_gap_count: readiness.required_gaps().len(),
            incomplete_steps: readiness.incomplete_steps.clone(),
            persistence_order_valid: readiness.persistence_order_valid,
            persistence_violations: violations,
            session_complete: readiness.session_complete,
            readiness,
            offer: if read_only {
                CompletionOffer::NotReady
            } else {
                offer
            },
            reason_text: self.run_completion_reason_text(),
            reason_dirty: self.editors.run_completion_reason.dirty,
            recorded_reason,
            error: self.completion_error.clone(),
        })
    }

    #[must_use]
    pub fn run_gap_summary(&mut self) -> Option<GapSummary> {
        self.sync_active_integrity();
        let run = self.active_run.as_ref()?;
        Some(run.record.gap_summary(&run.definition))
    }

    #[must_use]
    pub fn step_gap_summary(&mut self, step_id: &str) -> Option<GapSummary> {
        self.sync_active_integrity();
        let run = self.active_run.as_ref()?;
        let step = run
            .definition
            .steps
            .iter()
            .find(|step| step.id == step_id)?;
        let step_run = run.record.step(step_id)?;
        Some(companion_run::step_readiness(step, step_run).gap_summary())
    }

    fn complete_step_status(
        &mut self,
        step_id: &str,
        status: CompletionStatus,
        reason: Option<String>,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        self.sync_active_integrity();
        let now = SystemRunClock.now().text;
        let result = {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            run.record
                .complete_step(&run.definition, step_id, now, status, reason)
                .map(|_| ())
                .map_err(|error| error.to_string())
        };
        let save_result = self.persist_active_run();
        match result {
            Ok(()) => {
                self.completion_error = None;
                if save_result.is_ok()
                    && let Some(draft) = self.editors.step_completion_reasons.get_mut(step_id)
                {
                    draft.mark_saved();
                }
                save_result
            }
            Err(error) => {
                self.completion_error = Some(error.clone());
                if let Err(save_error) = save_result {
                    return Err(format!(
                        "{error}; additionally the Run_Record is UNSAVED: {save_error}"
                    ));
                }
                Err(error)
            }
        }
    }

    pub fn complete_step_completed(&mut self, step_id: &str) -> Result<(), String> {
        self.complete_step_status(step_id, CompletionStatus::Complete, None)
    }

    /// Alias for the explicit per-step completion action.
    pub fn complete_step(&mut self, step_id: &str) -> Result<(), String> {
        self.complete_step_completed(step_id)
    }

    /// Completes the explicitly selected current step.
    pub fn complete_current_step(&mut self) -> Result<(), String> {
        let step_id = self
            .active_run
            .as_ref()
            .map(|run| run.current_step.clone())
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        self.complete_step_completed(&step_id)
    }

    /// Completes the current step with its gap reason.
    pub fn complete_current_step_with_gaps(&mut self) -> Result<(), String> {
        let step_id = self
            .active_run
            .as_ref()
            .map(|run| run.current_step.clone())
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        self.complete_step_with_gaps(&step_id)
    }

    pub fn complete_step_with_gaps(&mut self, step_id: &str) -> Result<(), String> {
        let reason = non_empty(&self.step_completion_reason_text(step_id));
        self.complete_step_status(step_id, CompletionStatus::CompleteWithGaps, reason)
    }

    pub fn complete_step_with_reason(
        &mut self,
        step_id: &str,
        reason: String,
    ) -> Result<(), String> {
        self.set_step_completion_reason_text(step_id, reason);
        self.complete_step_with_gaps(step_id)
    }

    pub fn mark_step_not_covered(&mut self, step_id: &str) -> Result<(), String> {
        let reason = non_empty(&self.step_completion_reason_text(step_id))
            .or_else(|| non_empty(&self.not_covered_editor_text(step_id)));
        self.complete_step_status(step_id, CompletionStatus::NotCovered, reason)
    }

    pub fn complete_run_completed(&mut self) -> Result<(), String> {
        self.complete_run_status(CompletionStatus::Completed, None)
    }

    /// Alias for the explicit run completion action.
    pub fn complete_run_now(&mut self) -> Result<(), String> {
        self.complete_run_completed()
    }

    /// Alias for the explicit run completion action.
    pub fn complete_run(&mut self) -> Result<(), String> {
        self.complete_run_completed()
    }

    pub fn complete_run_with_gaps(&mut self) -> Result<(), String> {
        let reason = non_empty(&self.run_completion_reason_text());
        self.complete_run_status(CompletionStatus::CompletedWithGaps, reason)
    }

    pub fn complete_run_with_reason(&mut self, reason: String) -> Result<(), String> {
        self.set_run_completion_reason_text(reason);
        self.complete_run_with_gaps()
    }

    fn complete_run_status(
        &mut self,
        status: CompletionStatus,
        reason: Option<String>,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        self.sync_active_integrity();
        let now = SystemRunClock.now().text;
        let result = {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            run.record
                .record_persistence_order_anomalies(&run.definition, now.clone());
            run.record
                .complete_run(&run.definition, now, status, reason)
                .map(|_| ())
                .map_err(|error| error.to_string())
        };
        let save_result = self.persist_active_run();
        match result {
            Ok(()) => {
                self.completion_error = None;
                if save_result.is_ok() {
                    self.editors.run_completion_reason.mark_saved();
                }
                save_result
            }
            Err(error) => {
                self.completion_error = Some(error.clone());
                if let Err(save_error) = save_result {
                    return Err(format!(
                        "{error}; additionally the Run_Record is UNSAVED: {save_error}"
                    ));
                }
                Err(error)
            }
        }
    }
}

fn step_terminal_reason(step: &companion_run::StepRun) -> Option<String> {
    let status = step.status.as_str();
    step.revisions
        .iter()
        .rev()
        .find(|revision| revision.new.as_str() == Some(status))
        .and_then(|revision| revision.reason.clone())
}

fn run_terminal_reason(record: &RunRecord) -> Option<String> {
    let status = record.completion.as_str();
    record
        .completion_revisions
        .iter()
        .rev()
        .find(|revision| revision.new.as_str() == Some(status))
        .and_then(|revision| revision.reason.clone())
}

fn recorded_review_definition(record: &RunRecord) -> ChecklistDefinition {
    let steps = record
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| ChecklistStep {
            id: step.step_id.clone(),
            order: u32::try_from(index + 1).unwrap_or(u32::MAX),
            phase: if step.step_id.contains("persistence-save") {
                Phase::PersistenceSave
            } else if step.step_id.contains("persistence-reload") {
                Phase::PersistenceReload
            } else if step.step_id.contains("persistence-dump") {
                Phase::PersistenceDump
            } else if step.step_id.contains("persistence-compare") {
                Phase::PersistenceCompare
            } else {
                Phase::Procedure
            },
            title: format!("Recorded step `{}`", step.step_id),
            instruction: "Read-only recorded step. The original Checklist_Definition is unavailable or incompatible; no instruction is inferred.".to_owned(),
            next_action: "Review the recorded evidence only; no new checklist progression is allowed.".to_owned(),
            source: "Run_Record (recorded checklist identity only)".to_owned(),
            expected: Vec::new(),
            required_markers: 0,
            observations: Vec::new(),
            fields: Vec::new(),
            screenshots: Vec::new(),
            cross_checks: Vec::new(),
            allow_not_covered: false,
        })
        .collect::<Vec<_>>();
    ChecklistDefinition {
        schema: record.checklist.schema,
        name: record.checklist.name.clone(),
        version: record.checklist.version,
        title: format!("Recorded {} (read-only)", record.checklist.name),
        probes: vec![record.probe.clone()],
        source: "Run_Record (recorded checklist identity only)".to_owned(),
        selectors: BTreeMap::new(),
        steps,
    }
}

impl CompanionApp {
    // ------------------------------------------------------------------
    // Screenshot evidence UI
    // ------------------------------------------------------------------

    fn screenshot_step_definition(&self, step_id: &str) -> Option<ChecklistStep> {
        self.active_run
            .as_ref()
            .and_then(|run| run.definition.steps.iter().find(|step| step.id == step_id))
            .cloned()
    }

    fn selected_screenshot_prompt(&self, step_id: &str) -> Option<ScreenshotPrompt> {
        let prompt_id = self.screenshot_prompt.as_deref()?;
        self.screenshot_step_definition(step_id).and_then(|step| {
            step.screenshots
                .into_iter()
                .find(|prompt| prompt.id == prompt_id)
        })
    }

    fn screenshot_reference_choices_for(
        &self,
        step_id: &str,
        selector_id: &str,
    ) -> Vec<ObservationReference> {
        let Some(run) = self.active_run.as_ref() else {
            return Vec::new();
        };
        let mut choices = Vec::new();
        if let Some(selector) = run.definition.selectors.get(selector_id) {
            if selector.kind == "marker" {
                if let Some(marker) =
                    latest_marker(run.tail.tail().records(), Some(run.record.probe.as_str()))
                    && let Ok(reference) =
                        marker_observation_reference(run, selector_id, &marker.reference(), None)
                {
                    choices.push(reference);
                }
            } else {
                let expected = run
                    .definition
                    .steps
                    .iter()
                    .find(|step| step.id == step_id)
                    .and_then(|step| {
                        step.observations
                            .iter()
                            .find(|observation| observation.selector == selector_id)
                    })
                    .and_then(|observation| observation.expected_id.as_ref());
                for group in plausible_candidates(
                    run.tail.tail().records(),
                    selector,
                    expected,
                    MarkerSelection::Latest,
                )
                .into_iter()
                .rev()
                {
                    choices.push(run_reference_from_selector(
                        &group.reference(&run.record.session_id, selector_id),
                    ));
                }
                if choices.is_empty()
                    && let Some(reference) = latest_reference(
                        run.tail.tail().records(),
                        &run.record.session_id,
                        selector_id,
                        selector,
                    )
                {
                    choices.push(run_reference_from_selector(&reference));
                }
            }
        }
        if let Some(step) = run.record.step(step_id) {
            for annotation in &step.annotations {
                if annotation.reference.selector == selector_id && !annotation.reference.is_empty()
                {
                    choices.push(annotation.reference.clone());
                }
            }
        }
        let mut unique = Vec::new();
        for choice in choices {
            if !unique.contains(&choice) {
                unique.push(choice);
            }
        }
        unique
    }

    fn ensure_screenshot_selection(&mut self, step_id: &str) {
        let Some(step) = self.screenshot_step_definition(step_id) else {
            self.screenshot_prompt = None;
            self.screenshot_reference = None;
            return;
        };
        let prompt_id = self
            .screenshot_prompt
            .clone()
            .filter(|id| step.screenshots.iter().any(|prompt| &prompt.id == id))
            .or_else(|| step.screenshots.first().map(|prompt| prompt.id.clone()));
        if self.screenshot_prompt != prompt_id {
            self.screenshot_prompt.clone_from(&prompt_id);
            self.screenshot_reference = None;
        }
        let Some(prompt) = prompt_id
            .as_deref()
            .and_then(|id| step.screenshots.iter().find(|prompt| prompt.id == id))
        else {
            self.screenshot_reference = None;
            return;
        };
        let choices = self.screenshot_reference_choices_for(step_id, &prompt.association);
        if self
            .screenshot_reference
            .as_ref()
            .is_some_and(|reference| !choices.contains(reference))
        {
            self.screenshot_reference = None;
        }
        if self.screenshot_reference.is_none() && choices.len() == 1 {
            self.screenshot_reference = choices.first().cloned();
        }
    }

    /// Selects the step that receives the next screenshot. This does not
    /// change checklist navigation or completion.
    pub fn select_screenshot_step(&mut self, step_id: &str) -> Result<(), String> {
        let Some(run) = self.active_run.as_ref() else {
            return Err("no checklist run is open".to_owned());
        };
        if !run.definition.steps.iter().any(|step| step.id == step_id) {
            return Err(format!("step `{step_id}` is not in the active checklist"));
        }
        self.screenshot_step = Some(step_id.to_owned());
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        self.ensure_screenshot_selection(step_id);
        Ok(())
    }

    /// Selects a declared prompt and clears an incompatible reference.
    pub fn select_screenshot_prompt(
        &mut self,
        step_id: &str,
        prompt_id: &str,
    ) -> Result<(), String> {
        let step = self
            .screenshot_step_definition(step_id)
            .ok_or_else(|| format!("step `{step_id}` is not in the active checklist"))?;
        if !step.screenshots.iter().any(|prompt| prompt.id == prompt_id) {
            return Err(format!(
                "screenshot prompt `{prompt_id}` is not declared by step `{step_id}`"
            ));
        }
        self.screenshot_step = Some(step_id.to_owned());
        self.screenshot_prompt = Some(prompt_id.to_owned());
        self.screenshot_reference = None;
        self.ensure_screenshot_selection(step_id);
        Ok(())
    }

    /// Selects one of the references returned by [`Self::screenshot_reference_choices`].
    pub fn select_screenshot_reference(
        &mut self,
        step_id: &str,
        index: usize,
    ) -> Result<(), String> {
        let prompt = self
            .selected_screenshot_prompt(step_id)
            .ok_or_else(|| "select a screenshot prompt first".to_owned())?;
        let choices = self.screenshot_reference_choices(step_id);
        let reference = choices.get(index).cloned().ok_or_else(|| {
            format!("screenshot observation candidate {index} is no longer available")
        })?;
        if reference.selector != prompt.association || reference.is_empty() {
            return Err("the selected observation does not satisfy the prompt".to_owned());
        }
        self.screenshot_reference = Some(reference);
        self.screenshot_error = None;
        Ok(())
    }

    /// Explicitly supplies an existing reference, for example from a saved
    /// annotation. It must be one of the current prompt's candidates.
    #[allow(clippy::needless_pass_by_value)]
    pub fn set_screenshot_reference(
        &mut self,
        step_id: &str,
        reference: ObservationReference,
    ) -> Result<(), String> {
        let choices = self.screenshot_reference_choices(step_id);
        let index = choices
            .iter()
            .position(|candidate| candidate == &reference)
            .ok_or_else(|| {
                "the supplied Observation_Reference is not an existing candidate for this prompt"
                    .to_owned()
            })?;
        self.select_screenshot_reference(step_id, index)
    }

    /// Existing `Marker/Probe_Snapshot` choices for the selected prompt.
    #[must_use]
    pub fn screenshot_reference_choices(&self, step_id: &str) -> Vec<ObservationReference> {
        self.selected_screenshot_prompt(step_id)
            .map_or_else(Vec::new, |prompt| {
                self.screenshot_reference_choices_for(step_id, &prompt.association)
            })
    }

    fn ensure_screenshot_caption(&mut self, step_id: &str) {
        self.editors
            .screenshot_captions
            .entry(step_id.to_owned())
            .or_default();
    }

    #[must_use]
    pub fn screenshot_caption(&mut self, step_id: &str) -> String {
        self.ensure_screenshot_caption(step_id);
        self.editors
            .screenshot_captions
            .get(step_id)
            .map_or_else(String::new, |draft| draft.text.clone())
    }

    pub fn set_screenshot_caption(&mut self, step_id: &str, text: String) {
        self.ensure_screenshot_caption(step_id);
        if let Some(draft) = self.editors.screenshot_captions.get_mut(step_id) {
            draft.set(text);
        }
    }

    #[must_use]
    pub fn screenshot_caption_dirty(&self, step_id: &str) -> bool {
        self.editors
            .screenshot_captions
            .get(step_id)
            .is_some_and(|draft| draft.dirty)
    }

    fn ensure_saved_screenshot_caption(&mut self, step_id: &str, screenshot_id: &str) {
        let key = (step_id.to_owned(), screenshot_id.to_owned());
        if self.editors.saved_screenshot_captions.contains_key(&key) {
            return;
        }
        let text = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .and_then(|step| {
                step.screenshots
                    .iter()
                    .find(|screenshot| screenshot.id == screenshot_id)
            })
            .and_then(|screenshot| screenshot.caption.clone())
            .unwrap_or_default();
        self.editors
            .saved_screenshot_captions
            .insert(key, crate::ui::editors::TextDraft::new(text));
    }

    #[must_use]
    pub fn saved_screenshot_caption(&mut self, step_id: &str, screenshot_id: &str) -> String {
        self.ensure_saved_screenshot_caption(step_id, screenshot_id);
        self.editors
            .saved_screenshot_captions
            .get(&(step_id.to_owned(), screenshot_id.to_owned()))
            .map_or_else(String::new, |draft| draft.text.clone())
    }

    pub fn set_saved_screenshot_caption(
        &mut self,
        step_id: &str,
        screenshot_id: &str,
        text: String,
    ) {
        self.ensure_saved_screenshot_caption(step_id, screenshot_id);
        if let Some(draft) = self
            .editors
            .saved_screenshot_captions
            .get_mut(&(step_id.to_owned(), screenshot_id.to_owned()))
        {
            draft.set(text);
        }
    }

    pub fn save_saved_screenshot_caption(
        &mut self,
        step_id: &str,
        screenshot_id: &str,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        self.ensure_saved_screenshot_caption(step_id, screenshot_id);
        let caption = self
            .editors
            .saved_screenshot_captions
            .get(&(step_id.to_owned(), screenshot_id.to_owned()))
            .map_or_default(|draft| non_empty(&draft.text));
        let now = SystemRunClock.now().text;
        let changed = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.step(step_id))
            .and_then(|step| {
                step.screenshots
                    .iter()
                    .find(|screenshot| screenshot.id == screenshot_id)
            })
            .is_some_and(|screenshot| screenshot.caption != caption);
        if !changed {
            return Ok(());
        }
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            run.record
                .edit_step_at(
                    step_id,
                    now.clone(),
                    Some("screenshot caption correction".to_owned()),
                    |step| {
                        if let Some(screenshot) = step
                            .screenshots
                            .iter_mut()
                            .find(|screenshot| screenshot.id == screenshot_id)
                        {
                            screenshot.revise_caption(
                                now,
                                caption,
                                Some("screenshot caption correction".to_owned()),
                            );
                        }
                    },
                )
                .map_err(|error| error.to_string())?;
        }
        self.persist_active_run()?;
        if let Some(draft) = self
            .editors
            .saved_screenshot_captions
            .get_mut(&(step_id.to_owned(), screenshot_id.to_owned()))
        {
            draft.mark_saved();
        }
        Ok(())
    }

    /// Corrects a saved screenshot's `Observation_Reference` without deleting
    /// the image. The new reference must already exist for the selected prompt.
    #[allow(clippy::needless_pass_by_value)]
    pub fn revise_screenshot_association(
        &mut self,
        step_id: &str,
        screenshot_id: &str,
        reference: ObservationReference,
        reason: Option<String>,
    ) -> Result<(), String> {
        self.ensure_writable()?;
        if reference.is_empty() {
            return Err("a screenshot association requires an existing observation".to_owned());
        }
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            let found = run
                .record
                .step(step_id)
                .is_some_and(|step| step.screenshots.iter().any(|shot| shot.id == screenshot_id));
            if !found {
                return Err(format!(
                    "screenshot `{screenshot_id}` is not saved on step `{step_id}`"
                ));
            }
            run.record
                .edit_step_at(
                    step_id,
                    now.clone(),
                    reason
                        .clone()
                        .or_else(|| Some("screenshot association correction".to_owned())),
                    |step| {
                        if let Some(screenshot) = step
                            .screenshots
                            .iter_mut()
                            .find(|shot| shot.id == screenshot_id)
                        {
                            screenshot.revise_association(now, Some(reference), reason);
                        }
                    },
                )
                .map_err(|error| error.to_string())?;
        }
        self.persist_active_run()
    }

    /// Uses the prompt/reference currently selected in the screenshot panel.
    pub fn revise_screenshot_to_selected(
        &mut self,
        step_id: &str,
        screenshot_id: &str,
    ) -> Result<(), String> {
        let reference = self
            .screenshot_reference
            .clone()
            .ok_or_else(|| "select an existing Observation_Reference first".to_owned())?;
        self.revise_screenshot_association(step_id, screenshot_id, reference, None)
    }

    fn next_screenshot_evidence_id(run: &ActiveRun, step_id: &str) -> String {
        let step = run.record.step(step_id);
        let ids = step
            .into_iter()
            .flat_map(|step| {
                step.screenshots
                    .iter()
                    .map(|screenshot| screenshot.id.as_str())
                    .chain(
                        step.screenshot_failures
                            .iter()
                            .map(|failure| failure.id.as_str()),
                    )
            })
            .collect::<Vec<_>>();
        next_evidence_id(companion_run::SCREENSHOT_ID_PREFIX, ids)
    }

    fn prepare_screenshot_association(
        &mut self,
        step_id: &str,
    ) -> Result<(ScreenshotAssociation, String), String> {
        self.ensure_writable()?;
        self.ensure_screenshot_selection(step_id);
        let prompt = self
            .selected_screenshot_prompt(step_id)
            .ok_or_else(|| "select a screenshot prompt before importing an image".to_owned())?;
        let reference = self.screenshot_reference.clone().ok_or_else(|| {
            "select an existing Marker or Probe_Snapshot Observation_Reference before importing an image"
                .to_owned()
        })?;
        if reference.selector != prompt.association || reference.is_empty() {
            return Err(format!(
                "the selected observation must satisfy prompt association `{}`",
                prompt.association
            ));
        }
        let caption = self.screenshot_caption(step_id);
        let mut association = ScreenshotAssociation::new(step_id, reference)
            .map_err(|error| error.to_string())?
            .with_prompt(prompt.id);
        if let Some(caption) = non_empty(&caption) {
            association = association.with_caption(caption);
        }
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        let evidence_id = Self::next_screenshot_evidence_id(run, step_id);
        Ok((association, evidence_id))
    }

    fn finish_screenshot_outcome(
        &mut self,
        step_id: &str,
        outcome: ScreenshotImportOutcome,
    ) -> Result<(), String> {
        self.finish_screenshot_outcome_with_source(step_id, outcome, None)
    }

    fn finish_screenshot_outcome_with_source(
        &mut self,
        step_id: &str,
        mut outcome: ScreenshotImportOutcome,
        source_meta: Option<ScreenshotSourceMeta>,
    ) -> Result<(), String> {
        if let (Some(source_meta), ScreenshotImportOutcome::Saved(saved)) =
            (source_meta, &mut outcome)
        {
            saved.evidence.screenshot_source = Some(source_meta);
        }
        let failure_message = outcome.error().map(ToString::to_string);
        if let ScreenshotImportOutcome::Failed(failed) = &outcome {
            let prompt_id = failed
                .failure
                .prompt_id
                .clone()
                .or_else(|| failed.association.prompt_id().map(str::to_owned))
                .unwrap_or_default();
            self.screenshot_retries.insert(
                failed.failure.id.clone(),
                ScreenshotRetry {
                    failure_id: failed.failure.id.clone(),
                    step_id: step_id.to_owned(),
                    prompt_id,
                    association: failed.association.clone(),
                    caption: failed.association.caption().map(str::to_owned),
                    source: failed.source.clone(),
                    source_path: failed.source_path.clone(),
                    error: failed.error.to_string(),
                },
            );
            self.screenshot_error = Some(failed.error.to_string());
        }
        let now = SystemRunClock.now().text;
        {
            let run = self
                .active_run
                .as_mut()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            Self::note_edit(
                run,
                step_id,
                now,
                Some("screenshot evidence imported".to_owned()),
            );
            outcome.add_to(&mut run.record);
            if let Some(saved) = outcome.evidence() {
                self.unsaved_screenshots.insert(saved.id.clone());
            }
        }
        let save_result = self.persist_active_run();
        match outcome {
            ScreenshotImportOutcome::Saved(saved) => {
                if let Err(error) = save_result {
                    return Err(format!(
                        "screenshot `{}` was copied, but its Run_Record is UNSAVED: {error}",
                        saved.evidence.id
                    ));
                }
                self.unsaved_screenshots.remove(&saved.evidence.id);
                self.screenshot_error = None;
                if let Some(draft) = self.editors.screenshot_captions.get_mut(step_id) {
                    draft.text.clear();
                    draft.mark_saved();
                }
                if let Some(prompt_id) = saved.evidence.prompt_id.as_deref() {
                    self.screenshot_retries.retain(|_, retry| {
                        retry.step_id != step_id || retry.prompt_id != prompt_id
                    });
                }
                self.status_message = Some(format!(
                    "screenshot `{}` saved at {}",
                    saved.evidence.id, saved.evidence.relative_path
                ));
                Ok(())
            }
            ScreenshotImportOutcome::Failed(failed) => {
                let message = failure_message.unwrap_or_else(|| failed.error.to_string());
                self.screenshot_error = Some(message.clone());
                self.status_message = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Explicit clipboard paste. The clipboard is read exactly once here and
    /// never by a timer or render path.
    pub fn paste_screenshot(&mut self, step_id: &str) -> Result<(), String> {
        let clipboard = ArboardClipboardImages;
        self.paste_screenshot_with(step_id, &clipboard)
    }

    /// Testable/explicit variant with an injected clipboard source.
    pub fn paste_screenshot_with(
        &mut self,
        step_id: &str,
        clipboard: &dyn ClipboardImages,
    ) -> Result<(), String> {
        let (association, evidence_id) = self.prepare_screenshot_association(step_id)?;
        let outcome = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            run.store
                .import_clipboard(evidence_id, association, clipboard)
        };
        self.finish_screenshot_outcome(step_id, outcome)
    }

    /// Alias that names the source explicitly.
    pub fn import_clipboard_screenshot(&mut self, step_id: &str) -> Result<(), String> {
        self.paste_screenshot(step_id)
    }

    /// Imports an explicitly supplied file path. The UI reaches this only after
    /// the user chose a file through the native picker.
    pub fn import_screenshot_file(
        &mut self,
        step_id: &str,
        source_path: &std::path::Path,
    ) -> Result<(), String> {
        let (association, evidence_id) = self.prepare_screenshot_association(step_id)?;
        let outcome = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            run.store.import_file(evidence_id, association, source_path)
        };
        self.finish_screenshot_outcome(step_id, outcome)
    }

    /// Opens the native picker only from an explicit user action.
    pub fn pick_screenshot_file(&mut self, step_id: &str) -> Result<(), String> {
        let picker = RfdFilePicker::new(None).with_title("Choose a PNG or JPEG screenshot");
        self.pick_screenshot_file_with(step_id, &picker)?;
        Ok(())
    }

    /// Picker variant returning `false` when the user cancels.
    pub fn pick_screenshot_file_with(
        &mut self,
        step_id: &str,
        picker: &dyn FilePicker,
    ) -> Result<bool, String> {
        let (association, evidence_id) = self.prepare_screenshot_association(step_id)?;
        let outcome = {
            let run = self
                .active_run
                .as_ref()
                .ok_or_else(|| "no checklist run is open".to_owned())?;
            run.store
                .pick_and_import_file(evidence_id, association, picker)
        };
        if let Some(outcome) = outcome {
            self.finish_screenshot_outcome(step_id, outcome)?;
            Ok(true)
        } else {
            self.status_message =
                Some("screenshot picker cancelled; no image was imported".to_owned());
            Ok(false)
        }
    }

    /// Retries a failed import using its original explicit source and a fresh
    /// destination name. The user must invoke this action explicitly.
    pub fn retry_screenshot_failure(&mut self, failure_id: &str) -> Result<(), String> {
        let clipboard = ArboardClipboardImages;
        self.retry_screenshot_failure_with(failure_id, &clipboard)
    }

    /// Retry variant with an injected clipboard for explicit paste retries.
    pub fn retry_screenshot_failure_with(
        &mut self,
        failure_id: &str,
        clipboard: &dyn ClipboardImages,
    ) -> Result<(), String> {
        let retry = self
            .screenshot_retries
            .get(failure_id)
            .cloned()
            .ok_or_else(|| {
                format!("no retry source is available for screenshot failure `{failure_id}`")
            })?;
        self.ensure_writable()?;
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        let evidence_id = Self::next_screenshot_evidence_id(run, &retry.step_id);
        let outcome = if let Some(path) = retry.source_path.as_deref() {
            run.store
                .import_file(evidence_id, retry.association.clone(), path)
        } else if retry
            .source
            .as_ref()
            .is_some_and(ScreenshotSource::is_clipboard)
        {
            run.store
                .import_clipboard(evidence_id, retry.association.clone(), clipboard)
        } else {
            return Err(
                "the original source is unavailable; choose Paste screenshot or Choose image file"
                    .to_owned(),
            );
        };
        self.screenshot_retries.remove(failure_id);
        self.finish_screenshot_outcome(&retry.step_id, outcome)
    }

    /// Loads or returns a cached egui texture. Pixels are read only from the
    /// authorized saved screenshot path and are never captured from a screen.
    pub fn screenshot_texture(
        &mut self,
        context: &egui::Context,
        relative_path: &str,
    ) -> Result<egui::TextureHandle, String> {
        if let Some(cached) = self.screenshot_previews.get(relative_path) {
            return cached.clone();
        }
        let result = {
            let Some(run) = self.active_run.as_ref() else {
                return Err("no checklist run is open".to_owned());
            };
            match run.store.read_screenshot_preview(relative_path) {
                Ok(ScreenshotPreviewPixels {
                    width,
                    height,
                    rgba,
                    ..
                }) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize],
                        &rgba,
                    );
                    Ok(context.load_texture(
                        format!("screenshot:{relative_path}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ))
                }
                Err(error) => Err(error.to_string()),
            }
        };
        self.screenshot_previews
            .insert(relative_path.to_owned(), result.clone());
        result
    }

    #[must_use]
    pub fn last_screenshot_error(&self) -> Option<&str> {
        self.screenshot_error.as_deref()
    }

    /// Complete screenshot panel state for the selected step.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn screenshot_panel_view(&mut self) -> Option<crate::ui::screenshots::ScreenshotPanelView> {
        let step_id = {
            let run = self.active_run.as_ref()?;
            self.screenshot_step
                .clone()
                .filter(|id| run.definition.steps.iter().any(|step| &step.id == id))
                .unwrap_or_else(|| run.current_step.clone())
        };
        self.screenshot_step = Some(step_id.clone());
        self.ensure_screenshot_selection(&step_id);
        let (step, definition, step_run, save_status) = {
            let run = self.active_run.as_ref()?;
            (
                self.screenshot_step_definition(&step_id)?,
                run.definition.clone(),
                run.record.step(&step_id).cloned(),
                if self.unsaved_screenshots.is_empty() {
                    run.save_status_text()
                } else {
                    format!(
                        "{}; {} screenshot(s) UNSAVED",
                        run.save_status_text(),
                        self.unsaved_screenshots.len()
                    )
                },
            )
        };
        let selected_prompt = self.selected_screenshot_prompt(&step_id);
        let references = self.screenshot_reference_choices(&step_id);
        let selected_reference = self.screenshot_reference.as_ref().and_then(|selected| {
            references
                .iter()
                .position(|reference| reference == selected)
        });
        let prompts = step
            .screenshots
            .iter()
            .map(|prompt| crate::ui::screenshots::ScreenshotPromptChoice {
                id: prompt.id.clone(),
                prompt: prompt.prompt.clone(),
                association_label: definition.selectors.get(&prompt.association).map_or_else(
                    || format!("{} (missing selector)", prompt.association),
                    |selector| selector.label.clone(),
                ),
                required: prompt.required,
                selected: Some(&prompt.id) == selected_prompt.as_ref().map(|prompt| &prompt.id),
            })
            .collect::<Vec<_>>();
        let prompt_text = selected_prompt
            .as_ref()
            .map_or_else(String::new, |prompt| prompt.prompt.clone());
        let association_label = selected_prompt.as_ref().map_or_else(String::new, |prompt| {
            definition.selectors.get(&prompt.association).map_or_else(
                || prompt.association.clone(),
                |selector| format!("{} ({})", selector.label, prompt.association),
            )
        });
        let read_only = self
            .active_run
            .as_ref()
            .is_some_and(ActiveRun::is_read_only);
        let mut blocked_reason = None;
        if read_only {
            blocked_reason = Some(format!(
                "{} mode: screenshots cannot be added or changed",
                self.active_run
                    .as_ref()
                    .map_or("read-only", |run| run.access.mode.as_str())
            ));
        } else if selected_prompt.is_none() {
            blocked_reason = Some("select a screenshot prompt first".to_owned());
        } else if references.is_empty() {
            blocked_reason = Some("no existing Marker/Probe_Snapshot is available".to_owned());
        } else if selected_reference.is_none() {
            blocked_reason = Some("select an existing Observation_Reference".to_owned());
        }
        let can_import = blocked_reason.is_none();
        let failures = step_run.as_ref().map_or_else(Vec::new, |step| {
            step.screenshot_failures
                .iter()
                .map(|failure| crate::ui::screenshots::ScreenshotFailureView {
                    id: failure.id.clone(),
                    prompt_id: failure.prompt_id.clone(),
                    at: failure.at.clone(),
                    reason: failure.reason.clone(),
                    source: self
                        .screenshot_retries
                        .get(&failure.id)
                        .and_then(|retry| retry.source.as_ref())
                        .map_or_else(
                            || "source not retained".to_owned(),
                            |source| source.label().to_owned(),
                        ),
                    retry_available: self.screenshot_retries.contains_key(&failure.id),
                })
                .collect::<Vec<_>>()
        });
        let saved_records = step_run
            .as_ref()
            .map_or_else(Vec::new, |step| step.screenshots.clone());
        let mut saved = Vec::new();
        for screenshot in saved_records {
            let caption = self.saved_screenshot_caption(&step_id, &screenshot.id);
            let caption_dirty = self
                .editors
                .saved_screenshot_captions
                .get(&(step_id.clone(), screenshot.id.clone()))
                .is_some_and(|draft| draft.dirty);
            let unsaved = self.unsaved_screenshots.contains(&screenshot.id);
            saved.push(crate::ui::screenshots::SavedScreenshotView {
                id: screenshot.id,
                relative_path: screenshot.relative_path.clone(),
                prompt_id: screenshot.prompt_id.clone(),
                reference_text: crate::ui::screenshots::screenshot_reference_text(
                    screenshot.reference.as_ref(),
                ),
                caption,
                caption_dirty,
                source: screenshot.source.clone(),
                source_modified_at: screenshot.source_modified_at.clone(),
                imported_at: screenshot.imported_at.clone(),
                format: screenshot.format,
                byte_length: screenshot.byte_length,
                save_status: if unsaved { "UNSAVED" } else { "saved" }.to_owned(),
                saved: !unsaved,
            });
        }
        Some(crate::ui::screenshots::ScreenshotPanelView {
            step_id: step_id.clone(),
            step_title: step.title,
            step_choices: definition
                .steps
                .iter()
                .map(|step| (step.id.clone(), step.title.clone()))
                .collect(),
            prompts,
            selected_prompt: self.screenshot_prompt.clone(),
            prompt_text,
            association_label,
            references: references
                .into_iter()
                .enumerate()
                .map(
                    |(index, reference)| crate::ui::screenshots::ScreenshotReferenceChoice {
                        index,
                        label: crate::ui::screenshots::screenshot_reference_text(Some(&reference)),
                        reference,
                    },
                )
                .collect(),
            selected_reference,
            caption: self.screenshot_caption(&step_id),
            caption_dirty: self.screenshot_caption_dirty(&step_id),
            can_import,
            blocked_reason,
            saved,
            failures,
            save_status,
            error: self.screenshot_error.clone(),
        })
    }

    /// Alias for the screenshot panel state.
    #[must_use]
    pub fn screenshot_view(&mut self) -> Option<crate::ui::screenshots::ScreenshotPanelView> {
        self.screenshot_panel_view()
    }
}

impl CompanionApp {
    /// Enumerates existing runs for the selected session without creating or
    /// modifying anything. Used when a definition disappeared or became
    /// incompatible and the normal checklist picker is no longer available.
    pub fn review_existing_runs(&mut self) -> Result<(), String> {
        let entry = self
            .selected_entry()
            .cloned()
            .ok_or_else(|| "select a session first".to_owned())?;
        let safety_roots = SafetyRoots::load(&self.config.repo_root, entry.backup_dir())
            .map_err(|error| format!("write-safety checks could not be established: {error}"))?;
        let paths = SessionPaths::new(
            self.catalog.output_root(),
            &entry.directory_name,
            &safety_roots,
        )
        .map_err(|error| format!("Session_Directory was rejected: {error}"))?;
        let companion_dir = paths.session_dir().join("companion");
        let entries = match fs::read_dir(&companion_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err("no Companion run records exist for this session".to_owned());
            }
            Err(error) => {
                return Err(format!(
                    "could not enumerate existing runs in `{}`: {error}",
                    companion_dir.display()
                ));
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            if !entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let run_id = entry.file_name().to_string_lossy().into_owned();
            let Ok(store) = RunStore::new(paths.clone(), &run_id) else {
                continue;
            };
            let loaded = store.load().map_err(|error| {
                format!("existing run `{run_id}` could not be read safely: {error}")
            })?;
            if let Some(record) = loaded.record() {
                if record.session_id != paths.session_id() {
                    continue;
                }
                let available = self
                    .library
                    .find_for_probe(&record.checklist.name, &record.probe)
                    .cloned();
                self.active_run = None;
                self.tail_status = None;
                self.run_review = Some(RunReview {
                    store,
                    record: record.clone(),
                    reason:
                        "the recorded checklist or session state is not available for a normal resume"
                            .to_owned(),
                    available,
                });
                self.status_message =
                    Some(format!("run `{run_id}` is available for read-only review"));
                return Ok(());
            }
            if loaded.has_damage() {
                self.active_run = None;
                self.tail_status = None;
                self.recovery_review = Some(RecoveryReview {
                    store,
                    loaded,
                    run_id: run_id.clone(),
                    message: format!(
                        "run `{run_id}` has a damaged or interrupted Run_Record; preserve it and confirm recovery"
                    ),
                });
                return Ok(());
            }
        }
        Err("no reviewable Companion run records exist for this session".to_owned())
    }

    pub fn cancel_run_review(&mut self) {
        self.run_review = None;
    }

    pub fn cancel_recovery(&mut self) {
        self.recovery_review = None;
    }

    /// Opens an incompatible or unavailable-definition record for review only.
    /// The synthetic definition contains only recorded step ids, so the current
    /// definition cannot reinterpret old annotations.
    pub fn open_run_review_read_only(&mut self) -> Result<(), String> {
        let review = self
            .run_review
            .take()
            .ok_or_else(|| "no Run_Record review is pending".to_owned())?;
        self.recovery_review = None;
        let entry = self
            .selected_entry()
            .cloned()
            .ok_or_else(|| "select a session first".to_owned())?;
        let recorded = review.record.checklist.clone();
        let available = review
            .available
            .as_ref()
            .map(|loaded| loaded.identity.clone());
        let definition = recorded_review_definition(&review.record);
        let (current_step, _) = restored_step(&definition, &review.record);
        let tail = new_tail(review.store.paths(), &entry);
        let attachment = review_attachment(
            &entry,
            review.store.paths().session_dir().to_path_buf(),
            &review.record,
            AttachmentMode::IntegrityGap,
        );
        let active = ActiveRun {
            attachment,
            definition,
            definition_id: recorded.clone(),
            store: review.store,
            record: review.record,
            tail,
            log_view: LogViewState::new(),
            current_step,
            last_save: None,
            notice: Some("Read-only review of the preserved Run_Record.".to_owned()),
            access: RunAccess::read_only(review.reason, recorded, available),
        };
        let mut active = active;
        let outcome = active.tail.poll_once();
        self.tail_status = Some(outcome.status);
        self.active_run = Some(active);
        self.editors = EditorState::default();
        self.editor_run_id = self
            .active_run
            .as_ref()
            .map(|run| run.record.run_id.clone());
        self.screenshot_step = self.active_run.as_ref().map(|run| run.current_step.clone());
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        self.status_message =
            Some("read-only review opened; all Run_Record write actions are disabled".to_owned());
        Ok(())
    }

    /// Starts a new run against the current definition and records the old run
    /// as superseded. No annotations, fields, screenshots, or statuses are
    /// copied: migration is explicit and non-destructive.
    pub fn start_explicit_migration(&mut self) -> Result<(), String> {
        let review = self
            .run_review
            .take()
            .ok_or_else(|| "no Run_Record migration is pending".to_owned())?;
        self.recovery_review = None;
        let loaded = review.available.ok_or_else(|| {
            "the recorded checklist has no compatible current definition for migration".to_owned()
        })?;
        let entry = self
            .selected_entry()
            .cloned()
            .ok_or_else(|| "select a session first".to_owned())?;
        let attachment = self
            .catalog
            .attach(
                &entry,
                Some(&ChecklistSelection::for_probe(
                    loaded.definition.name.clone(),
                    review.record.probe.clone(),
                )),
            )
            .map_err(|error| error.to_string())?;
        let mut active = new_run(review.store.paths(), &entry, &loaded, attachment)?;
        let old_run_id = review.record.run_id.clone();
        active.record.supersedes_run_id = Some(old_run_id.clone());
        let receipt = save_run(&mut active);
        active.last_save = Some(receipt.clone());
        active.notice = Some(format!(
            "Explicit migration started from run `{old_run_id}`; the old Run_Record and evidence were preserved and no evidence was copied."
        ));
        self.active_run = Some(active);
        self.editors = EditorState::default();
        self.editor_run_id = self
            .active_run
            .as_ref()
            .map(|run| run.record.run_id.clone());
        self.screenshot_step = self.active_run.as_ref().map(|run| run.current_step.clone());
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        self.status_message = Some(
            "explicit migration run started; the preserved old record remains read-only".to_owned(),
        );
        Ok(())
    }

    /// Confirms recovery of a damaged/interrupted record. The damaged files are
    /// preserved, a recovery record is written, and continued editing uses a
    /// fresh run id so the old directory is never overwritten.
    #[allow(clippy::too_many_lines)]
    pub fn confirm_recovery(&mut self) -> Result<(), String> {
        let recovery = self
            .recovery_review
            .take()
            .ok_or_else(|| "no Run_Record recovery is pending".to_owned())?;
        self.run_review = None;
        let recovered = recovery
            .loaded
            .recoverable_record()
            .ok_or_else(|| "the damaged Run_Record has no complete recoverable range".to_owned())?;
        let mut plan = recovery.loaded.recovery_plan.clone();
        plan.confirm();
        let outcome = recovery
            .store
            .recover(&plan, &recovered)
            .map_err(|error| error.to_string())?;
        if !outcome.is_saved() {
            return Err(outcome.error.map_or_else(
                || "recovery write failed".to_owned(),
                |error| error.to_string(),
            ));
        }
        let entry = self
            .selected_entry()
            .cloned()
            .ok_or_else(|| "select a session first".to_owned())?;
        let paths = recovery.store.paths().clone();
        let mut generator = RunIdGenerator::system();
        let run_paths = generator
            .next_unused_paths(&paths)
            .map_err(|error| format!("could not allocate a recovered run id: {error}"))?;
        let store = RunStore::new(paths, run_paths.run_id())
            .map_err(|error| format!("could not create recovered Run_Record store: {error}"))?;
        let mut record = recovered;
        let old_run_id = recovery.run_id.clone();
        run_paths.run_id().clone_into(&mut record.run_id);
        record.supersedes_run_id = Some(old_run_id.clone());
        let receipt = save_run_parts(&store, &mut record);
        let (definition, access, mode) = match self
            .library
            .find_for_probe(&record.checklist.name, &record.probe)
            .cloned()
        {
            Some(loaded) if loaded.identity == record.checklist => (
                loaded.definition,
                RunAccess::read_write(),
                AttachmentMode::NewRun,
            ),
            available => {
                let available_identity = available.as_ref().map(|loaded| loaded.identity.clone());
                (
                    recorded_review_definition(&record),
                    RunAccess::read_only(
                        "recovered checklist definition is unavailable or incompatible",
                        record.checklist.clone(),
                        available_identity,
                    ),
                    AttachmentMode::IntegrityGap,
                )
            }
        };
        let (current_step, _) = restored_step(&definition, &record);
        let attachment = review_attachment(
            &entry,
            store.paths().session_dir().to_path_buf(),
            &record,
            mode,
        );
        let tail = new_tail(store.paths(), &entry);
        self.active_run = Some(ActiveRun {
            attachment,
            definition,
            definition_id: record.checklist.clone(),
            store,
            record,
            tail,
            log_view: LogViewState::new(),
            current_step,
            last_save: Some(receipt),
            notice: Some(format!(
                "Recovered from run `{old_run_id}` into a new run; damaged files were preserved."
            )),
            access,
        });
        self.editors = EditorState::default();
        self.editor_run_id = self
            .active_run
            .as_ref()
            .map(|run| run.record.run_id.clone());
        self.reset_session_tracking();
        self.screenshot_step = self.active_run.as_ref().map(|run| run.current_step.clone());
        self.screenshot_prompt = None;
        self.screenshot_reference = None;
        self.status_message = Some(
            if self
                .active_run
                .as_ref()
                .is_some_and(ActiveRun::is_read_only)
            {
                "recovery created a new read-only run because the checklist is unavailable or incompatible"
                .to_owned()
            } else {
                "recovery completed into a new editable run".to_owned()
            },
        );
        Ok(())
    }
}

fn review_attachment(
    entry: &SessionEntry,
    session_dir: PathBuf,
    record: &RunRecord,
    mode: AttachmentMode,
) -> SessionAttachment {
    SessionAttachment {
        session: entry.clone(),
        session_dir,
        checklist: iss_logic::companion_session::ChecklistDefinitionSummary::new(
            record.checklist.name.clone(),
            vec![record.probe.clone()],
        ),
        probe: record.probe.clone(),
        mode,
    }
}

#[cfg(windows)]
fn default_known_folder_resolver() -> Arc<dyn KnownFolderResolver> {
    Arc::new(crate::platform::WindowsKnownFolderResolver::new())
}

#[cfg(not(windows))]
fn default_known_folder_resolver() -> Arc<dyn KnownFolderResolver> {
    Arc::new(|folder| {
        Err(crate::platform::KnownFolderError::new(
            folder,
            "Windows known folders are unavailable on this platform",
        ))
    })
}

#[cfg(windows)]
fn default_theme_source() -> Arc<dyn ThemeSource> {
    Arc::new(crate::platform::WindowsThemeSource::new())
}

#[cfg(not(windows))]
fn default_theme_source() -> Arc<dyn ThemeSource> {
    Arc::new(crate::platform::TestThemeSource::new(
        crate::platform::SystemTheme::Light,
    ))
}

#[cfg(windows)]
fn default_font_set() -> FontSet {
    let provider = crate::platform::WindowsFontProvider::new();
    crate::platform::discover_fonts(&provider)
}

#[cfg(not(windows))]
fn default_font_set() -> FontSet {
    FontSet::bundled()
}

#[cfg(windows)]
fn default_process_runner() -> Arc<dyn ProcessRunner> {
    Arc::new(crate::platform::WindowsProcessRunner::new())
}

#[cfg(not(windows))]
fn default_process_runner() -> Arc<dyn ProcessRunner> {
    Arc::new(crate::platform::TestProcessRunner::new())
}

impl CompanionApp {
    /// Applies the persisted theme, text size, spacing, and fonts to the egui
    /// context. The System theme follows the injected platform snapshot on
    /// every frame, so a Windows app-mode or high-contrast change is honored
    /// without rebuilding the app.
    pub fn apply_theme(&mut self, ctx: &egui::Context) {
        let snapshot = self.theme_source.snapshot();
        crate::ui::theme::apply(
            ctx,
            &self.screenshot_settings,
            snapshot,
            &self.font_set,
            self.font_revision,
            &mut self.applied_theme,
        );
    }

    /// Replaces the platform theme source. Existing applied state is
    /// invalidated so the new source is applied on the next frame.
    pub fn set_theme_source(&mut self, source: impl ThemeSource + 'static) {
        self.theme_source = Arc::new(source);
        self.applied_theme = None;
    }

    /// Re-runs platform font discovery and applies the new set on the next frame.
    pub fn refresh_fonts(&mut self) {
        self.font_set = default_font_set();
        self.font_revision = self.font_revision.wrapping_add(1);
        self.applied_theme = None;
    }

    /// Replaces the discovered font set. Existing applied state is
    /// invalidated so the new fonts are installed on the next frame.
    pub fn set_font_set(&mut self, fonts: FontSet) {
        self.font_set = fonts;
        self.font_revision = self.font_revision.wrapping_add(1);
        self.applied_theme = None;
    }

    /// The font files in use by the Workbench.
    #[must_use]
    pub fn font_set(&self) -> &FontSet {
        &self.font_set
    }

    /// The persisted settings used for theme, text size, spacing, log
    /// placement, and screenshot sources.
    #[must_use]
    pub fn workbench_settings(&self) -> &WorkbenchSettings {
        &self.screenshot_settings
    }

    /// Persists a new Light/Dark/System choice.
    pub fn set_theme_choice(&mut self, theme: Theme) -> Result<(), String> {
        self.update_workbench_settings(|settings| settings.theme = theme)
    }

    /// Persists a new text-size percentage.
    pub fn set_text_size_percent(&mut self, percent: u16) -> Result<(), String> {
        self.update_workbench_settings(|settings| settings.text_size_percent = percent)
    }

    /// Persists the normal or wide spacing choice.
    pub fn set_spacing(&mut self, spacing: Spacing) -> Result<(), String> {
        self.update_workbench_settings(|settings| settings.spacing = spacing)
    }

    /// The persisted Log_Viewer dock placement and size.
    #[must_use]
    pub fn log_viewer_settings(&self) -> &LogViewerSettings {
        &self.screenshot_settings.log_viewer
    }

    /// Persists a right or bottom Log_Viewer dock placement.
    pub fn set_log_viewer_placement(&mut self, placement: LogPlacement) -> Result<(), String> {
        self.update_workbench_settings(|settings| settings.log_viewer.placement = placement)
    }

    /// Persists the Log_Viewer share of its dock dimension.
    pub fn set_log_viewer_size_percent(&mut self, percent: u16) -> Result<(), String> {
        self.update_workbench_settings(|settings| settings.log_viewer.size_percent = percent)
    }

    /// UI-local Log_Viewer source, filters, and selected record.
    #[must_use]
    pub fn log_browser(&self) -> &LogBrowserState {
        &self.log_browser
    }

    /// Replaces the UI-local Log_Viewer source, filters, and selection.
    pub fn set_log_browser_state(&mut self, browser: LogBrowserState) {
        self.log_browser = browser;
    }

    /// Mutable filter/source access for Log_Viewer controls and tests.
    pub fn log_browser_mut(&mut self) -> &mut LogBrowserState {
        &mut self.log_browser
    }

    /// Pause/follow state for Pipeline Attempt output.
    #[must_use]
    pub fn attempt_log_view(&self) -> &LogViewState {
        &self.attempt_log_view
    }

    /// Mutable Pause/follow state for Pipeline Attempt output.
    pub fn attempt_log_view_mut(&mut self) -> &mut LogViewState {
        &mut self.attempt_log_view
    }

    /// Replaces the Attempt-output Pause/follow state after rendering.
    pub fn set_attempt_log_state(&mut self, state: LogViewState) {
        self.attempt_log_view = state;
    }

    /// Loads the current settings, applies one mutation, and atomically saves
    /// the result. Malformed settings are left untouched.
    fn update_workbench_settings(
        &mut self,
        update: impl FnOnce(&mut WorkbenchSettings),
    ) -> Result<(), String> {
        let pipeline = self.pipeline.as_ref().ok_or_else(|| {
            self.pipeline_error
                .clone()
                .unwrap_or_else(|| "the Workbench state directory is unavailable".to_owned())
        })?;
        let read = pipeline
            .load_settings()
            .map_err(|error| format!("Workbench settings could not be read: {error}"))?;
        if let Some(error) = read.error {
            return Err(format!(
                "Workbench settings are malformed and were left unchanged: {error}"
            ));
        }
        let mut settings = read.settings;
        update(&mut settings);
        let _receipt = pipeline
            .save_settings(&settings)
            .map_err(|error| format!("Workbench settings could not be saved: {error}"))?;
        self.screenshot_settings = settings;
        self.apply_screenshot_sources();
        self.screenshot_settings_error = None;
        self.applied_theme = None;
        Ok(())
    }

    /// Loads persisted Workbench settings once at startup. Malformed settings
    /// stay untouched and fall back to defaults, as required by the state
    /// policy.
    fn initialize_screenshot_settings(&mut self) {
        if let Ok(roots) = SafetyRoots::load(&self.config.repo_root, None) {
            self.screenshot_watch.set_safety_roots(roots);
        }
        let Some(pipeline) = self.pipeline.as_ref() else {
            self.screenshot_settings_error = self.pipeline_error.clone();
            return;
        };
        match pipeline.load_settings() {
            Ok(read) => {
                self.screenshot_settings = read.settings;
                self.screenshot_settings_error = read.error;
                self.apply_screenshot_sources();
            }
            Err(error) => {
                self.screenshot_settings_error =
                    Some(format!("Workbench settings could not be read: {error}"));
            }
        }
    }

    fn apply_screenshot_sources(&mut self) {
        let sources = self
            .screenshot_settings
            .screenshot_sources
            .iter()
            .map(WatchSource::from_setting)
            .collect::<Vec<_>>();
        self.screenshot_watch.set_sources(sources);
    }

    /// Replaces the injected screenshot directory lister. Existing candidate
    /// state is preserved; each source starts a fresh baseline.
    pub fn set_screenshot_lister(&mut self, lister: impl ScreenshotDirectoryLister + 'static) {
        let lister = Arc::new(lister);
        self.screenshot_lister = lister.clone();
        self.screenshot_watch.set_lister(lister);
    }

    /// Replaces the known-folder and Steam directory adapters used by
    /// explicit screenshot-source discovery.
    pub fn set_screenshot_discovery(
        &mut self,
        known_folders: Arc<dyn KnownFolderResolver>,
        directories: Arc<dyn DirectoryLister>,
    ) {
        self.screenshot_known_folders = known_folders;
        self.screenshot_directory_lister = directories;
    }

    /// Overrides the doctor-recorded Steam directory for discovery. Passing
    /// `None` restores reading `.iss/local.toml` on demand.
    pub fn set_screenshot_steam_dir(&mut self, steam_dir: Option<PathBuf>) {
        self.screenshot_steam_dir = steam_dir;
    }

    /// Configured screenshot sources and their watch status.
    #[must_use]
    pub fn screenshot_source_statuses(&self) -> Vec<SourceStatus> {
        self.screenshot_watch.source_statuses()
    }

    /// The last explicit discovery result. Discovery itself is never run by a
    /// timer; it is a user-action path through
    /// [`Self::discover_screenshot_source_candidates`].
    #[must_use]
    pub fn discovered_screenshot_sources(&self) -> &[ScreenshotFolderSource] {
        &self.screenshot_discovered_sources
    }

    /// A non-fatal settings or discovery diagnostic.
    #[must_use]
    pub fn screenshot_settings_error(&self) -> Option<&str> {
        self.screenshot_settings_error.as_deref()
    }

    /// Adds a `Screenshot_Source_Folder` and persists the choice. Discovery
    /// remains a separate user action.
    pub fn add_screenshot_source(
        &mut self,
        path: impl Into<PathBuf>,
        kind: ScreenshotSourceKind,
    ) -> Result<(), String> {
        let path = path.into();
        if path.as_os_str().is_empty() {
            return Err("the screenshot source path is empty".to_owned());
        }
        self.update_screenshot_sources(|sources| {
            let key = source_key(&path);
            if let Some(existing) = sources
                .iter_mut()
                .find(|source| source_key(Path::new(&source.path)) == key)
            {
                existing.enabled = true;
                existing.kind = kind;
            } else {
                sources.push(ScreenshotSourceSetting {
                    path: path.to_string_lossy().into_owned(),
                    enabled: true,
                    kind,
                });
            }
        })
    }

    /// Removes a configured source without touching the folder or its files.
    pub fn remove_screenshot_source(&mut self, path: impl Into<PathBuf>) -> Result<(), String> {
        let path = path.into();
        let key = source_key(&path);
        let mut found = false;
        self.update_screenshot_sources(|sources| {
            let before = sources.len();
            sources.retain(|source| source_key(Path::new(&source.path)) != key);
            found = sources.len() != before;
        })?;
        if found {
            Ok(())
        } else {
            Err(format!(
                "screenshot source `{}` is not configured",
                path.display()
            ))
        }
    }

    /// Enables or disables a configured source without deleting its setting.
    pub fn set_screenshot_source_enabled(
        &mut self,
        path: impl Into<PathBuf>,
        enabled: bool,
    ) -> Result<(), String> {
        let path = path.into();
        let key = source_key(&path);
        let mut found = false;
        self.update_screenshot_sources(|sources| {
            if let Some(source) = sources
                .iter_mut()
                .find(|source| source_key(Path::new(&source.path)) == key)
            {
                source.enabled = enabled;
                found = true;
            }
        })?;
        if found {
            Ok(())
        } else {
            Err(format!(
                "screenshot source `{}` is not configured",
                path.display()
            ))
        }
    }

    fn update_screenshot_sources(
        &mut self,
        update: impl FnOnce(&mut Vec<ScreenshotSourceSetting>),
    ) -> Result<(), String> {
        self.update_workbench_settings(|settings| update(&mut settings.screenshot_sources))
    }

    /// Lists known-folder and Steam candidates. This performs only read-only
    /// discovery and only when the caller invokes it, never from a timer.
    pub fn discover_screenshot_source_candidates(
        &mut self,
    ) -> Result<Vec<ScreenshotFolderSource>, String> {
        let steam_dir = match self.screenshot_steam_dir.clone() {
            Some(path) => Some(path),
            None => match read_steam_dir_from_local_config(&self.config.repo_root) {
                Ok(path) => path,
                Err(error) => {
                    let message = format!(
                        "the doctor's Steam directory could not be read from .iss/local.toml: {error}"
                    );
                    self.screenshot_settings_error = Some(message.clone());
                    return Err(message);
                }
            },
        };
        match discover_screenshot_sources_with(
            steam_dir.as_deref(),
            self.screenshot_known_folders.as_ref(),
            self.screenshot_directory_lister.as_ref(),
        ) {
            Ok(sources) => {
                self.screenshot_discovered_sources.clone_from(&sources);
                self.screenshot_settings_error = None;
                Ok(sources)
            }
            Err(error) => {
                let message = format!("Steam screenshot discovery failed: {error}");
                self.screenshot_settings_error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Pending tray candidates, newest capture first.
    #[must_use]
    pub fn screenshot_candidates(&self) -> Vec<crate::screenshots::watch::ScreenshotCandidate> {
        self.screenshot_watch.pending_candidates()
    }

    /// All candidates for the attached session, including attached/dismissed
    /// history, for review and tests.
    #[must_use]
    pub fn screenshot_candidate_history(
        &self,
    ) -> Vec<crate::screenshots::watch::ScreenshotCandidate> {
        self.screenshot_watch.candidates()
    }

    /// Looks up one candidate by id.
    #[must_use]
    pub fn screenshot_candidate(
        &self,
        id: &str,
    ) -> Option<crate::screenshots::watch::ScreenshotCandidate> {
        self.screenshot_watch.candidate(id).cloned()
    }

    /// Selects one of the candidate's listed suggestions. This is the
    /// keyboard/choice path when more than one observation is plausible.
    pub fn select_screenshot_candidate_suggestion(
        &mut self,
        id: &str,
        index: usize,
    ) -> Result<(), String> {
        self.screenshot_watch.select_candidate_suggestion(id, index)
    }

    /// Dismisses a candidate without copying it.
    pub fn dismiss_screenshot_candidate(&mut self, id: &str) -> Result<(), String> {
        self.screenshot_watch.dismiss(id)
    }

    /// Attaches a candidate through the existing screenshot importer. This
    /// method is reached only from an explicit user action.
    pub fn attach_screenshot_candidate(&mut self, id: &str) -> Result<(), String> {
        self.ensure_writable()?;
        let candidate = self
            .screenshot_watch
            .candidate(id)
            .cloned()
            .ok_or_else(|| format!("screenshot candidate `{id}` is no longer available"))?;
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        if candidate.session_id != run.record.session_id {
            return Err("the screenshot candidate belongs to another session".to_owned());
        }
        if !candidate.attach_ready() {
            return Err(
                "the screenshot candidate does not have a unique step, prompt, and observation"
                    .to_owned(),
            );
        }
        let step_id = candidate
            .selected_step
            .clone()
            .ok_or_else(|| "select a checklist step for this screenshot".to_owned())?;
        let prompt_id = candidate
            .selected_prompt_id
            .clone()
            .ok_or_else(|| "select a screenshot prompt for this screenshot".to_owned())?;
        let reference = candidate
            .selected_reference
            .clone()
            .ok_or_else(|| "select an observation for this screenshot".to_owned())?;
        let step = self
            .screenshot_step_definition(&step_id)
            .ok_or_else(|| format!("step `{step_id}` is not in the active checklist"))?;
        let prompt = step
            .screenshots
            .iter()
            .find(|prompt| prompt.id == prompt_id)
            .ok_or_else(|| {
                format!("screenshot prompt `{prompt_id}` is not declared by step `{step_id}`")
            })?;
        if reference.selector != prompt.association || reference.records.is_empty() {
            return Err(format!(
                "the selected observation does not satisfy prompt association `{}`",
                prompt.association
            ));
        }
        let association =
            ScreenshotAssociation::new(step_id.clone(), run_reference_from_selector(&reference))
                .map_err(|error| error.to_string())?
                .with_prompt(prompt.id.clone());
        let run = self
            .active_run
            .as_ref()
            .ok_or_else(|| "no checklist run is open".to_owned())?;
        let evidence_id = Self::next_screenshot_evidence_id(run, &step_id);
        let source_meta = candidate.source_meta();
        let outcome = run
            .store
            .import_file(evidence_id, association, &candidate.source_path);
        let attached_id = outcome.evidence().map(|evidence| evidence.id.clone());
        self.finish_screenshot_outcome_with_source(&step_id, outcome, Some(source_meta))?;
        let evidence_id = attached_id
            .ok_or_else(|| "the screenshot import did not produce evidence".to_owned())?;
        self.screenshot_watch.mark_attached(id, evidence_id)
    }

    /// Opens one enabled source folder in Explorer. This must only be called
    /// from an explicit user action; no polling or discovery path calls it.
    pub fn open_screenshot_source_folder(
        &mut self,
        path: impl Into<PathBuf>,
    ) -> Result<(), String> {
        let path = path.into();
        let status = self
            .screenshot_watch
            .source_status(&path)
            .ok_or_else(|| format!("screenshot source `{}` is not configured", path.display()))?;
        if !status.source.enabled {
            return Err(format!(
                "screenshot source `{}` is disabled",
                path.display()
            ));
        }
        if !status.availability.is_watchable() {
            return Err(format!(
                "screenshot source `{}` is unavailable: {}",
                path.display(),
                status.availability.reason().unwrap_or("unavailable")
            ));
        }
        let backup_dir = self
            .active_run
            .as_ref()
            .and_then(|run| run.record.session_evidence.metadata.backup_dir.clone());
        let roots = SafetyRoots::load(&self.config.repo_root, backup_dir.as_deref())
            .map_err(|error| format!("write-safety checks could not be established: {error}"))?;
        if let Some(resolved) = status.resolved_path.as_deref()
            && roots.classify(&resolved.to_string_lossy()) == iss_logic::path_guard::Decision::Ask
        {
            return Err(format!(
                "screenshot source `{}` resolves under a protected game, saves, or backup root",
                path.display()
            ));
        }
        let authorized = crate::platform::AuthorizedReadPath::authorize(&path, &roots)
            .map_err(|error| error.to_string())?;
        self.process_runner
            .open_folder(&authorized)
            .map_err(|error| error.to_string())
    }

    /// Opens the source folder of a tray candidate. This must only be called
    /// from an explicit user action.
    pub fn open_screenshot_candidate_folder(&mut self, id: &str) -> Result<(), String> {
        let candidate = self
            .screenshot_watch
            .candidate(id)
            .ok_or_else(|| format!("screenshot candidate `{id}` is no longer available"))?;
        self.open_screenshot_source_folder(candidate.folder.clone())
    }

    /// Loads a candidate preview from the read-only source path. It is never
    /// captured from a screen or window.
    pub fn screenshot_candidate_texture(
        &mut self,
        context: &egui::Context,
        id: &str,
    ) -> Result<egui::TextureHandle, String> {
        if let Some(cached) = self.screenshot_candidate_previews.get(id) {
            return cached.clone();
        }
        let candidate = self
            .screenshot_watch
            .candidate(id)
            .cloned()
            .ok_or_else(|| format!("screenshot candidate `{id}` is no longer available"))?;
        let result = image::open(&candidate.source_path)
            .map_err(|error| {
                format!(
                    "preview could not read {}: {error}",
                    candidate.source_path.display()
                )
            })
            .map(|image| {
                let image = image.thumbnail(640, 360).to_rgba8();
                let size = [image.width() as usize, image.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                context.load_texture(
                    format!("screenshot-candidate:{id}"),
                    color,
                    egui::TextureOptions::LINEAR,
                )
            });
        self.screenshot_candidate_previews
            .insert(id.to_owned(), result.clone());
        result
    }

    /// Polls enabled screenshot sources if the one-second interval has
    /// elapsed. Never opens a window or requests focus.
    pub fn poll_screenshot_watch_if_due(&mut self, now: Instant) {
        if self.next_screenshot_poll.is_some_and(|next| now < next) {
            return;
        }
        self.poll_screenshot_watch_at(now, system_unix_ms());
        self.next_screenshot_poll =
            Some(now + crate::screenshots::watch::SCREENSHOT_WATCH_INTERVAL);
    }

    /// Polls the watcher with the current system time.
    pub fn poll_screenshot_watch_now(&mut self) {
        self.poll_screenshot_watch_at(Instant::now(), system_unix_ms());
    }

    /// Runs the due check for every enabled source. Deterministic callers pass
    /// the instant and Unix time; the normal UI uses
    /// [`Self::poll_screenshot_watch_if_due`].
    pub fn poll_screenshot_watch_at(&mut self, now: Instant, now_unix_ms: u64) {
        self.sync_screenshot_session();
        let observations = {
            let Some(run) = self.active_run.as_ref() else {
                return;
            };
            tray_observations(run)
        };
        let Self {
            active_run,
            screenshot_watch,
            ..
        } = self;
        let Some(run) = active_run.as_ref() else {
            return;
        };
        let context = TrayContext {
            navigation_history: &run.record.navigation_history,
            observations: &observations,
            definition: &run.definition,
        };
        let _ = screenshot_watch.poll_if_due(now, now_unix_ms, Some(context));
    }

    fn sync_screenshot_session(&mut self) {
        let Some(run) = self.active_run.as_ref() else {
            if !self.screenshot_watch.session_id().is_empty() {
                self.screenshot_watch.end_session();
            }
            return;
        };
        let session_id = run.record.session_id.clone();
        let started_at = if run.record.session_evidence.header.started_at.is_empty() {
            run.record
                .session_evidence
                .metadata
                .started_at
                .clone()
                .unwrap_or_else(|| run.record.created_at.clone())
        } else {
            run.record.session_evidence.header.started_at.clone()
        };
        let session_start = unix_ms_from_rfc3339(&started_at).unwrap_or(0);
        if self.screenshot_watch.session_id() != session_id {
            self.screenshot_watch
                .begin_session(session_id, session_start);
            let backup_dir = run.record.session_evidence.metadata.backup_dir.clone();
            if let Ok(roots) = SafetyRoots::load(&self.config.repo_root, backup_dir.as_deref()) {
                self.screenshot_watch.set_safety_roots(roots);
            }
            self.screenshot_candidate_previews.clear();
        } else if self.screenshot_watch.session_id().is_empty() {
            self.screenshot_watch
                .begin_session(session_id, session_start);
        }
    }
}

fn system_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Collects every selector's current references, all field groups, and each
/// Marker interval. The tray's pure correlation then narrows these to the
/// capture-time window and the suggested step's prompts.
fn tray_observations(run: &ActiveRun) -> Vec<companion_selector::ObservationReference> {
    let records = run.tail.tail().records();
    let session_id = run.record.session_id.as_str();
    let mut references = Vec::new();
    for (selector_id, selector) in &run.definition.selectors {
        match selector.group {
            iss_logic::companion_selector::SelectorGroup::None => {
                for resolved in matching_records(records, selector) {
                    let marker = MarkerReference::from_record(&resolved.record, resolved.line);
                    references.push(companion_selector::ObservationReference {
                        session_id: session_id.to_owned(),
                        selector: selector_id.clone(),
                        probe: resolved.probe,
                        kind: resolved.kind,
                        records: vec![companion_selector::ObservationRecord {
                            seq: resolved.seq,
                            line: resolved.line,
                            t: resolved.t,
                            id: resolved.id,
                            context: resolved.context,
                        }],
                        marker,
                        layout_unverified: resolved.layout_unverified,
                    });
                }
            }
            iss_logic::companion_selector::SelectorGroup::Field => {
                references.extend(resolve_references(
                    records,
                    session_id,
                    selector_id,
                    selector,
                ));
            }
            iss_logic::companion_selector::SelectorGroup::MarkerInterval => {
                references.extend(resolve_references(
                    records,
                    session_id,
                    selector_id,
                    selector,
                ));
                for record in records {
                    if !matches!(record.body, RecordBody::Marker { .. }) {
                        continue;
                    }
                    references.extend(resolve_references_with_marker(
                        records,
                        session_id,
                        selector_id,
                        selector,
                        MarkerSelection::Sequence(record.seq),
                    ));
                }
            }
        }
    }
    for step in &run.record.steps {
        for annotation in &step.annotations {
            if !annotation.reference.is_empty() {
                references.push(selector_reference_from_run(&annotation.reference));
            }
        }
    }
    let mut unique = Vec::new();
    for reference in references {
        if !unique.contains(&reference) {
            unique.push(reference);
        }
    }
    unique
}

impl eframe::App for CompanionApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_if_due();
        self.poll_screenshot_watch_if_due(Instant::now());
        if self.pipeline.is_some() {
            let _ = self.poll_pipeline();
        }
        self.poll_background_work();
        let focused = ui.input(|input| input.focused);
        // `egui_wants_keyboard_input` is true for any focused widget, including
        // buttons. Only text entry may suppress App_Local_Hotkeys (Requirement 13.1).
        let text_input_active = ui.ctx().text_edit_focused();
        self.set_window_input_state(focused, text_input_active);
        if focused {
            let events = ui.input(|input| input.events.clone());
            for event in &events {
                let _ = self.handle_annotation_key_event(event, focused, text_input_active);
            }
        }
        crate::ui::render(self, ui);
        ui.ctx()
            .request_repaint_after(Duration::from_millis(TAIL_POLL_INTERVAL_MS));
    }
}

fn editor_value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn non_empty(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_owned())
}

fn resolve_log_validation(run: &ActiveRun, field: &StepField) -> FieldValidation {
    let Some(selector_id) = field.selector.as_deref() else {
        return validate_field_input(field, &log_input_without_reference(field));
    };
    let Some(selector) = run.definition.selectors.get(selector_id) else {
        return validate_field_input(field, &log_input_without_reference(field));
    };
    let Some(group) = latest(run.tail.tail().records(), selector) else {
        return validate_field_input(field, &log_input_without_reference(field));
    };
    let Some(record) = group.records.last() else {
        return validate_field_input(field, &log_input_without_reference(field));
    };
    let reference = group.reference(&run.record.session_id, selector_id);
    let reference = run_reference_from_selector(&reference);
    let document = serde_json::to_value(&record.record).unwrap_or(Value::Null);
    resolve_log_field(field, &reference, &document)
}

fn log_input_without_reference(field: &StepField) -> FieldInput {
    FieldInput {
        text: String::new(),
        value: None,
        unit: field.unit.clone(),
        provenance: Provenance::Log,
        origin: ValueOrigin::LogObservation,
        user_confirmed: false,
        reference: None,
        layout_unverified: false,
    }
}

fn resolve_cross_check_probe(
    run: &ActiveRun,
    prompt: &CrossCheckPrompt,
) -> (Option<Value>, Option<ObservationReference>, Option<String>) {
    let Some(selector) = run.definition.selectors.get(&prompt.selector) else {
        return (
            None,
            None,
            Some(format!("selector `{}` is not defined", prompt.selector)),
        );
    };
    let Some(group) = latest(run.tail.tail().records(), selector) else {
        return (None, None, None);
    };
    let reference = group.reference(&run.record.session_id, &prompt.selector);
    let reference = run_reference_from_selector(&reference);
    let Some(record) = group.records.last() else {
        return (
            None,
            Some(reference),
            Some("the observation has no records".to_owned()),
        );
    };
    let document = serde_json::to_value(&record.record).unwrap_or(Value::Null);
    match document.pointer(&prompt.value_pointer) {
        Some(value) => (Some(value.clone()), Some(reference), None),
        None => (
            None,
            Some(reference),
            Some(format!(
                "value_pointer `{}` did not resolve on the referenced record",
                prompt.value_pointer
            )),
        ),
    }
}

fn companion_annotation_target(
    run: &ActiveRun,
    action: &AnnotationBinding,
) -> Option<AnnotationTarget> {
    iss_logic::companion_annotation::resolve_annotation_target(
        &run.definition,
        run.tail.tail().records(),
        &run.record.session_id,
        action,
    )
}

fn annotation_candidates(
    run: &ActiveRun,
    action: &AnnotationBinding,
    step_id: &str,
) -> Vec<AnnotationTarget> {
    let Some(selector) = run.definition.selectors.get(&action.selector) else {
        return Vec::new();
    };
    match action.kind {
        AnnotationActionKind::Marker if selector.kind == "marker" => {
            let mut candidates =
                companion_selector::matching_records(run.tail.tail().records(), selector)
                    .into_iter()
                    .filter(|record| {
                        action
                            .probe
                            .as_deref()
                            .is_none_or(|probe| record.probe == probe)
                    })
                    .filter_map(|record| {
                        MarkerReference::from_record(&record.record, record.line).map(|marker| {
                            AnnotationTarget::Marker {
                                selector: action.selector.clone(),
                                reference: marker,
                            }
                        })
                    })
                    .collect::<Vec<_>>();
            candidates.reverse();
            candidates
        }
        AnnotationActionKind::ProbeSnapshot if selector.kind == "observation" => {
            let expected = run
                .definition
                .steps
                .iter()
                .find(|step| step.id == step_id)
                .and_then(|step| {
                    step.observations
                        .iter()
                        .find(|observation| observation.selector == action.selector)
                })
                .and_then(|observation| observation.expected_id.as_ref());
            let groups = plausible_candidates(
                run.tail.tail().records(),
                selector,
                expected,
                MarkerSelection::Latest,
            );
            groups
                .into_iter()
                .rev()
                .map(|group| {
                    AnnotationTarget::ProbeSnapshot(
                        group.reference(&run.record.session_id, &action.selector),
                    )
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

fn annotation_target_from_reference(reference: &ObservationReference) -> Option<AnnotationTarget> {
    if reference.kind == "marker" || reference.marker.is_some() {
        let marker = reference.marker.clone().or_else(|| {
            reference.records.first().and_then(|record| {
                Some(companion_run::MarkerReference::new(
                    record.seq,
                    record.line,
                    record.id.as_ref()?.as_u64()?,
                ))
            })
        })?;
        return Some(AnnotationTarget::Marker {
            selector: reference.selector.clone(),
            reference: selector_marker_from_run(&marker),
        });
    }
    (!reference.records.is_empty())
        .then(|| AnnotationTarget::ProbeSnapshot(selector_reference_from_run(reference)))
}

fn reference_for_annotation_target(
    run: &ActiveRun,
    target: &AnnotationTarget,
    probe: Option<&str>,
) -> Result<ObservationReference, String> {
    match target {
        AnnotationTarget::Marker {
            selector,
            reference,
        } => marker_observation_reference(run, selector, reference, probe),
        AnnotationTarget::ProbeSnapshot(reference) if !reference.records.is_empty() => {
            Ok(run_reference_from_selector(reference))
        }
        AnnotationTarget::ProbeSnapshot(_) => Err(NO_OBSERVATION_MESSAGE.to_owned()),
    }
}

fn selector_marker_from_run(marker: &companion_run::MarkerReference) -> MarkerReference {
    MarkerReference::new(marker.seq, marker.line, marker.number)
}

fn run_marker_from_selector(marker: &MarkerReference) -> companion_run::MarkerReference {
    companion_run::MarkerReference::new(marker.seq, marker.line, marker.number)
}

fn run_reference_from_selector(
    reference: &companion_selector::ObservationReference,
) -> ObservationReference {
    ObservationReference {
        session_id: reference.session_id.clone(),
        selector: reference.selector.clone(),
        probe: reference.probe.clone(),
        kind: reference.kind.clone(),
        records: reference
            .records
            .iter()
            .map(|record| ObservationRecordRef {
                seq: record.seq,
                line: record.line,
                t: record.t.clone(),
                id: record.id.clone(),
                context: record.context.clone(),
            })
            .collect(),
        marker: reference.marker.as_ref().map(run_marker_from_selector),
        layout_unverified: reference.layout_unverified,
    }
}

fn selector_reference_from_run(
    reference: &ObservationReference,
) -> companion_selector::ObservationReference {
    companion_selector::ObservationReference {
        session_id: reference.session_id.clone(),
        selector: reference.selector.clone(),
        probe: reference.probe.clone(),
        kind: reference.kind.clone(),
        records: reference
            .records
            .iter()
            .map(|record| companion_selector::ObservationRecord {
                seq: record.seq,
                line: record.line,
                t: record.t.clone(),
                id: record.id.clone(),
                context: record.context.clone(),
            })
            .collect(),
        marker: reference.marker.as_ref().map(selector_marker_from_run),
        layout_unverified: reference.layout_unverified,
    }
}

fn marker_observation_reference(
    run: &ActiveRun,
    selector_id: &str,
    marker: &MarkerReference,
    probe: Option<&str>,
) -> Result<ObservationReference, String> {
    for (index, record) in run.tail.tail().records().iter().enumerate() {
        if record.seq != marker.seq || index + 1 != marker.line {
            continue;
        }
        let RecordBody::Marker { data } = &record.body else {
            continue;
        };
        if data.number != marker.number {
            continue;
        }
        if probe.is_some_and(|probe| record.probe != probe) {
            continue;
        }
        let record_ref = ObservationRecordRef::new(record.seq, index + 1, record.t.clone())
            .with_id(json!(marker.number));
        return Ok(ObservationReference::new(
            run.record.session_id.clone(),
            selector_id,
            record.probe.clone(),
            "marker",
        )
        .with_record(record_ref)
        .with_marker(run_marker_from_selector(marker)));
    }
    Err(format!(
        "Marker #{} (seq {}, line {}) is no longer present after the refresh",
        marker.number, marker.seq, marker.line
    ))
}

fn anomaly_revision_value(step_id: &str, anomaly: &Anomaly) -> Value {
    json!({
        "step_id": step_id,
        "at": anomaly.at,
        "description": anomaly.description,
        "effect_on_coverage": anomaly.effect_on_coverage,
        "reference": anomaly.reference,
        "resolved": anomaly.resolved,
    })
}

#[allow(clippy::too_many_lines)]
fn registration_candidates(run: &ActiveRun) -> Vec<Registrable> {
    let records = run.tail.tail().records();
    if records.is_empty() {
        return Vec::new();
    }
    let definition = &run.definition;
    let session_id = run.record.session_id.as_str();
    let closed = run.tail.tail().closed();
    let line_by_seq = run
        .tail
        .tail()
        .record_entries()
        .iter()
        .map(|entry| (entry.record.seq, entry.line))
        .collect::<BTreeMap<_, _>>();
    let actions = iss_logic::companion_annotation::AnnotationBindings::from_definition(definition);
    let action_selectors = actions
        .actions()
        .iter()
        .map(|action| action.selector.as_str())
        .collect::<BTreeSet<_>>();
    let markers = records
        .iter()
        .filter(|record| matches!(record.body, RecordBody::Marker { .. }))
        .collect::<Vec<_>>();
    let mut registrables = Vec::new();

    for (selector_id, selector) in &definition.selectors {
        let registration_selector = selector.kind == "marker"
            || (selector.kind == "observation" && action_selectors.contains(selector_id.as_str()));
        if !registration_selector {
            continue;
        }

        if selector.kind == "marker" {
            for record in records {
                let RecordBody::Marker { data } = &record.body else {
                    continue;
                };
                if !iss_logic::companion_selector::record_matches(record, selector) {
                    continue;
                }
                let line = line_by_seq
                    .get(&record.seq)
                    .copied()
                    .unwrap_or_else(|| usize::try_from(record.seq).unwrap_or(usize::MAX - 1) + 1);
                let marker = companion_run::MarkerReference::new(record.seq, line, data.number);
                let reference = ObservationReference::new(
                    session_id,
                    selector_id,
                    record.probe.clone(),
                    "marker",
                )
                .with_record(
                    ObservationRecordRef::new(record.seq, line, record.t.clone())
                        .with_id(json!(data.number)),
                )
                .with_marker(marker);
                registrables.push(Registrable::marker(reference));
            }
            continue;
        }

        match selector.group {
            SelectorGroup::None => {
                for resolved in matching_records(records, selector) {
                    let marker = resolved.record.body.kind_name();
                    let reference = ObservationReference::new(
                        session_id,
                        selector_id,
                        resolved.probe,
                        resolved.kind,
                    )
                    .with_record(
                        ObservationRecordRef::new(resolved.seq, resolved.line, resolved.t)
                            .with_id(resolved.id.unwrap_or(Value::Null)),
                    );
                    registrables.push(Registrable::probe_snapshot(reference));
                    let _ = marker;
                }
            }
            SelectorGroup::Field => {
                let references = resolve_references(records, session_id, selector_id, selector);
                let last = references.len().saturating_sub(1);
                for (index, reference) in references.into_iter().enumerate() {
                    if reference.records.is_empty() {
                        continue;
                    }
                    let complete = closed || index < last;
                    if complete {
                        registrables.push(Registrable::grouped_snapshot(
                            run_reference_from_selector(&reference),
                            true,
                        ));
                    }
                }
            }
            SelectorGroup::MarkerInterval => {
                for marker_record in &markers {
                    if selector
                        .probe
                        .as_deref()
                        .is_some_and(|probe| marker_record.probe != probe)
                    {
                        continue;
                    }
                    let references = resolve_references_with_marker(
                        records,
                        session_id,
                        selector_id,
                        selector,
                        MarkerSelection::Sequence(marker_record.seq),
                    );
                    for reference in references {
                        if reference.records.is_empty() {
                            continue;
                        }
                        let later_marker = markers.iter().any(|candidate| {
                            candidate.seq > marker_record.seq
                                && selector
                                    .probe
                                    .as_deref()
                                    .is_none_or(|probe| candidate.probe == probe)
                        });
                        if closed || later_marker {
                            registrables.push(Registrable::grouped_snapshot(
                                run_reference_from_selector(&reference),
                                true,
                            ));
                        }
                    }
                }
            }
        }
    }
    registrables
}

fn registrable_group(run: &ActiveRun, registrable: &Registrable) -> bool {
    run.definition
        .selectors
        .get(registrable.selector())
        .is_some_and(|selector| selector.group != SelectorGroup::None)
}

fn registration_label(definition: &ChecklistDefinition, registrable: &Registrable) -> String {
    if registrable.is_marker() {
        let number = registrable
            .reference()
            .records
            .first()
            .and_then(|record| record.id.as_ref())
            .and_then(Value::as_u64);
        return number.map_or_else(|| "Marker".to_owned(), |number| format!("Marker #{number}"));
    }
    definition
        .selectors
        .get(registrable.selector())
        .map_or_else(
            || registrable.selector().to_owned(),
            |selector| selector.label.clone(),
        )
}

fn next_registration_id(record: &RunRecord) -> String {
    let existing = record
        .steps
        .iter()
        .flat_map(|step| {
            step.annotations
                .iter()
                .map(|annotation| annotation.id.clone())
        })
        .collect::<Vec<_>>();
    next_evidence_id(
        companion_run::ANNOTATION_ID_PREFIX,
        existing.iter().map(String::as_str),
    )
}

fn registration_rule_from_label(label: Option<&str>) -> Option<RegistrationRule> {
    match label {
        Some("marker-slot") => Some(RegistrationRule::MarkerSlot),
        Some("snapshot-slot") => Some(RegistrationRule::SnapshotSlot),
        Some("grouped-snapshot") => Some(RegistrationRule::GroupedSnapshot),
        _ => None,
    }
}

fn default_draft(entry: &SessionEntry) -> ChecklistDraft {
    if entry.loaded_probes.len() == 1 && entry.compatible_checklists.len() == 1 {
        let checklist = &entry.compatible_checklists[0];
        let probe = entry.loaded_probes[0].clone();
        if checklist.probes.iter().any(|candidate| candidate == &probe) {
            return ChecklistDraft {
                checklist_name: Some(checklist.name.clone()),
                probe: Some(probe),
            };
        }
    }
    ChecklistDraft::default()
}

fn eligible_probes(entry: &SessionEntry, checklist_name: &str) -> Vec<String> {
    let mut probes = entry
        .compatible_checklists
        .iter()
        .filter(|checklist| checklist.name == checklist_name)
        .flat_map(|checklist| checklist.probes.iter())
        .filter(|probe| entry.loaded_probes.iter().any(|loaded| loaded == *probe))
        .cloned()
        .collect::<Vec<_>>();
    probes.sort();
    probes.dedup();
    probes
}

struct ExistingRun {
    store: RunStore,
    record: RunRecord,
}

enum ResumeLookup {
    Exact(ExistingRun),
    Review(RunReview),
    Recovery(RecoveryReview),
    None,
}

/// Finds an exact resumable run. A same-checklist version/hash mismatch is
/// returned for explicit read-only/migration choice, and a damaged run is
/// returned for recovery confirmation; neither is silently reinterpreted.
#[allow(clippy::too_many_lines)]
fn find_resume_run(
    paths: &SessionPaths,
    identity: &DefinitionId,
    probe: &str,
    available: &LoadedChecklist,
) -> Result<ResumeLookup, String> {
    let companion_dir = paths.session_dir().join("companion");
    let entries = match fs::read_dir(&companion_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ResumeLookup::None);
        }
        Err(error) => {
            return Err(format!(
                "could not enumerate existing runs in `{}`: {error}",
                companion_dir.display()
            ));
        }
    };

    let mut exact = None;
    let mut review = None;
    let mut recovery = None;
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "could not enumerate existing runs in `{}`: {error}",
                companion_dir.display()
            )
        })?;
        let file_type = entry.file_type().map_err(|error| {
            format!(
                "could not inspect existing run `{}`: {error}",
                entry.path().display()
            )
        })?;
        if !file_type.is_dir() {
            continue;
        }
        let run_id = entry.file_name().to_string_lossy().into_owned();
        let store = match RunStore::new(paths.clone(), &run_id) {
            Ok(store) => store,
            Err(RunStoreError::InvalidRunId { .. }) => continue,
            Err(error) => {
                return Err(format!(
                    "existing run directory `{run_id}` cannot be inspected safely: {error}"
                ));
            }
        };
        let loaded = store.load().map_err(|error| {
            format!("existing run `{run_id}` could not be read safely: {error}")
        })?;
        if let Some(record) = loaded.record() {
            if record.session_id != paths.session_id() || record.probe != probe {
                continue;
            }
            if record.checklist == *identity {
                let candidate = ExistingRun {
                    store,
                    record: record.clone(),
                };
                let replace = exact.as_ref().is_none_or(|current: &ExistingRun| {
                    (
                        record.updated_at.clone(),
                        record.created_at.clone(),
                        record.run_id.clone(),
                    ) > (
                        current.record.updated_at.clone(),
                        current.record.created_at.clone(),
                        current.record.run_id.clone(),
                    )
                });
                if replace {
                    exact = Some(candidate);
                }
            } else if record.checklist.name == identity.name && review.is_none() {
                review = Some(RunReview {
                    store,
                    record: record.clone(),
                    reason: format!(
                        "run `{run_id}` uses checklist version {}/{}/{} (hash {}), but the loaded definition is version {}/{}/{} (hash {})",
                        record.checklist.name,
                        record.checklist.version,
                        record.checklist.schema,
                        record.checklist.sha256,
                        identity.name,
                        identity.version,
                        identity.schema,
                        identity.sha256
                    ),
                    available: Some(available.clone()),
                });
            }
        } else if let Some(recoverable) = loaded.recoverable_record()
            && recoverable.session_id == paths.session_id()
            && recoverable.probe == probe
            && recoverable.checklist.name == identity.name
            && recovery.is_none()
        {
            recovery = Some(RecoveryReview {
                store,
                loaded,
                run_id: run_id.clone(),
                message: format!(
                    "run `{run_id}` has a damaged or interrupted Run_Record; preserve it and confirm recovery"
                ),
            });
        }
    }

    if let Some(exact) = exact {
        return Ok(ResumeLookup::Exact(exact));
    }
    if let Some(review) = review {
        return Ok(ResumeLookup::Review(review));
    }
    if let Some(recovery) = recovery {
        return Ok(ResumeLookup::Recovery(recovery));
    }
    Ok(ResumeLookup::None)
}

fn resume_run(
    existing: ExistingRun,
    entry: &SessionEntry,
    loaded: &LoadedChecklist,
    attachment: SessionAttachment,
) -> Result<ActiveRun, String> {
    let resumed = existing.store.resume().map_err(|error| {
        format!(
            "could not resume run `{}`: {error}",
            existing.store.run_id()
        )
    })?;
    let mut record = resumed.record;
    let (current_step, restored) = restored_step(&loaded.definition, &record);
    let notice = if restored {
        format!("Resumed the last explicitly selected step `{current_step}`.")
    } else {
        format!(
            "Run resumed; stored step `{}` is unavailable, so step `{current_step}` is shown without changing the record.",
            record.current_step
        )
    };
    if record.navigation_history.is_empty() && !current_step.is_empty() {
        let at = if !record.session_evidence.header.started_at.is_empty() {
            record.session_evidence.header.started_at.clone()
        } else if let Some(started_at) = record.session_evidence.metadata.started_at.clone() {
            started_at
        } else {
            record.created_at.clone()
        };
        record
            .navigation_history
            .push(NavigationEntry::new(at, current_step.clone()));
    }
    let tail = new_tail(existing.store.paths(), entry);
    Ok(ActiveRun {
        attachment,
        definition: loaded.definition.clone(),
        definition_id: loaded.identity.clone(),
        store: existing.store,
        record,
        tail,
        log_view: LogViewState::new(),
        current_step,
        last_save: None,
        notice: Some(notice),
        access: RunAccess::read_write(),
    })
}

fn new_run(
    paths: &SessionPaths,
    entry: &SessionEntry,
    loaded: &LoadedChecklist,
    attachment: SessionAttachment,
) -> Result<ActiveRun, String> {
    let mut active = build_new_run(paths, entry, loaded, attachment)?;
    active.last_save = Some(save_run(&mut active));
    Ok(active)
}

/// Builds a new in-memory Run_Record and its RunStore without writing it.
/// The caller decides whether to save immediately or first attach Pipeline
/// evidence, so a passed real run can produce one complete schema-2 record.
fn build_new_run(
    paths: &SessionPaths,
    entry: &SessionEntry,
    loaded: &LoadedChecklist,
    attachment: SessionAttachment,
) -> Result<ActiveRun, String> {
    let mut generator = RunIdGenerator::system();
    let run_paths = generator
        .next_unused_paths(paths)
        .map_err(|error| format!("could not allocate a run id: {error}"))?;
    let store = RunStore::new(paths.clone(), run_paths.run_id())
        .map_err(|error| format!("could not create the Run_Record store: {error}"))?;
    let now = SystemRunClock.now();
    let session_id = entry
        .session_id()
        .unwrap_or(&entry.directory_name)
        .to_owned();
    let mut record = RunRecord::new(
        store.run_id(),
        session_id,
        loaded.identity.clone(),
        attachment.probe.clone(),
        env!("CARGO_PKG_VERSION"),
        now.text.clone(),
    );
    let first_step = loaded
        .definition
        .steps
        .first()
        .map_or_else(String::new, |step| step.id.clone());
    record.current_step.clone_from(&first_step);
    for step in &loaded.definition.steps {
        record.ensure_step(&step.id);
    }
    record.session_evidence = session_evidence(entry);

    if !first_step.is_empty() {
        let navigation_at = if !record.session_evidence.header.started_at.is_empty() {
            record.session_evidence.header.started_at.clone()
        } else if let Some(started_at) = record.session_evidence.metadata.started_at.clone() {
            started_at
        } else {
            now.text.clone()
        };
        record
            .navigation_history
            .push(NavigationEntry::new(navigation_at, first_step.clone()));
    }

    let notice = if loaded.definition.steps.is_empty() {
        "The checklist definition has no steps.".to_owned()
    } else {
        format!("Started a new run at the first step `{first_step}`.")
    };
    let tail = new_tail(paths, entry);
    Ok(ActiveRun {
        attachment,
        definition: loaded.definition.clone(),
        definition_id: loaded.identity.clone(),
        store,
        record,
        tail,
        log_view: LogViewState::new(),
        current_step: first_step,
        last_save: None,
        notice: Some(notice),
        access: RunAccess::read_write(),
    })
}

fn session_evidence(entry: &SessionEntry) -> SessionEvidence {
    let mut evidence = SessionEvidence::default();
    if let Some(metadata) = &entry.metadata {
        evidence.metadata = SessionMetadataEvidence::from_metadata(metadata);
    }
    if let Some(header) = &entry.header {
        evidence.header = SessionHeaderEvidence::from_header(header);
    }
    evidence.integrity = SessionIntegrityState::waiting();
    evidence
}

fn restored_step(definition: &ChecklistDefinition, record: &RunRecord) -> (String, bool) {
    if definition
        .steps
        .iter()
        .any(|step| step.id == record.current_step)
    {
        return (record.current_step.clone(), true);
    }
    let fallback = definition
        .steps
        .first()
        .map_or_else(String::new, |step| step.id.clone());
    (fallback, false)
}

fn new_tail(paths: &SessionPaths, entry: &SessionEntry) -> TailPoller {
    let mut tail = TailPoller::new(paths.session_dir().join("session.jsonl"));
    tail.tail_mut()
        .set_expected_session_id(entry.session_id().unwrap_or(&entry.directory_name));
    tail.tail_mut()
        .set_expected_directory_name(entry.directory_name.clone());
    tail
}

#[allow(clippy::cast_precision_loss)]
fn send_placement_command(ctx: &egui::Context, decision: &PlacementDecision) {
    if decision.monitor.is_empty() || decision.rect[2] <= 0 || decision.rect[3] <= 0 {
        return;
    }
    let scale = ctx.pixels_per_point();
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let position = egui::pos2(
        decision.rect[0] as f32 / scale,
        decision.rect[1] as f32 / scale,
    );
    let size = egui::vec2(
        decision.rect[2] as f32 / scale,
        decision.rect[3] as f32 / scale,
    );
    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(position));
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
}

fn save_run(run: &mut ActiveRun) -> SaveReceipt {
    save_run_parts(&run.store, &mut run.record)
}

fn save_run_parts(store: &RunStore, record: &mut RunRecord) -> SaveReceipt {
    record.touch(SystemRunClock.now().text);
    let outcome = store.save(record);
    SaveReceipt::from_outcome(&outcome)
}
