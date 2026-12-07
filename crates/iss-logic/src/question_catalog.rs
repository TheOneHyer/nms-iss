//! Parser for the `Question_Catalog` table in `docs/re-notes/diagnosis-questions.md`.
//!
//! The catalog is a Markdown table with one row per `Diagnosis_Question`:
//!
//! ```markdown
//! | ID | Topic | Question | Needed by | Method |
//! |----|-------|----------|-----------|--------|
//! | DQ-01 | layout | Where is mInventories in cGcPlayerState on this build, and what is its stride? | search-and-grid:Confirmed, sort-and-organize:Confirmed | static-scan, probe |
//! ```
//!
//! Only lines beginning `| DQ-` are table rows; the header, separator, prose,
//! and any other tables in the file are ignored. [`parse_catalog`] validates
//! every row and returns all errors it finds, each naming the offending
//! identifier and its row. [`render_catalog`] produces a table that parses back
//! to the same catalog, which the property tests use.

use std::fmt;

/// The topic slugs a `Diagnosis_Question` may use.
pub const TOPICS: [&str; 8] = [
    "layout",
    "reach",
    "taking",
    "picker",
    "item-names",
    "entry-points",
    "loading",
    "ownership",
];

/// The resolution methods a `Diagnosis_Question` may plan.
pub const METHODS: [&str; 5] = ["reference", "static-scan", "ghidra", "x64dbg", "probe"];

/// The `Confidence_Tag` values used by `Needed by` entries.
pub const CONFIDENCE_TAGS: [&str; 3] = ["Confirmed", "Inferred", "Unknown"];

/// A `Confidence_Tag`: how well established a fact is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfidenceTag {
    /// Verified directly against the installed game build.
    Confirmed,
    /// Derived from a reference source or another fact.
    Inferred,
    /// Unsourced, unreadable, or contradicted.
    Unknown,
}

impl ConfidenceTag {
    /// Every tag, in descending confidence order.
    pub const ALL: [Self; 3] = [Self::Confirmed, Self::Inferred, Self::Unknown];

    /// The spelling used in RE notes and the catalog.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "Confirmed",
            Self::Inferred => "Inferred",
            Self::Unknown => "Unknown",
        }
    }

    /// Parses the exact spelling, or `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "Confirmed" => Some(Self::Confirmed),
            "Inferred" => Some(Self::Inferred),
            "Unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// The topic a `Diagnosis_Question` belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    /// Inventory and storage layouts.
    Layout,
    /// Containers in reach.
    Reach,
    /// Item-taking paths.
    Taking,
    /// Picker and scrolling behavior.
    Picker,
    /// Item identity and display names.
    ItemNames,
    /// UI and per-frame entry points.
    EntryPoints,
    /// The loading relationship with NMS.rs.
    Loading,
    /// NMS.rs hook and patch ownership.
    Ownership,
}

impl Topic {
    /// Every topic, in catalog order.
    pub const ALL: [Self; 8] = [
        Self::Layout,
        Self::Reach,
        Self::Taking,
        Self::Picker,
        Self::ItemNames,
        Self::EntryPoints,
        Self::Loading,
        Self::Ownership,
    ];

    /// The slug used in the catalog.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Reach => "reach",
            Self::Taking => "taking",
            Self::Picker => "picker",
            Self::ItemNames => "item-names",
            Self::EntryPoints => "entry-points",
            Self::Loading => "loading",
            Self::Ownership => "ownership",
        }
    }

    /// Parses the exact slug, or `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "layout" => Some(Self::Layout),
            "reach" => Some(Self::Reach),
            "taking" => Some(Self::Taking),
            "picker" => Some(Self::Picker),
            "item-names" => Some(Self::ItemNames),
            "entry-points" => Some(Self::EntryPoints),
            "loading" => Some(Self::Loading),
            "ownership" => Some(Self::Ownership),
            _ => None,
        }
    }
}

/// A resolution method planned for a `Diagnosis_Question`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// Read a pinned reference source.
    Reference,
    /// Scan the installed binary for signatures.
    StaticScan,
    /// Static analysis with Ghidra.
    Ghidra,
    /// Dynamic analysis with x64dbg.
    X64dbg,
    /// An observe-only `Probe_Session`.
    Probe,
}

impl Method {
    /// Every allowed method.
    pub const ALL: [Self; 5] = [
        Self::Reference,
        Self::StaticScan,
        Self::Ghidra,
        Self::X64dbg,
        Self::Probe,
    ];

    /// The token used in the catalog and in RE notes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::StaticScan => "static-scan",
            Self::Ghidra => "ghidra",
            Self::X64dbg => "x64dbg",
            Self::Probe => "probe",
        }
    }

    /// Parses the exact token, or `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "reference" => Some(Self::Reference),
            "static-scan" => Some(Self::StaticScan),
            "ghidra" => Some(Self::Ghidra),
            "x64dbg" => Some(Self::X64dbg),
            "probe" => Some(Self::Probe),
            _ => None,
        }
    }
}

/// One `<spec>:<Confidence_Tag>` item from a row's `Needed by` cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeededBy {
    /// The dependent spec, for example `search-and-grid`.
    pub spec: String,
    /// The minimum `Confidence_Tag` that spec needs.
    pub minimum: ConfidenceTag,
}

/// One `Diagnosis_Question` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogRow {
    /// Identifier of the form `DQ-NN`.
    pub id: String,
    /// The question's topic.
    pub topic: Topic,
    /// The question text.
    pub question: String,
    /// The dependent specs and the minimum tag each needs.
    pub needed_by: Vec<NeededBy>,
    /// The planned resolution methods.
    pub methods: Vec<Method>,
}

/// The parsed `Question_Catalog`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestionCatalog {
    /// Rows in document order.
    pub rows: Vec<CatalogRow>,
}

impl QuestionCatalog {
    /// Returns the row with `id`, if present.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&CatalogRow> {
        self.rows.iter().find(|row| row.id == id)
    }

    /// Returns true when the catalog has no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Returns the number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

/// A validation error in the `Question_Catalog`.
///
/// Every variant names the offending identifier and the 1-based line of its
/// row, so a user can find and fix the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// The row does not have the five expected cells.
    MalformedRow {
        /// 1-based line number of the row.
        row: usize,
        /// The first cell, which should be the identifier.
        id: String,
        /// The number of cells found.
        cells: usize,
    },
    /// The identifier is not of the form `DQ-NN`.
    InvalidId {
        /// 1-based line number of the row.
        row: usize,
        /// The offending identifier.
        id: String,
    },
    /// The identifier already appeared on an earlier row.
    DuplicateId {
        /// 1-based line number of the repeated row.
        row: usize,
        /// The repeated identifier.
        id: String,
    },
    /// The topic is not one of the eight slugs.
    InvalidTopic {
        /// 1-based line number of the row.
        row: usize,
        /// The row's identifier.
        id: String,
        /// The offending topic.
        topic: String,
    },
    /// A `Needed by` item is not `<spec>:<Confidence_Tag>`.
    InvalidNeededBy {
        /// 1-based line number of the row.
        row: usize,
        /// The row's identifier.
        id: String,
        /// The offending item.
        item: String,
    },
    /// A `Needed by` item names an unknown `Confidence_Tag`.
    InvalidConfidenceTag {
        /// 1-based line number of the row.
        row: usize,
        /// The row's identifier.
        id: String,
        /// The offending tag.
        tag: String,
    },
    /// A method is not in the allowed set.
    InvalidMethod {
        /// 1-based line number of the row.
        row: usize,
        /// The row's identifier.
        id: String,
        /// The offending method.
        method: String,
    },
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedRow { row, id, cells } => write!(
                f,
                "row {row}: {id}: expected 5 cells (ID, Topic, Question, Needed by, Method), found {cells}"
            ),
            Self::InvalidId { row, id } => {
                write!(f, "row {row}: invalid identifier `{id}`, expected DQ-NN")
            }
            Self::DuplicateId { row, id } => {
                write!(f, "row {row}: duplicate identifier `{id}`")
            }
            Self::InvalidTopic { row, id, topic } => write!(
                f,
                "row {row}: {id}: invalid topic `{topic}` (allowed: {})",
                TOPICS.join(", ")
            ),
            Self::InvalidNeededBy { row, id, item } => write!(
                f,
                "row {row}: {id}: invalid Needed by item `{item}`, expected <spec>:<Confidence_Tag>"
            ),
            Self::InvalidConfidenceTag { row, id, tag } => write!(
                f,
                "row {row}: {id}: invalid Confidence_Tag `{tag}` (allowed: {})",
                CONFIDENCE_TAGS.join(", ")
            ),
            Self::InvalidMethod { row, id, method } => write!(
                f,
                "row {row}: {id}: invalid method `{method}` (allowed: {})",
                METHODS.join(", ")
            ),
        }
    }
}

impl std::error::Error for CatalogError {}

/// Parses the `Question_Catalog` table.
///
/// Reads only lines beginning `| DQ-` and expects five cells per row. All
/// validation errors are collected; if there are any, no catalog is returned.
///
/// # Errors
///
/// Returns every [`CatalogError`] found, in document order.
pub fn parse_catalog(text: &str) -> Result<QuestionCatalog, Vec<CatalogError>> {
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut seen_ids = Vec::new();

    for (index, line) in text.lines().enumerate() {
        if !line.starts_with("| DQ-") {
            continue;
        }
        let row_number = index + 1;
        let cells = split_cells(line);
        let id = cells.first().cloned().unwrap_or_default();

        if cells.len() != 5 {
            errors.push(CatalogError::MalformedRow {
                row: row_number,
                id,
                cells: cells.len(),
            });
            continue;
        }
        if !is_question_id(&id) {
            errors.push(CatalogError::InvalidId {
                row: row_number,
                id,
            });
            continue;
        }
        if seen_ids.contains(&id) {
            errors.push(CatalogError::DuplicateId {
                row: row_number,
                id,
            });
            continue;
        }
        seen_ids.push(id.clone());

        let topic = Topic::parse(&cells[1]);
        if topic.is_none() {
            errors.push(CatalogError::InvalidTopic {
                row: row_number,
                id: id.clone(),
                topic: cells[1].clone(),
            });
        }

        let needed_by = parse_needed_by(&cells[3], row_number, &id, &mut errors);
        let methods = parse_methods(&cells[4], row_number, &id, &mut errors);

        if let (Some(topic), Some(needed_by), Some(methods)) = (topic, needed_by, methods) {
            rows.push(CatalogRow {
                id,
                topic,
                question: cells[2].clone(),
                needed_by,
                methods,
            });
        }
    }

    if errors.is_empty() {
        Ok(QuestionCatalog { rows })
    } else {
        Err(errors)
    }
}

/// Renders the catalog as a Markdown table that [`parse_catalog`] reads back.
///
/// Question text must stay on one line and must not contain `|`; the renderer
/// writes it verbatim.
#[must_use]
pub fn render_catalog(catalog: &QuestionCatalog) -> String {
    use std::fmt::Write as _;

    let mut out = String::from(
        "| ID | Topic | Question | Needed by | Method |\n\
         |----|-------|----------|-----------|--------|\n",
    );
    for row in &catalog.rows {
        let needed_by = row
            .needed_by
            .iter()
            .map(|needed| format!("{}:{}", needed.spec, needed.minimum.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        let methods = row
            .methods
            .iter()
            .map(|method| method.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        // Writing to a String cannot fail.
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            row.id,
            row.topic.as_str(),
            row.question,
            needed_by,
            methods
        );
    }
    out
}

/// Splits a table line into trimmed cells, dropping the outer pipes.
fn split_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let body = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let body = body.strip_suffix('|').unwrap_or(body);
    body.split('|').map(|cell| cell.trim().to_owned()).collect()
}

/// Returns true for `DQ-` followed by exactly two ASCII digits.
fn is_question_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 5
        && bytes.starts_with(b"DQ-")
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
}

/// Parses the comma-separated `<spec>:<Confidence_Tag>` list.
fn parse_needed_by(
    cell: &str,
    row: usize,
    id: &str,
    errors: &mut Vec<CatalogError>,
) -> Option<Vec<NeededBy>> {
    if cell.is_empty() {
        return Some(Vec::new());
    }
    let mut needed_by = Vec::new();
    for raw in cell.split(',') {
        let item = raw.trim();
        let Some((spec, tag)) = item.split_once(':') else {
            errors.push(CatalogError::InvalidNeededBy {
                row,
                id: id.to_owned(),
                item: item.to_owned(),
            });
            return None;
        };
        let spec = spec.trim();
        let tag = tag.trim();
        if spec.is_empty() {
            errors.push(CatalogError::InvalidNeededBy {
                row,
                id: id.to_owned(),
                item: item.to_owned(),
            });
            return None;
        }
        let Some(minimum) = ConfidenceTag::parse(tag) else {
            errors.push(CatalogError::InvalidConfidenceTag {
                row,
                id: id.to_owned(),
                tag: tag.to_owned(),
            });
            return None;
        };
        needed_by.push(NeededBy {
            spec: spec.to_owned(),
            minimum,
        });
    }
    Some(needed_by)
}

/// Parses the comma-separated method list.
fn parse_methods(
    cell: &str,
    row: usize,
    id: &str,
    errors: &mut Vec<CatalogError>,
) -> Option<Vec<Method>> {
    if cell.is_empty() {
        return Some(Vec::new());
    }
    let mut methods = Vec::new();
    for raw in cell.split(',') {
        let token = raw.trim();
        let Some(method) = Method::parse(token) else {
            errors.push(CatalogError::InvalidMethod {
                row,
                id: id.to_owned(),
                method: token.to_owned(),
            });
            return None;
        };
        methods.push(method);
    }
    Some(methods)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "| ID | Topic | Question | Needed by | Method |\n\
                          |----|-------|----------|-----------|--------|\n";

    fn table(rows: &[&str]) -> String {
        let mut text = String::from(HEADER);
        for row in rows {
            text.push_str(row);
            text.push('\n');
        }
        text
    }

    #[test]
    fn parses_valid_table_and_ignores_non_catalog_lines() {
        let text = format!(
            "# Diagnosis questions\n\nIntro prose.\n\n{HEADER}| DQ-01 | layout | Where is mInventories in cGcPlayerState on this build, and what is its stride? | search-and-grid:Confirmed, sort-and-organize:Confirmed | static-scan, probe |\n| DQ-02 | reach | Which containers does the game treat as accessible? | search-and-grid:Inferred | reference, probe |\n\n| not | a | catalog | row |\n"
        );
        let catalog = parse_catalog(&text).expect("valid catalog");
        assert_eq!(catalog.len(), 2);
        assert!(!catalog.is_empty());

        let first = catalog.get("DQ-01").expect("DQ-01 present");
        assert_eq!(first.topic, Topic::Layout);
        assert_eq!(
            first.question,
            "Where is mInventories in cGcPlayerState on this build, and what is its stride?"
        );
        assert_eq!(
            first.needed_by,
            vec![
                NeededBy {
                    spec: "search-and-grid".into(),
                    minimum: ConfidenceTag::Confirmed,
                },
                NeededBy {
                    spec: "sort-and-organize".into(),
                    minimum: ConfidenceTag::Confirmed,
                },
            ]
        );
        assert_eq!(first.methods, vec![Method::StaticScan, Method::Probe]);
        assert_eq!(
            catalog.get("DQ-02").map(|row| row.topic),
            Some(Topic::Reach)
        );
        assert!(catalog.get("DQ-99").is_none());
    }

    #[test]
    fn empty_text_is_an_empty_catalog() {
        let catalog = parse_catalog("").expect("empty text parses");
        assert!(catalog.is_empty());
    }

    #[test]
    fn renderer_round_trips_the_catalog() {
        let catalog = QuestionCatalog {
            rows: vec![
                CatalogRow {
                    id: "DQ-01".into(),
                    topic: Topic::Layout,
                    question: "Where is mInventories?".into(),
                    needed_by: vec![
                        NeededBy {
                            spec: "search-and-grid".into(),
                            minimum: ConfidenceTag::Confirmed,
                        },
                        NeededBy {
                            spec: "sort-and-organize".into(),
                            minimum: ConfidenceTag::Unknown,
                        },
                    ],
                    methods: vec![Method::StaticScan, Method::Probe],
                },
                CatalogRow {
                    id: "DQ-02".into(),
                    topic: Topic::Ownership,
                    question: "Which functions does NMS.rs hook?".into(),
                    needed_by: Vec::new(),
                    methods: vec![Method::Reference],
                },
            ],
        };
        let rendered = render_catalog(&catalog);
        assert_eq!(parse_catalog(&rendered), Ok(catalog));
    }

    #[test]
    fn malformed_row_reports_id_and_row() {
        let text = table(&["| DQ-01 | layout | q | search-and-grid:Confirmed |"]);
        let errors = parse_catalog(&text).expect_err("four cells is malformed");
        assert_eq!(
            errors,
            vec![CatalogError::MalformedRow {
                row: 3,
                id: "DQ-01".into(),
                cells: 4,
            }]
        );
        assert!(errors[0].to_string().contains("DQ-01"));
        assert!(errors[0].to_string().contains("row 3"));
    }

    #[test]
    fn invalid_id_reports_id_and_row() {
        let text = table(&["| DQ-1 | layout | q | search-and-grid:Confirmed | probe |"]);
        assert_eq!(
            parse_catalog(&text),
            Err(vec![CatalogError::InvalidId {
                row: 3,
                id: "DQ-1".into(),
            }])
        );
    }

    #[test]
    fn duplicate_id_reports_id_and_row() {
        let text = table(&[
            "| DQ-01 | layout | q | search-and-grid:Confirmed | probe |",
            "| DQ-01 | reach | q2 | search-and-grid:Inferred | reference |",
        ]);
        assert_eq!(
            parse_catalog(&text),
            Err(vec![CatalogError::DuplicateId {
                row: 4,
                id: "DQ-01".into(),
            }])
        );
    }

    #[test]
    fn invalid_topic_reports_id_and_row() {
        let text = table(&["| DQ-01 | layouts | q | search-and-grid:Confirmed | probe |"]);
        assert_eq!(
            parse_catalog(&text),
            Err(vec![CatalogError::InvalidTopic {
                row: 3,
                id: "DQ-01".into(),
                topic: "layouts".into(),
            }])
        );
    }

    #[test]
    fn malformed_needed_by_reports_id_and_row() {
        let text = table(&["| DQ-01 | layout | q | search-and-grid | probe |"]);
        assert_eq!(
            parse_catalog(&text),
            Err(vec![CatalogError::InvalidNeededBy {
                row: 3,
                id: "DQ-01".into(),
                item: "search-and-grid".into(),
            }])
        );
    }

    #[test]
    fn invalid_confidence_tag_reports_id_and_row() {
        let text = table(&["| DQ-01 | layout | q | search-and-grid:Certain | probe |"]);
        assert_eq!(
            parse_catalog(&text),
            Err(vec![CatalogError::InvalidConfidenceTag {
                row: 3,
                id: "DQ-01".into(),
                tag: "Certain".into(),
            }])
        );
    }

    #[test]
    fn invalid_method_reports_id_and_row() {
        let text = table(&["| DQ-01 | layout | q | search-and-grid:Confirmed | cheat-engine |"]);
        assert_eq!(
            parse_catalog(&text),
            Err(vec![CatalogError::InvalidMethod {
                row: 3,
                id: "DQ-01".into(),
                method: "cheat-engine".into(),
            }])
        );
    }

    #[test]
    fn collects_every_error_in_document_order() {
        let text = table(&[
            "| DQ-01 | layouts | q | search-and-grid:Confirmed | probe |",
            "| DQ-02 | layout | q | search-and-grid:Certain | cheat-engine |",
        ]);
        let errors = parse_catalog(&text).expect_err("two bad rows");
        assert_eq!(
            errors,
            vec![
                CatalogError::InvalidTopic {
                    row: 3,
                    id: "DQ-01".into(),
                    topic: "layouts".into(),
                },
                CatalogError::InvalidConfidenceTag {
                    row: 4,
                    id: "DQ-02".into(),
                    tag: "Certain".into(),
                },
                CatalogError::InvalidMethod {
                    row: 4,
                    id: "DQ-02".into(),
                    method: "cheat-engine".into(),
                },
            ]
        );
    }

    #[test]
    fn enum_helpers_cover_the_allowed_sets() {
        for topic in Topic::ALL {
            assert_eq!(Topic::parse(topic.as_str()), Some(topic));
        }
        for method in Method::ALL {
            assert_eq!(Method::parse(method.as_str()), Some(method));
        }
        for tag in ConfidenceTag::ALL {
            assert_eq!(ConfidenceTag::parse(tag.as_str()), Some(tag));
        }
        assert_eq!(Topic::parse("Layout"), None);
        assert_eq!(Method::parse("static_scan"), None);
        assert_eq!(ConfidenceTag::parse("confirmed"), None);
    }

    #[test]
    fn real_catalog_parses_and_covers_every_topic_and_tracked_gap() {
        let text = include_str!("../../../docs/re-notes/diagnosis-questions.md");
        let catalog = parse_catalog(text).expect("the real Question_Catalog parses");

        for topic in Topic::ALL {
            assert!(
                catalog.rows.iter().any(|row| row.topic == topic),
                "no Diagnosis_Question covers topic `{}`",
                topic.as_str()
            );
        }

        // Requirement 1.3: one tracked question per Unknown gap named in
        // docs/re-notes/inferred-baseline.md.
        for id in ["DQ-11", "DQ-17", "DQ-34", "DQ-37", "DQ-38"] {
            assert!(catalog.get(id).is_some(), "missing tracked gap {id}");
        }
    }
}
