//! Read-only `Checklist_Definition` loading for the Companion.
//!
//! Definitions are versioned TOML files in `docs/testing/checklists/`. This
//! module reads the directory, parses each `.toml` file through
//! [`iss_logic::companion_checklist`], and retains the exact file bytes so the
//! [`DefinitionId`] content hash can be reproduced. Loading is all-or-nothing
//! per file: an invalid file is reported with its path and offending field and
//! is never exposed as a usable definition.
//!
//! The loader performs no writes and does not special-case any Probe.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use iss_logic::companion_checklist::{
    ChecklistDefinition, DefinitionError, DefinitionId, parse_definition,
};
use iss_logic::companion_session::ChecklistDefinitionSummary;

/// One valid definition and the exact source bytes used for its identity.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedChecklist {
    pub definition: ChecklistDefinition,
    pub identity: DefinitionId,
    pub path: PathBuf,
    pub source_bytes: Vec<u8>,
}

impl LoadedChecklist {
    /// The session-selection summary for this definition.
    #[must_use]
    pub fn summary(&self) -> ChecklistDefinitionSummary {
        ChecklistDefinitionSummary::new(
            self.definition.name.clone(),
            self.definition.probes.clone(),
        )
    }
}

/// One definition file that could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistLoadError {
    pub path: PathBuf,
    pub message: String,
}

impl fmt::Display for ChecklistLoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for ChecklistLoadError {}

impl From<DefinitionError> for ChecklistLoadError {
    fn from(error: DefinitionError) -> Self {
        Self {
            path: PathBuf::from(error.file.clone()),
            message: error.to_string(),
        }
    }
}

/// All valid definitions plus per-file load failures.
#[derive(Debug, Clone, Default)]
pub struct ChecklistLibrary {
    directory: PathBuf,
    definitions: Vec<LoadedChecklist>,
    errors: Vec<ChecklistLoadError>,
}

impl ChecklistLibrary {
    /// Loads every `.toml` definition in `directory`.
    ///
    /// A missing directory is an error state, not a reason to create it. The
    /// caller can display `errors()` while keeping the session selector
    /// usable.
    #[must_use]
    pub fn load(directory: impl Into<PathBuf>) -> Self {
        let mut library = Self {
            directory: directory.into(),
            definitions: Vec::new(),
            errors: Vec::new(),
        };
        library.refresh();
        library
    }

    /// Re-reads the configured directory without writing anything.
    pub fn refresh(&mut self) {
        self.definitions.clear();
        self.errors.clear();

        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) => {
                self.errors.push(ChecklistLoadError {
                    path: self.directory.clone(),
                    message: format!("could not read checklist directory: {error}"),
                });
                return;
            }
        };

        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    if path.is_file()
                        && path
                            .extension()
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
                    {
                        paths.push(path);
                    }
                }
                Err(error) => self.errors.push(ChecklistLoadError {
                    path: self.directory.clone(),
                    message: format!("could not enumerate checklist directory: {error}"),
                }),
            }
        }
        paths.sort();

        for path in paths {
            self.load_file(&path);
        }
    }

    fn load_file(&mut self, path: &Path) {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.errors.push(ChecklistLoadError {
                    path: path.to_path_buf(),
                    message: format!("could not read definition: {error}"),
                });
                return;
            }
        };
        match parse_definition(&path.display().to_string(), &bytes) {
            Ok(definition) => {
                let identity = DefinitionId::from_definition(&definition, &bytes);
                self.definitions.push(LoadedChecklist {
                    definition,
                    identity,
                    path: path.to_path_buf(),
                    source_bytes: bytes,
                });
            }
            Err(error) => self.errors.push(error.into()),
        }
    }

    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    #[must_use]
    pub fn definitions(&self) -> &[LoadedChecklist] {
        &self.definitions
    }

    #[must_use]
    pub fn errors(&self) -> &[ChecklistLoadError] {
        &self.errors
    }

    /// Session-selection summaries for every valid definition, in file order.
    #[must_use]
    pub fn summaries(&self) -> Vec<ChecklistDefinitionSummary> {
        self.definitions
            .iter()
            .map(LoadedChecklist::summary)
            .collect()
    }

    /// The unique definition with `name` that applies to `probe`.
    ///
    /// Ambiguous names remain an attachment error in
    /// [`crate::session_io::SessionCatalog`]; this lookup returns `None` rather
    /// than choosing between duplicate definitions.
    #[must_use]
    pub fn find_for_probe(&self, name: &str, probe: &str) -> Option<&LoadedChecklist> {
        let mut matches = self.definitions.iter().filter(|loaded| {
            loaded.definition.name == name
                && loaded
                    .definition
                    .probes
                    .iter()
                    .any(|candidate| candidate == probe)
        });
        let found = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(found)
    }
}
