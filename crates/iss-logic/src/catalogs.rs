//! Typed models for the signature and NMS.rs ownership catalogs.
//!
//! The catalogs live in `docs/re-notes/data/` as TOML:
//!
//! - `signatures.toml` holds ISS candidate signatures and every function a
//!   Probe hooks, including the `nmspy` internal hooks.
//! - `nmsrs-ownership.toml` holds every NMS.rs hook, patch, and runtime patch
//!   site that the overlap check must know about.
//!
//! Parsing validates the schema version, unique identifiers, pattern syntax,
//! and non-zero lengths. Serialization writes the same `schema = 1` shape, so
//! `parse_*(to_toml_*(catalog))` is an identity for every valid catalog.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::signature::{Pattern, PatternError};

/// The only catalog schema version this module reads and writes.
pub const SCHEMA_VERSION: u32 = 1;

/// Default candidate detour length in bytes.
///
/// This is longer than the longest x64 prologue a MinHook-style detour can
/// rewrite, matching the overlap rule in the design.
pub const DEFAULT_DETOUR_LEN: u64 = 16;

/// Default owned range length in bytes.
pub const DEFAULT_OWNED_LEN: u64 = 16;

/// The resolution rule for a signature match.
///
/// `direct` targets `match + offset`; `rip` targets
/// `match + next + rel32(at match + operand)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Rule {
    /// Target is `match + offset`.
    Direct {
        /// Byte offset added to the match RVA.
        offset: u64,
    },
    /// Target follows a RIP-relative operand at the match.
    Rip {
        /// Offset of the rel32 operand from the match.
        operand: u64,
        /// Offset of the next instruction from the match.
        next: u64,
    },
}

impl Default for Rule {
    /// A signature with no explicit rule targets the match itself.
    fn default() -> Self {
        Self::Direct { offset: 0 }
    }
}

/// Which kind of NMS.rs-owned site an entry describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnershipKind {
    /// A function detour.
    Hook,
    /// A code patch or runtime patch site.
    Patch,
}

/// One candidate signature in `signatures.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureEntry {
    /// Stable catalog identifier, unique within the catalog.
    pub id: String,
    /// Game function name.
    pub function: String,
    /// Signature in pyMHF/NMS.rs text form.
    pub pattern: String,
    /// How the match resolves to the target RVA. Defaults to a direct match
    /// at offset 0 when omitted.
    #[serde(default)]
    pub rule: Rule,
    /// Candidate detour length in bytes.
    #[serde(default = "default_detour_len")]
    pub detour_len: u64,
    /// Diagnosis question ids this entry answers.
    #[serde(default)]
    pub questions: Vec<String>,
    /// True when `nmspy` itself installs this hook.
    #[serde(default)]
    pub nmspy_internal: bool,
    /// Where the pattern came from.
    #[serde(default)]
    pub source: String,
    /// Build the source targets, or `Unknown`.
    #[serde(default = "default_source_build")]
    pub source_build: String,
    /// Date the entry was recorded, `YYYY-MM-DD`.
    #[serde(default)]
    pub date: String,
}

/// One NMS.rs-owned hook or patch in `nmsrs-ownership.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnershipEntry {
    /// NMS.rs mod or feature that owns the site.
    pub owner: String,
    /// Name of the signature or patch within that owner.
    pub name: String,
    /// Game function name.
    pub function: String,
    /// Whether this entry is a hook or a patch.
    pub kind: OwnershipKind,
    /// Signature in pyMHF/NMS.rs text form; empty for runtime caves.
    #[serde(default)]
    pub pattern: String,
    /// How the match resolves to the owned range.
    pub rule: Rule,
    /// Owned range length in bytes.
    #[serde(default = "default_owned_len")]
    pub len: u64,
    /// Where the pattern came from.
    #[serde(default)]
    pub source: String,
    /// Free-form note, for example why a runtime cave has no pattern.
    #[serde(default)]
    pub note: String,
}

impl OwnershipEntry {
    /// Composite catalog identifier `owner/name`.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// Parsed `signatures.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureCatalog {
    /// Catalog schema version; must be [`SCHEMA_VERSION`].
    pub schema: u32,
    /// Candidate entries in document order.
    #[serde(default, rename = "entry")]
    pub entries: Vec<SignatureEntry>,
}

impl SignatureCatalog {
    /// Returns the entry with `id`, if present.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&SignatureEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Returns true when the catalog has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Parsed `nmsrs-ownership.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnershipCatalog {
    /// Catalog schema version; must be [`SCHEMA_VERSION`].
    pub schema: u32,
    /// Pinned NMS.rs commit the ownership data was read from.
    #[serde(default)]
    pub nmsrs_commit: String,
    /// Owned entries in document order.
    #[serde(default, rename = "entry")]
    pub entries: Vec<OwnershipEntry>,
}

impl OwnershipCatalog {
    /// Returns the entry with composite id `owner/name`, if present.
    #[must_use]
    pub fn get(&self, owner: &str, name: &str) -> Option<&OwnershipEntry> {
        self.entries
            .iter()
            .find(|entry| entry.owner == owner && entry.name == name)
    }

    /// Returns true when the catalog has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// A validation or TOML syntax error in a catalog.
///
/// Every validation variant names the offending entry id. For ownership
/// entries the id is the composite `owner/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// The input is not valid TOML for the catalog shape.
    Toml {
        /// The TOML parser's message.
        message: String,
    },
    /// The catalog declares a schema version this module does not support.
    UnsupportedSchema {
        /// The version found in the input.
        found: u32,
    },
    /// An entry identifier appears more than once.
    DuplicateId {
        /// The repeated signature id or ownership `owner/name`.
        id: String,
    },
    /// A pattern is not a valid signature pattern.
    InvalidPattern {
        /// The entry's identifier.
        id: String,
        /// The rejected pattern text.
        pattern: String,
        /// Why [`Pattern::parse`] rejected it.
        error: PatternError,
    },
    /// An entry that requires a pattern has an empty one.
    EmptyPattern {
        /// The entry's identifier.
        id: String,
    },
    /// A signature entry has `detour_len = 0`.
    ZeroDetourLen {
        /// The entry's identifier.
        id: String,
    },
    /// An ownership entry has `len = 0`.
    ZeroLen {
        /// The entry's identifier.
        id: String,
    },
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml { message } => write!(f, "invalid catalog TOML: {message}"),
            Self::UnsupportedSchema { found } => write!(
                f,
                "unsupported catalog schema {found}, expected {SCHEMA_VERSION}"
            ),
            Self::DuplicateId { id } => write!(f, "duplicate catalog entry id `{id}`"),
            Self::InvalidPattern { id, pattern, error } => {
                write!(f, "{id}: invalid signature pattern {pattern:?}: {error}")
            }
            Self::EmptyPattern { id } => write!(
                f,
                "{id}: an empty pattern is allowed only for ownership kind `patch`"
            ),
            Self::ZeroDetourLen { id } => {
                write!(f, "{id}: detour_len must be greater than zero")
            }
            Self::ZeroLen { id } => write!(f, "{id}: len must be greater than zero"),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<toml::de::Error> for CatalogError {
    fn from(error: toml::de::Error) -> Self {
        Self::Toml {
            message: error.to_string(),
        }
    }
}

const fn default_detour_len() -> u64 {
    DEFAULT_DETOUR_LEN
}

const fn default_owned_len() -> u64 {
    DEFAULT_OWNED_LEN
}

fn default_source_build() -> String {
    "Unknown".to_owned()
}

/// Parses and validates `signatures.toml`.
///
/// # Errors
///
/// Returns every TOML or validation error found. Validation errors name the
/// offending entry id; no catalog is returned when any error exists.
pub fn parse_signature_catalog(text: &str) -> Result<SignatureCatalog, Vec<CatalogError>> {
    let catalog: SignatureCatalog =
        toml::from_str(text).map_err(|error| vec![CatalogError::from(error)])?;

    let mut errors = Vec::new();
    validate_schema(catalog.schema, &mut errors);

    let mut seen = HashSet::new();
    for entry in &catalog.entries {
        if !seen.insert(entry.id.as_str()) {
            errors.push(CatalogError::DuplicateId {
                id: entry.id.clone(),
            });
        }
        if entry.detour_len == 0 {
            errors.push(CatalogError::ZeroDetourLen {
                id: entry.id.clone(),
            });
        }
        if let Err(error) = Pattern::parse(&entry.pattern) {
            errors.push(CatalogError::InvalidPattern {
                id: entry.id.clone(),
                pattern: entry.pattern.clone(),
                error,
            });
        }
    }

    if errors.is_empty() {
        Ok(catalog)
    } else {
        Err(errors)
    }
}

/// Parses and validates `nmsrs-ownership.toml`.
///
/// An empty pattern is accepted only for `kind = "patch"`; runtime caves have
/// no signature to scan for.
///
/// # Errors
///
/// Returns every TOML or validation error found. Validation errors name the
/// offending entry id; no catalog is returned when any error exists.
pub fn parse_ownership_catalog(text: &str) -> Result<OwnershipCatalog, Vec<CatalogError>> {
    let catalog: OwnershipCatalog =
        toml::from_str(text).map_err(|error| vec![CatalogError::from(error)])?;

    let mut errors = Vec::new();
    validate_schema(catalog.schema, &mut errors);

    let mut seen = HashSet::new();
    for entry in &catalog.entries {
        let id = entry.id();
        if !seen.insert((entry.owner.as_str(), entry.name.as_str())) {
            errors.push(CatalogError::DuplicateId { id: id.clone() });
        }
        if entry.len == 0 {
            errors.push(CatalogError::ZeroLen { id: id.clone() });
        }

        if entry.pattern.trim().is_empty() {
            if entry.kind != OwnershipKind::Patch {
                errors.push(CatalogError::EmptyPattern { id });
            }
        } else if let Err(error) = Pattern::parse(&entry.pattern) {
            errors.push(CatalogError::InvalidPattern {
                id,
                pattern: entry.pattern.clone(),
                error,
            });
        }
    }

    if errors.is_empty() {
        Ok(catalog)
    } else {
        Err(errors)
    }
}

/// Serializes a signature catalog as `signatures.toml`.
///
/// # Errors
///
/// Returns the TOML serializer error. The model contains only strings,
/// integers, booleans, arrays, and tables, so serialization normally succeeds.
pub fn to_toml_signature_catalog(catalog: &SignatureCatalog) -> Result<String, toml::ser::Error> {
    toml::to_string(catalog)
}

/// Serializes an ownership catalog as `nmsrs-ownership.toml`.
///
/// # Errors
///
/// Returns the TOML serializer error. The model contains only strings,
/// integers, booleans, arrays, and tables, so serialization normally succeeds.
pub fn to_toml_ownership_catalog(catalog: &OwnershipCatalog) -> Result<String, toml::ser::Error> {
    toml::to_string(catalog)
}

fn validate_schema(schema: u32, errors: &mut Vec<CatalogError>) {
    if schema != SCHEMA_VERSION {
        errors.push(CatalogError::UnsupportedSchema { found: schema });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNATURES: &str = r#"
schema = 1

[[entry]]
id = "nmspy.cGcInventoryStore.Add"
function = "cGcInventoryStore::Add"
pattern = "48 89 5C 24 ? 48 89 74 24 ?"
rule = { kind = "direct", offset = 0 }
detour_len = 16
questions = ["DQ-20"]
nmspy_internal = false
source = "probes/.venv/Lib/site-packages/nmspy/data/types.py @ nmspy 187080.0"
source_build = "187080"
date = "2026-12-06"

[[entry]]
id = "iss.cGcApplication.Update"
function = "cGcApplication::Update"
pattern = "40 53 48 83 EC 20 E8 ? ? ? ?"
rule = { kind = "rip", operand = 1, next = 5 }
detour_len = 20
questions = []
nmspy_internal = true
source = "reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:9"
source_build = "187408"
date = "2026-12-06"
"#;

    const OWNERSHIP: &str = r#"
schema = 1
nmsrs_commit = "9ebeada9bb78a0d370714909fef8481f113e3e80"

[[entry]]
owner = "QuickTransferAll"
name = "ADD"
function = "cGcInventoryStore::Add"
kind = "hook"
pattern = "48 89 5C 24 ? 48 89 74 24 ?"
rule = { kind = "direct", offset = 0 }
len = 16
source = "reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:9"
note = ""

[[entry]]
owner = "SmallerInventorySlots"
name = "filter cave"
function = "cGcInventoryStore::Filter"
kind = "patch"
pattern = ""
rule = { kind = "direct", offset = 2 }
len = 6
source = "reference/NMS.rs/rust/crates/nms-mods/src/smaller_inventory_slots/mod.rs"
note = "runtime cave with no signature"
"#;

    #[test]
    fn parses_valid_signature_catalog() {
        let catalog = parse_signature_catalog(SIGNATURES).expect("valid signatures");
        assert_eq!(catalog.schema, SCHEMA_VERSION);
        assert_eq!(catalog.len(), 2);
        assert!(!catalog.is_empty());

        let add = catalog
            .get("nmspy.cGcInventoryStore.Add")
            .expect("add entry");
        assert_eq!(add.function, "cGcInventoryStore::Add");
        assert_eq!(add.rule, Rule::Direct { offset: 0 });
        assert_eq!(add.detour_len, 16);
        assert_eq!(add.questions, vec!["DQ-20"]);
        assert!(!add.nmspy_internal);
        assert_eq!(add.source_build, "187080");
        assert_eq!(add.date, "2026-12-06");
        assert!(Pattern::parse(&add.pattern).is_ok());

        let update = catalog
            .get("iss.cGcApplication.Update")
            .expect("update entry");
        assert_eq!(
            update.rule,
            Rule::Rip {
                operand: 1,
                next: 5
            }
        );
        assert!(update.nmspy_internal);
        assert!(catalog.get("missing").is_none());
    }

    #[test]
    fn parses_valid_ownership_catalog_including_empty_patch_pattern() {
        let catalog = parse_ownership_catalog(OWNERSHIP).expect("valid ownership");
        assert_eq!(catalog.schema, SCHEMA_VERSION);
        assert_eq!(
            catalog.nmsrs_commit,
            "9ebeada9bb78a0d370714909fef8481f113e3e80"
        );
        assert_eq!(catalog.len(), 2);

        let hook = catalog.get("QuickTransferAll", "ADD").expect("hook");
        assert_eq!(hook.id(), "QuickTransferAll/ADD");
        assert_eq!(hook.kind, OwnershipKind::Hook);
        assert_eq!(hook.rule, Rule::Direct { offset: 0 });
        assert_eq!(hook.len, 16);

        let patch = catalog
            .get("SmallerInventorySlots", "filter cave")
            .expect("patch");
        assert_eq!(patch.kind, OwnershipKind::Patch);
        assert_eq!(patch.pattern, "");
        assert_eq!(patch.note, "runtime cave with no signature");
    }

    #[test]
    fn optional_fields_default_sensibly() {
        let signatures = parse_signature_catalog(
            r#"
schema = 1
[[entry]]
id = "sig"
function = "Function"
pattern = "48 89"
"#,
        )
        .expect("minimal signature entry");
        let entry = &signatures.entries[0];
        assert_eq!(entry.rule, Rule::Direct { offset: 0 });
        assert_eq!(entry.detour_len, DEFAULT_DETOUR_LEN);
        assert_eq!(entry.questions, Vec::<String>::new());
        assert!(!entry.nmspy_internal);
        assert_eq!(entry.source, "");
        assert_eq!(entry.source_build, "Unknown");
        assert_eq!(entry.date, "");

        let ownership = parse_ownership_catalog(
            r#"
schema = 1
[[entry]]
owner = "Owner"
name = "CAVE"
function = "Function"
kind = "patch"
rule = { kind = "direct", offset = 4 }
"#,
        )
        .expect("minimal ownership entry");
        let entry = &ownership.entries[0];
        assert_eq!(entry.pattern, "");
        assert_eq!(entry.len, DEFAULT_OWNED_LEN);
        assert_eq!(entry.source, "");
        assert_eq!(entry.note, "");
        assert_eq!(ownership.nmsrs_commit, "");
    }

    #[test]
    fn rejects_duplicate_signature_ids() {
        let text = r#"
schema = 1
[[entry]]
id = "dup"
function = "A"
pattern = "48"
rule = { kind = "direct", offset = 0 }
[[entry]]
id = "dup"
function = "B"
pattern = "89"
rule = { kind = "direct", offset = 0 }
"#;
        assert_eq!(
            parse_signature_catalog(text),
            Err(vec![CatalogError::DuplicateId {
                id: "dup".to_owned()
            }])
        );
    }

    #[test]
    fn rejects_duplicate_owner_name_pairs_but_allows_same_name_per_owner() {
        let duplicate = r#"
schema = 1
[[entry]]
owner = "Owner"
name = "ADD"
function = "A"
kind = "hook"
pattern = "48"
rule = { kind = "direct", offset = 0 }
[[entry]]
owner = "Owner"
name = "ADD"
function = "B"
kind = "hook"
pattern = "89"
rule = { kind = "direct", offset = 0 }
"#;
        assert_eq!(
            parse_ownership_catalog(duplicate),
            Err(vec![CatalogError::DuplicateId {
                id: "Owner/ADD".to_owned()
            }])
        );

        // The same name under a different owner is a distinct site.
        let distinct = r#"
schema = 1
[[entry]]
owner = "Owner"
name = "ADD"
function = "A"
kind = "hook"
pattern = "48"
rule = { kind = "direct", offset = 0 }
[[entry]]
owner = "Other"
name = "ADD"
function = "B"
kind = "hook"
pattern = "89"
rule = { kind = "direct", offset = 0 }
"#;
        assert!(parse_ownership_catalog(distinct).is_ok());
    }

    #[test]
    fn rejects_bad_pattern_and_names_the_entry() {
        let signatures = SIGNATURES.replace("48 89 5C 24 ?", "48 89 GG");
        let errors = parse_signature_catalog(&signatures).expect_err("bad token");
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0],
            CatalogError::InvalidPattern {
                id: "nmspy.cGcInventoryStore.Add".to_owned(),
                pattern: "48 89 GG 48 89 74 24 ?".to_owned(),
                error: PatternError::InvalidToken {
                    token: "GG".to_owned()
                },
            }
        );
        assert!(
            errors[0]
                .to_string()
                .contains("nmspy.cGcInventoryStore.Add")
        );
        assert!(errors[0].to_string().contains("GG"));

        let ownership = OWNERSHIP.replace("48 89 5C 24 ?", "48 89 GG");
        let errors = parse_ownership_catalog(&ownership).expect_err("bad token");
        assert_eq!(
            errors,
            vec![CatalogError::InvalidPattern {
                id: "QuickTransferAll/ADD".to_owned(),
                pattern: "48 89 GG 48 89 74 24 ?".to_owned(),
                error: PatternError::InvalidToken {
                    token: "GG".to_owned()
                },
            }]
        );
    }

    #[test]
    fn rejects_empty_pattern_on_hook_kind_but_allows_it_on_patch() {
        let text = r#"
schema = 1
[[entry]]
owner = "Owner"
name = "HOOK"
function = "Function"
kind = "hook"
pattern = ""
rule = { kind = "direct", offset = 0 }
"#;
        assert_eq!(
            parse_ownership_catalog(text),
            Err(vec![CatalogError::EmptyPattern {
                id: "Owner/HOOK".to_owned()
            }])
        );

        let patch = text.replace("kind = \"hook\"", "kind = \"patch\"");
        assert!(parse_ownership_catalog(&patch).is_ok());

        // Whitespace-only is also empty.
        let whitespace = text.replace("pattern = \"\"", "pattern = \"   \"");
        assert_eq!(
            parse_ownership_catalog(&whitespace),
            Err(vec![CatalogError::EmptyPattern {
                id: "Owner/HOOK".to_owned()
            }])
        );
    }

    #[test]
    fn rejects_empty_signature_pattern_through_pattern_parse() {
        let text = r#"
schema = 1
[[entry]]
id = "empty"
function = "Function"
pattern = ""
rule = { kind = "direct", offset = 0 }
"#;
        assert_eq!(
            parse_signature_catalog(text),
            Err(vec![CatalogError::InvalidPattern {
                id: "empty".to_owned(),
                pattern: String::new(),
                error: PatternError::Empty,
            }])
        );
    }

    #[test]
    fn rejects_zero_detour_len_and_zero_len() {
        let signatures = SIGNATURES.replace("detour_len = 16", "detour_len = 0");
        assert_eq!(
            parse_signature_catalog(&signatures),
            Err(vec![CatalogError::ZeroDetourLen {
                id: "nmspy.cGcInventoryStore.Add".to_owned()
            }])
        );

        let ownership = OWNERSHIP.replace("len = 16", "len = 0");
        assert_eq!(
            parse_ownership_catalog(&ownership),
            Err(vec![CatalogError::ZeroLen {
                id: "QuickTransferAll/ADD".to_owned()
            }])
        );
    }

    #[test]
    fn rejects_unsupported_schema() {
        let text = "schema = 2\n";
        assert_eq!(
            parse_signature_catalog(text),
            Err(vec![CatalogError::UnsupportedSchema { found: 2 }])
        );
        assert_eq!(
            parse_ownership_catalog(text),
            Err(vec![CatalogError::UnsupportedSchema { found: 2 }])
        );
    }

    #[test]
    fn serialize_round_trips_signature_catalog() {
        let catalog = parse_signature_catalog(SIGNATURES).expect("valid signatures");
        let rendered = to_toml_signature_catalog(&catalog).expect("serializes");
        assert!(rendered.contains("schema = 1"));
        assert!(rendered.contains("[[entry]]"));
        assert_eq!(
            parse_signature_catalog(&rendered).expect("rendered catalog parses"),
            catalog
        );
    }

    #[test]
    fn serialize_round_trips_ownership_catalog() {
        let catalog = parse_ownership_catalog(OWNERSHIP).expect("valid ownership");
        let rendered = to_toml_ownership_catalog(&catalog).expect("serializes");
        assert!(rendered.contains("nmsrs_commit = \"9ebeada9bb78a0d370714909fef8481f113e3e80\""));
        assert!(rendered.contains("[[entry]]"));
        assert_eq!(
            parse_ownership_catalog(&rendered).expect("rendered catalog parses"),
            catalog
        );
    }

    #[test]
    fn malformed_toml_reports_toml_error() {
        let error = parse_signature_catalog("schema = ").expect_err("bad TOML");
        assert!(matches!(error.as_slice(), [CatalogError::Toml { .. }]));
        assert!(error[0].to_string().contains("invalid catalog TOML"));
    }

    #[test]
    fn real_signature_catalog_parses() {
        let catalog =
            parse_signature_catalog(include_str!("../../../docs/re-notes/data/signatures.toml"))
                .expect("docs/re-notes/data/signatures.toml parses");

        assert_eq!(catalog.schema, SCHEMA_VERSION);
        assert!(!catalog.is_empty());

        let internal = [
            "nmspy.cTkFSM.StateChange",
            "nmspy.cTkFSMState.StateChange",
            "nmspy.cGcApplication.Update",
            "nmspy.cGcTextChatInput.ParseTextForCommands",
            "nmspy.cGcTextChatManager.Say",
        ];
        for id in internal {
            let entry = catalog
                .get(id)
                .unwrap_or_else(|| panic!("missing nmspy internal entry {id}"));
            assert!(entry.nmspy_internal, "{id} must be nmspy_internal");
            assert!(!entry.pattern.is_empty(), "{id} needs a pattern");
        }

        for entry in &catalog.entries {
            assert!(!entry.source.is_empty(), "{} needs a source", entry.id);
            assert!(
                !entry.source_build.is_empty(),
                "{} needs a source build",
                entry.id
            );
            assert!(!entry.date.is_empty(), "{} needs a date", entry.id);
        }
    }
}
