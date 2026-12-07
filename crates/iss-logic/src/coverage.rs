//! Coverage of the `Question_Catalog` by build-specific fact entries.
//!
//! Coverage answers each `Diagnosis_Question` with the strongest tag among
//! the entries for one `Game_Build`, or `Unanswered` when no entry answers it.
//! An `Unknown` entry therefore counts as answered, but ranks below every
//! positive confidence tag and below the requirements that depend on it.

use crate::question_catalog::{ConfidenceTag, QuestionCatalog};
use crate::re_notes::{FactEntry, parse_question_ids};

/// The strongest answer a set of entries gives to one question.
///
/// Variants are declared in ascending rank order so the derived ordering
/// matches `Confirmed > Inferred > Unknown > Unanswered`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CoverageTag {
    /// No entry for the selected build answers the question.
    Unanswered,
    /// An entry answers it, but its value is not established.
    Unknown,
    /// An entry answers it from reference material or indirect evidence.
    Inferred,
    /// An entry answers it with direct evidence on the selected build.
    Confirmed,
}

impl CoverageTag {
    /// Every coverage tag, in descending confidence order.
    pub const ALL: [Self; 4] = [
        Self::Confirmed,
        Self::Inferred,
        Self::Unknown,
        Self::Unanswered,
    ];

    /// The spelling used in coverage reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "Confirmed",
            Self::Inferred => "Inferred",
            Self::Unknown => "Unknown",
            Self::Unanswered => "Unanswered",
        }
    }

    /// Parses the exact report spelling, or `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "Confirmed" => Some(Self::Confirmed),
            "Inferred" => Some(Self::Inferred),
            "Unknown" => Some(Self::Unknown),
            "Unanswered" => Some(Self::Unanswered),
            _ => None,
        }
    }

    /// Numeric rank used by the blocker rule.
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Unanswered => 0,
            Self::Unknown => 1,
            Self::Inferred => 2,
            Self::Confirmed => 3,
        }
    }

    /// Converts a catalog/lint confidence tag to a coverage tag.
    #[must_use]
    pub const fn from_confidence(tag: ConfidenceTag) -> Self {
        match tag {
            ConfidenceTag::Confirmed => Self::Confirmed,
            ConfidenceTag::Inferred => Self::Inferred,
            ConfidenceTag::Unknown => Self::Unknown,
        }
    }
}

impl From<ConfidenceTag> for CoverageTag {
    fn from(tag: ConfidenceTag) -> Self {
        Self::from_confidence(tag)
    }
}

/// Allows an absent answer to be passed directly to [`is_blocker`].
impl From<Option<ConfidenceTag>> for CoverageTag {
    fn from(tag: Option<ConfidenceTag>) -> Self {
        tag.map_or(Self::Unanswered, Self::from_confidence)
    }
}

/// Short name for [`CoverageTag`].
pub type Coverage = CoverageTag;

/// The coverage result for one `Diagnosis_Question`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionCoverage {
    /// The `DQ-NN` identifier from the catalog.
    pub id: String,
    /// The strongest tag among matching entries, or `Unanswered`.
    pub strongest: CoverageTag,
}

impl QuestionCoverage {
    /// Builds a coverage result.
    #[must_use]
    pub fn new(id: impl Into<String>, strongest: CoverageTag) -> Self {
        Self {
            id: id.into(),
            strongest,
        }
    }

    /// The `DQ-NN` identifier from the catalog.
    #[must_use]
    pub fn question_id(&self) -> &str {
        &self.id
    }

    /// The strongest tag among matching entries, or `Unanswered`.
    #[must_use]
    pub const fn strongest(&self) -> CoverageTag {
        self.strongest
    }
}

/// Returns one coverage result per catalog row, in catalog order.
///
/// Only entries whose `Game_Build` field exactly matches `build` count. Entries
/// tagged `Unknown` answer a question with [`CoverageTag::Unknown`]; entries
/// with no valid tag do not answer it. The `Question` field is the same
/// comma-separated list accepted by the notes linter.
#[must_use]
pub fn coverage(
    entries: &[FactEntry],
    catalog: &QuestionCatalog,
    build: u32,
) -> Vec<QuestionCoverage> {
    let build = build.to_string();

    catalog
        .rows
        .iter()
        .map(|row| {
            let mut strongest = CoverageTag::Unanswered;

            for entry in entries {
                if entry.field("Game_Build") != Some(build.as_str()) {
                    continue;
                }
                let Some(tag) = entry
                    .field("Tag")
                    .and_then(ConfidenceTag::parse)
                    .map(CoverageTag::from_confidence)
                else {
                    continue;
                };
                let answers_question = entry.field("Question").is_some_and(|questions| {
                    parse_question_ids(questions).iter().any(|id| id == &row.id)
                });

                if answers_question && tag > strongest {
                    strongest = tag;
                }
            }

            QuestionCoverage::new(row.id.clone(), strongest)
        })
        .collect()
}

/// Returns true when `strongest` is below the required `minimum`.
///
/// Both arguments accept a [`CoverageTag`]; a [`ConfidenceTag`] converts to the
/// corresponding coverage tag. `None` for `strongest` means `Unanswered`, which
/// is a blocker for every catalog minimum.
#[must_use]
pub fn is_blocker(strongest: impl Into<CoverageTag>, minimum: impl Into<CoverageTag>) -> bool {
    strongest.into().rank() < minimum.into().rank()
}

#[cfg(test)]
mod tests {
    use super::{CoverageTag, QuestionCoverage, coverage, is_blocker};
    use crate::question_catalog::{
        CatalogRow, ConfidenceTag, Method, NeededBy, QuestionCatalog, Topic,
    };
    use crate::re_notes::FactEntry;
    use std::collections::BTreeMap;

    const BUILD: u32 = 187_408;

    fn catalog(rows: &[(&str, ConfidenceTag)]) -> QuestionCatalog {
        QuestionCatalog {
            rows: rows
                .iter()
                .map(|(id, minimum)| CatalogRow {
                    id: (*id).to_owned(),
                    topic: Topic::Layout,
                    question: format!("Question {id}?"),
                    needed_by: vec![NeededBy {
                        spec: "search-and-grid".to_owned(),
                        minimum: *minimum,
                    }],
                    methods: vec![Method::Probe],
                })
                .collect(),
        }
    }

    fn entry(tag: &str, build: &str, questions: &str) -> FactEntry {
        let mut fields = BTreeMap::new();
        fields.insert("Tag".to_owned(), tag.to_owned());
        fields.insert("Game_Build".to_owned(), build.to_owned());
        fields.insert("Question".to_owned(), questions.to_owned());
        FactEntry {
            file: "test.md".to_owned(),
            title: format!("{tag} fact"),
            line: 1,
            fields,
            history: vec!["2026-12-06: test entry".to_owned()],
        }
    }

    #[test]
    fn strongest_tag_selection_uses_rank_not_entry_order() {
        let catalog = catalog(&[
            ("DQ-01", ConfidenceTag::Confirmed),
            ("DQ-02", ConfidenceTag::Inferred),
        ]);
        let entries = vec![
            entry("Confirmed", "187408", "DQ-01"),
            entry("Unknown", "187408", "DQ-01, DQ-02"),
            entry("Inferred", "187408", "DQ-01"),
            entry("Inferred", "187408", "DQ-02"),
        ];

        assert_eq!(
            coverage(&entries, &catalog, BUILD),
            vec![
                QuestionCoverage::new("DQ-01", CoverageTag::Confirmed),
                QuestionCoverage::new("DQ-02", CoverageTag::Inferred),
            ]
        );
    }

    #[test]
    fn only_entries_for_the_requested_build_count() {
        let catalog = catalog(&[("DQ-01", ConfidenceTag::Confirmed)]);
        let entries = vec![
            entry("Confirmed", "187409", "DQ-01"),
            entry("Inferred", "187408", "DQ-01"),
            entry("Unknown", "187409", "DQ-01"),
        ];

        assert_eq!(
            coverage(&entries, &catalog, BUILD),
            vec![QuestionCoverage::new("DQ-01", CoverageTag::Inferred)]
        );
    }

    #[test]
    fn questions_without_a_matching_entry_are_unanswered() {
        let catalog = catalog(&[
            ("DQ-01", ConfidenceTag::Unknown),
            ("DQ-02", ConfidenceTag::Confirmed),
        ]);
        let entries = vec![
            entry("Confirmed", "187409", "DQ-01"),
            entry("Inferred", "187408", "DQ-99"),
        ];

        assert_eq!(
            coverage(&entries, &catalog, BUILD),
            vec![
                QuestionCoverage::new("DQ-01", CoverageTag::Unanswered),
                QuestionCoverage::new("DQ-02", CoverageTag::Unanswered),
            ]
        );
    }

    #[test]
    fn an_unknown_entry_counts_as_an_unknown_answer() {
        let catalog = catalog(&[("DQ-01", ConfidenceTag::Unknown)]);
        let entries = vec![entry("Unknown", "187408", "DQ-01")];

        assert_eq!(
            coverage(&entries, &catalog, BUILD),
            vec![QuestionCoverage::new("DQ-01", CoverageTag::Unknown)]
        );
    }

    #[test]
    fn blocker_boundaries_follow_the_coverage_rank() {
        for minimum in ConfidenceTag::ALL {
            for strongest in CoverageTag::ALL {
                assert_eq!(
                    is_blocker(strongest, minimum),
                    strongest.rank() < CoverageTag::from_confidence(minimum).rank(),
                    "{strongest:?} against minimum {minimum:?}"
                );
            }
        }

        assert!(is_blocker(CoverageTag::Unanswered, ConfidenceTag::Unknown));
        assert!(!is_blocker(CoverageTag::Unknown, ConfidenceTag::Unknown));
        assert!(is_blocker(CoverageTag::Unknown, ConfidenceTag::Inferred));
        assert!(!is_blocker(CoverageTag::Inferred, ConfidenceTag::Inferred));
        assert!(is_blocker(CoverageTag::Inferred, ConfidenceTag::Confirmed));
        assert!(!is_blocker(
            CoverageTag::Confirmed,
            ConfidenceTag::Confirmed
        ));
    }

    #[test]
    fn blocker_accepts_an_optional_confidence_tag() {
        assert!(is_blocker(None, ConfidenceTag::Unknown));
        assert!(!is_blocker(
            Some(ConfidenceTag::Confirmed),
            ConfidenceTag::Inferred
        ));
    }
}
