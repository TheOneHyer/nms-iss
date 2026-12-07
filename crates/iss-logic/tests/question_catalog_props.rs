// Feature: diagnosis-probes, Property 1: Question catalog parse round trip and uniqueness

use iss_logic::question_catalog::{
    CatalogError, CatalogRow, ConfidenceTag, Method, NeededBy, QuestionCatalog, Topic,
    parse_catalog, render_catalog,
};
use proptest::prelude::*;

/// A question body without its generated identifier.
fn row_body() -> impl Strategy<Value = CatalogRow> {
    (
        prop::sample::select(Topic::ALL.to_vec()),
        question_text(),
        needed_by(),
        methods(),
    )
        .prop_map(|(topic, question, needed_by, methods)| CatalogRow {
            id: String::new(),
            topic,
            question,
            needed_by,
            methods,
        })
}

/// Unique `DQ-NN` identifiers paired with generated valid rows.
fn catalog() -> impl Strategy<Value = QuestionCatalog> {
    prop::collection::hash_set(0u8..100, 0..=40).prop_flat_map(|ids| {
        let ids: Vec<u8> = ids.into_iter().collect();
        let count = ids.len();
        prop::collection::vec(row_body(), count).prop_map(move |bodies| {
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

/// A nonempty one-line question, without the `|` cell separator or outer whitespace.
fn question_text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9]([A-Za-z0-9 ?,.()/_'+?-]{0,62}[A-Za-z0-9?])?"
}

/// A nonempty list of valid `<spec>:<Confidence_Tag>` items.
fn needed_by() -> impl Strategy<Value = Vec<NeededBy>> {
    let specs = prop::sample::select(vec![
        "loader-and-skeleton",
        "search-and-grid",
        "sort-and-organize",
        "packaging-and-release",
    ]);
    let tags = prop::sample::select(ConfidenceTag::ALL.to_vec());
    prop::collection::vec(
        (specs, tags).prop_map(|(spec, minimum)| NeededBy {
            spec: spec.to_owned(),
            minimum,
        }),
        1..=4,
    )
}

/// A nonempty list of allowed methods.
fn methods() -> impl Strategy<Value = Vec<Method>> {
    prop::collection::vec(prop::sample::select(Method::ALL.to_vec()), 1..=5)
}

/// A lowercase token that is not one of the eight topic slugs.
fn invalid_topic() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{0,20}".prop_filter("must not be an allowed topic", |topic| {
        Topic::parse(topic).is_none()
    })
}

/// A lowercase token that is not one of the allowed methods.
fn invalid_method() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{0,20}".prop_filter("must not be an allowed method", |method| {
        Method::parse(method).is_none()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 1.1, 1.4**
    ///
    /// Rendering valid catalog rows and parsing them recovers exactly those rows.
    #[test]
    fn catalog_render_parse_round_trip(catalog in catalog()) {
        let rendered = render_catalog(&catalog);
        prop_assert_eq!(parse_catalog(&rendered), Ok(catalog));
    }

    /// **Validates: Requirements 1.1, 1.4**
    ///
    /// Repeating an identifier produces an error naming that identifier.
    #[test]
    fn duplicate_ids_are_rejected(catalog in catalog().prop_filter("at least one row", |catalog| {
        !catalog.rows.is_empty()
    })) {
        let expected_row = catalog.rows.len() + 3;
        let duplicate = catalog.rows[0].clone();
        let duplicate_id = duplicate.id.clone();
        let mut with_duplicate = catalog;
        with_duplicate.rows.push(duplicate);

        let errors = parse_catalog(&render_catalog(&with_duplicate))
            .expect_err("a repeated DQ-NN identifier must fail");
        prop_assert!(errors.iter().any(|error| error.to_string().contains(&duplicate_id)));
        prop_assert_eq!(
            errors,
            vec![CatalogError::DuplicateId {
                row: expected_row,
                id: duplicate_id,
            }]
        );
    }

    /// **Validates: Requirements 1.1, 1.4**
    ///
    /// A topic or method outside the allowed sets is rejected and names its row's id.
    #[test]
    fn invalid_topics_and_methods_are_rejected(
        topic in invalid_topic(),
        method in invalid_method(),
    ) {
        let text = format!(
            "| ID | Topic | Question | Needed by | Method |\n\
             |----|-------|----------|-----------|--------|\n\
             | DQ-12 | {topic} | Which layout is used? | search-and-grid:Confirmed | probe |\n\
             | DQ-13 | layout | How is taking performed? | search-and-grid:Inferred | {method} |\n"
        );

        let errors = parse_catalog(&text).expect_err("invalid topic and method must fail");
        prop_assert!(errors.iter().all(|error| error.to_string().contains("DQ-")));
        prop_assert_eq!(
            errors,
            vec![
                CatalogError::InvalidTopic {
                    row: 3,
                    id: "DQ-12".to_owned(),
                    topic,
                },
                CatalogError::InvalidMethod {
                    row: 4,
                    id: "DQ-13".to_owned(),
                    method,
                },
            ]
        );
    }
}
