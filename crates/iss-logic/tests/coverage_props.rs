// Feature: diagnosis-probes, Property 7: Coverage equals the strongest tag, and blockers follow rank

use iss_logic::coverage::{CoverageTag, QuestionCoverage, coverage, is_blocker};
use iss_logic::question_catalog::{
    CatalogRow, ConfidenceTag, Method, NeededBy, QuestionCatalog, Topic,
};
use iss_logic::re_notes::FactEntry;
use proptest::prelude::*;
use std::collections::BTreeMap;

fn confidence_tag() -> impl Strategy<Value = ConfidenceTag> {
    prop::sample::select(ConfidenceTag::ALL.to_vec())
}

fn needed_by() -> impl Strategy<Value = Vec<NeededBy>> {
    let specs = prop::sample::select(vec![
        "loader-and-skeleton",
        "search-and-grid",
        "sort-and-organize",
        "packaging-and-release",
    ]);
    prop::collection::vec(
        (specs, confidence_tag()).prop_map(|(spec, minimum)| NeededBy {
            spec: spec.to_owned(),
            minimum,
        }),
        1..=4,
    )
}

fn catalog_row_body() -> impl Strategy<Value = CatalogRow> {
    (
        prop::sample::select(Topic::ALL.to_vec()),
        needed_by(),
        prop::collection::vec(prop::sample::select(Method::ALL.to_vec()), 1..=3),
    )
        .prop_map(|(topic, needed_by, methods)| CatalogRow {
            id: String::new(),
            topic,
            question: "Generated diagnosis question?".to_owned(),
            needed_by,
            methods,
        })
}

/// Catalogs have unique `DQ-NN` identifiers and at least one Needed-by
/// minimum per row, so every row exercises the blocker rule.
fn catalog() -> impl Strategy<Value = QuestionCatalog> {
    prop::collection::hash_set(0u8..100, 0..=12).prop_flat_map(|ids| {
        let mut ids = ids.into_iter().collect::<Vec<_>>();
        ids.sort_unstable();
        let count = ids.len();
        prop::collection::vec(catalog_row_body(), count).prop_map(move |bodies| {
            let rows = ids
                .iter()
                .zip(bodies)
                .map(|(number, mut row)| {
                    row.id = format!("DQ-{number:02}");
                    row
                })
                .collect();
            QuestionCatalog { rows }
        })
    })
}

/// An entry whose tag, build, and question list vary independently. Most
/// entries use the selected build so the coverage result is non-trivial; some
/// name another build or `Unknown` and must not count.
fn fact_entry(build: u32) -> impl Strategy<Value = FactEntry> {
    let build_text = prop_oneof![
        5 => Just(build.to_string()),
        2 => (1u32..=999_999).prop_map(|other| other.to_string()),
        1 => Just("Unknown".to_owned()),
    ];
    let question_ids = prop::collection::vec(0u8..100, 0..=5);

    (confidence_tag(), build_text, question_ids).prop_map(|(tag, entry_build, ids)| {
        let questions = ids
            .into_iter()
            .map(|id| format!("DQ-{id:02}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut fields = BTreeMap::new();
        fields.insert("Tag".to_owned(), tag.as_str().to_owned());
        fields.insert("Game_Build".to_owned(), entry_build);
        fields.insert("Question".to_owned(), questions);

        FactEntry {
            file: "generated-coverage.md".to_owned(),
            title: "Generated coverage entry".to_owned(),
            line: 1,
            fields,
            history: vec!["2026-12-06: generated.".to_owned()],
        }
    })
}

fn scenario() -> impl Strategy<Value = (u32, QuestionCatalog, Vec<FactEntry>)> {
    (1u32..=999_999).prop_flat_map(|build| {
        (
            Just(build),
            catalog(),
            prop::collection::vec(fact_entry(build), 0..=16),
        )
    })
}

fn scenario_with_extra() -> impl Strategy<Value = (u32, QuestionCatalog, Vec<FactEntry>, FactEntry)>
{
    scenario().prop_flat_map(|(build, catalog, entries)| {
        (Just(build), Just(catalog), Just(entries), fact_entry(build))
    })
}

/// Independent rank model from Property 7, used instead of the production
/// enum's derived ordering or `rank` method.
fn reference_tag_rank(tag: CoverageTag) -> u8 {
    match tag {
        CoverageTag::Unanswered => 0,
        CoverageTag::Unknown => 1,
        CoverageTag::Inferred => 2,
        CoverageTag::Confirmed => 3,
    }
}

fn reference_minimum_rank(tag: ConfidenceTag) -> u8 {
    match tag {
        ConfidenceTag::Unknown => 1,
        ConfidenceTag::Inferred => 2,
        ConfidenceTag::Confirmed => 3,
    }
}

fn reference_tag(rank: u8) -> CoverageTag {
    match rank {
        3 => CoverageTag::Confirmed,
        2 => CoverageTag::Inferred,
        1 => CoverageTag::Unknown,
        _ => CoverageTag::Unanswered,
    }
}

/// Independent reference for coverage: maximum tag rank among entries for the
/// selected build that list each question, with no entries meaning Unanswered.
fn reference_coverage(
    entries: &[FactEntry],
    catalog: &QuestionCatalog,
    build: u32,
) -> Vec<QuestionCoverage> {
    let build = build.to_string();

    catalog
        .rows
        .iter()
        .map(|row| {
            let mut strongest = 0u8;
            for entry in entries {
                if entry.field("Game_Build") != Some(build.as_str()) {
                    continue;
                }
                let rank = match entry.field("Tag") {
                    Some("Confirmed") => 3,
                    Some("Inferred") => 2,
                    Some("Unknown") => 1,
                    _ => continue,
                };
                let answers_question = entry.field("Question").is_some_and(|questions| {
                    questions.split(',').map(str::trim).any(|id| id == row.id)
                });
                if answers_question {
                    strongest = strongest.max(rank);
                }
            }
            QuestionCoverage::new(row.id.clone(), reference_tag(strongest))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.13, 20.2**
    ///
    /// Coverage is the strongest valid tag for the selected build per
    /// question. Every Needed-by minimum is checked against that result with
    /// the independent Confirmed > Inferred > Unknown > Unanswered rank.
    #[test]
    fn coverage_and_blockers_follow_the_strongest_tag(
        (build, catalog, entries) in scenario()
    ) {
        let actual = coverage(&entries, &catalog, build);
        let expected = reference_coverage(&entries, &catalog, build);
        prop_assert_eq!(&actual, &expected);

        for (row, question_coverage) in catalog.rows.iter().zip(&actual) {
            for needed in &row.needed_by {
                let expected_blocker = reference_tag_rank(question_coverage.strongest)
                    < reference_minimum_rank(needed.minimum);
                prop_assert_eq!(
                    is_blocker(question_coverage.strongest, needed.minimum),
                    expected_blocker,
                    "question {} with {:?} against {}:{} minimum",
                    row.id,
                    question_coverage.strongest,
                    needed.spec,
                    needed.minimum.as_str()
                );
            }
        }
    }

    /// **Validates: Requirements 3.13, 20.2**
    ///
    /// With no entries, every question is Unanswered rather than borrowing a
    /// tag from another build.
    #[test]
    fn empty_entries_leave_every_question_unanswered(
        (build, catalog) in (1u32..=999_999, catalog())
    ) {
        let actual = coverage(&[], &catalog, build);
        let expected = catalog
            .rows
            .iter()
            .map(|row| QuestionCoverage::new(row.id.clone(), CoverageTag::Unanswered))
            .collect::<Vec<_>>();
        prop_assert_eq!(actual, expected);
    }

    /// **Validates: Requirements 3.13, 20.2**
    ///
    /// Adding an entry cannot lower any question's coverage.
    #[test]
    fn adding_an_entry_never_lowers_coverage(
        (build, catalog, entries, extra) in scenario_with_extra()
    ) {
        let before = coverage(&entries, &catalog, build);
        let mut augmented = entries;
        augmented.push(extra);
        let after = coverage(&augmented, &catalog, build);

        prop_assert_eq!(before.len(), after.len());
        for (before, after) in before.iter().zip(&after) {
            prop_assert_eq!(&before.id, &after.id);
            prop_assert!(
                reference_tag_rank(after.strongest) >= reference_tag_rank(before.strongest),
                "question {} dropped from {:?} to {:?}",
                before.id,
                before.strongest,
                after.strongest
            );
        }
    }
}
