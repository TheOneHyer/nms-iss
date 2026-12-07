// Feature: diagnosis-probes, Property 3: Required-field mutation is reported exactly

use iss_logic::question_catalog::{QuestionCatalog, parse_catalog};
use iss_logic::re_notes::{
    FactEntry, RULE_BAD_BUILD, RULE_BAD_DATE, RULE_BAD_METHOD, RULE_BAD_TAG,
    RULE_CONFIRMED_NO_REPRO, RULE_LAYOUT_CROSS_CHECK, RULE_MISSING_FIELD, RULE_PROBE_CITATION,
    RULE_STALE_CONFIRMED, RULE_UNKNOWN_QUESTION, RULE_UNKNOWN_VALUE, lint,
};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// The required fields a `Fact_Entry` must carry, per Requirement 3.2.
#[derive(Debug, Clone, Copy)]
enum RequiredField {
    Tag,
    GameBuild,
    Source,
    Date,
    History,
}

impl RequiredField {
    const ALL: [Self; 5] = [
        Self::Tag,
        Self::GameBuild,
        Self::Source,
        Self::Date,
        Self::History,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Tag => "Tag",
            Self::GameBuild => "Game_Build",
            Self::Source => "Source",
            Self::Date => "Date",
            Self::History => "History",
        }
    }

    fn remove_from(self, entry: &mut FactEntry) {
        match self {
            Self::History => entry.history.clear(),
            field => {
                entry.fields.remove(field.name());
            }
        }
    }
}

fn required_field() -> impl Strategy<Value = RequiredField> {
    prop::sample::select(RequiredField::ALL.to_vec())
}

fn word() -> impl Strategy<Value = String> {
    "[A-Za-z0-9][A-Za-z0-9_./()+-]{0,15}"
}

/// A nonempty, single-line value with no control-line prefixes.
fn text_line() -> impl Strategy<Value = String> {
    prop::collection::vec(word(), 1..=6).prop_map(|words| words.join(" "))
}

/// A day 28 or earlier is valid in every month, including February.
fn valid_date() -> impl Strategy<Value = String> {
    (2020u16..=2030, 1u8..=12, 1u8..=28)
        .prop_map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
}

fn game_build() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => (1u32..=999_999).prop_map(|build| build.to_string()),
        1 => Just("Unknown".to_owned()),
    ]
}

/// A non-probe method, so a mutation cannot also trip `probe-citation`.
fn method() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["reference", "static-scan", "ghidra", "x64dbg"])
}

/// A catalog with a non-layout question, so Confirmed entries need no
/// `Cross_Check` for the baseline to be valid.
fn catalog() -> QuestionCatalog {
    parse_catalog(
        "| ID | Topic | Question | Needed by | Method |\n\
         |----|-------|----------|-----------|--------|\n\
         | DQ-02 | reach | Which containers are reachable? | search-and-grid:Inferred | reference, probe |\n",
    )
    .expect("valid test catalog")
}

/// A `Fact_Entry` that satisfies every lint rule, so removing one required
/// field is the only possible error after the mutation.
fn valid_entry() -> impl Strategy<Value = FactEntry> {
    (
        text_line(),
        prop::sample::select(vec!["Confirmed", "Inferred", "Unknown"]),
        game_build(),
        text_line(),
        valid_date(),
        text_line(),
        text_line(),
        text_line(),
        method(),
        prop::collection::vec(text_line(), 1..=3),
    )
        .prop_map(
            |(title, tag, build, source, date, value, evidence, notes, method, history)| {
                let value = if tag == "Unknown" {
                    "Unknown".to_owned()
                } else {
                    value
                };
                let evidence = if tag == "Confirmed" {
                    format!("Reproduce: {evidence}")
                } else {
                    evidence
                };

                let mut fields = BTreeMap::new();
                fields.insert("Tag".to_owned(), tag.to_owned());
                fields.insert("Game_Build".to_owned(), build);
                fields.insert("Source".to_owned(), source);
                fields.insert("Date".to_owned(), date);
                fields.insert("Value".to_owned(), value);
                fields.insert("Evidence".to_owned(), evidence);
                fields.insert("Notes".to_owned(), notes);
                fields.insert("Question".to_owned(), "DQ-02".to_owned());
                fields.insert("Method".to_owned(), method.to_owned());

                FactEntry {
                    file: "generated.md".to_owned(),
                    title,
                    line: 1,
                    fields,
                    history,
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.2, 3.8**
    ///
    /// Removing exactly one required field from a valid Fact_Entry produces
    /// exactly one `missing-field` error, naming the file, entry title, and
    /// that field, and no other error.
    #[test]
    fn required_field_mutation_is_reported_exactly(
        entry in valid_entry(),
        removed in required_field(),
    ) {
        let catalog = catalog();
        let baseline = lint(std::slice::from_ref(&entry), &catalog, None);
        prop_assert!(
            baseline.errors.is_empty(),
            "generator produced an invalid entry: {:?}",
            baseline.errors
        );

        let mut mutated = entry.clone();
        removed.remove_from(&mut mutated);

        let report = lint(std::slice::from_ref(&mutated), &catalog, None);
        prop_assert_eq!(report.errors.len(), 1, "{:?}", report.errors);

        let finding = &report.errors[0];
        let name = removed.name();
        prop_assert_eq!(finding.rule, RULE_MISSING_FIELD);
        prop_assert_eq!(&finding.file, &entry.file);
        prop_assert_eq!(&finding.title, &entry.title);
        prop_assert!(finding.message.contains(&entry.file), "{}", finding.message);
        prop_assert!(finding.message.contains(&entry.title), "{}", finding.message);
        prop_assert!(
            finding.message.contains(&format!("`{name}`")),
            "{}",
            finding.message
        );
        prop_assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }
}
// Feature: diagnosis-probes, Property 4: Field validators match their definitions

/// The definitions of the three validated fields, from the design:
/// - Tag is `Confirmed`, `Inferred`, or `Unknown`.
/// - Date is `YYYY-MM-DD` naming a real Gregorian date.
/// - `Game_Build` is `Unknown` or a non-empty string of ASCII digits.
fn tag_is_valid(value: &str) -> bool {
    matches!(value, "Confirmed" | "Inferred" | "Unknown")
}

fn build_is_valid(value: &str) -> bool {
    value == "Unknown" || (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Independent days-in-month model for the proleptic Gregorian calendar.
/// Year 0 is a leap year, matching the design's date definition.
fn reference_days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

/// Independent reference for `YYYY-MM-DD` with a real Gregorian date.
fn date_is_valid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| index != 4 && index != 7 && !byte.is_ascii_digit())
    {
        return false;
    }

    let number = |slice: &[u8]| {
        slice
            .iter()
            .fold(0u32, |value, digit| value * 10 + u32::from(digit - b'0'))
    };
    let year = number(&bytes[0..4]);
    let month = number(&bytes[5..7]);
    let day = number(&bytes[8..10]);

    (1..=12).contains(&month) && day != 0 && day <= reference_days_in_month(year, month)
}

fn tag_string() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => prop::sample::select(vec!["Confirmed", "Inferred", "Unknown"])
            .prop_map(str::to_owned),
        2 => prop::sample::select(vec![
            "", "confirmed", "CONFIRMED", "Inferred ", " Unknown", "Certain", "Unknown\n",
            "Confirmed\t",
        ])
        .prop_map(str::to_owned),
        4 => "[ -~]{0,16}",
    ]
}

fn valid_date_string() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => (0u32..=9999, 1u32..=12, 1u32..=28)
            .prop_map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}")),
        1 => prop::sample::select(vec![
            "0000-02-29",
            "1900-02-28",
            "2000-02-29",
            "2024-02-29",
            "9999-12-31",
        ])
        .prop_map(str::to_owned),
    ]
}

fn date_string() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => valid_date_string(),
        2 => (0u32..=9999, 0u32..=15, 0u32..=32)
            .prop_map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}")),
        1 => prop::sample::select(vec![
            "1900-02-29",
            "2023-02-29",
            "2024-13-01",
            "2024-00-10",
            "2024-01-00",
            "2024-04-31",
            "2024-1-01",
            "2024-01-1",
            "20240101",
            "2024/01/01",
            " 2024-01-01",
            "2024-01-01 ",
            "not-a-date",
            "",
        ])
        .prop_map(str::to_owned),
        3 => "[ -~]{0,12}",
    ]
}

fn build_string() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => "[0-9]{1,9}",
        1 => Just("Unknown".to_owned()),
        2 => prop::sample::select(vec![
            "",
            "unknown",
            "UNKNOWN",
            " 187408",
            "187408 ",
            "+187408",
            "-1",
            "187408\n",
            "１２３",
            "12 34",
        ])
        .prop_map(str::to_owned),
        3 => "[ -~]{0,12}",
    ]
}

/// A `Fact_Entry` whose other fields satisfy every lint rule under all three
/// valid tags, so changing one field isolates its validator.
fn validator_entry(tag: &str, date: &str, build: &str) -> FactEntry {
    let mut fields = BTreeMap::new();
    fields.insert("Tag".to_owned(), tag.to_owned());
    fields.insert("Game_Build".to_owned(), build.to_owned());
    fields.insert("Source".to_owned(), "reference source".to_owned());
    fields.insert("Date".to_owned(), date.to_owned());
    fields.insert("Value".to_owned(), "Unknown".to_owned());
    fields.insert("Evidence".to_owned(), "Reproduce: steps".to_owned());
    fields.insert("Notes".to_owned(), "notes".to_owned());
    fields.insert("Method".to_owned(), "reference".to_owned());

    FactEntry {
        file: "validators.md".to_owned(),
        title: "Validator entry".to_owned(),
        line: 3,
        fields,
        history: vec!["2026-12-01 — Inferred: recorded.".to_owned()],
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.3, 3.4, 3.5**
    ///
    /// `bad-tag` is reported exactly when the Tag is outside
    /// {Confirmed, Inferred, Unknown}, and the rejection names the file and
    /// entry title.
    #[test]
    fn tag_validator_matches_its_definition(tag in tag_string()) {
        let entry = validator_entry(&tag, "2026-12-06", "187408");
        let report = lint(std::slice::from_ref(&entry), &catalog(), None);
        let valid = tag_is_valid(&tag);

        if valid {
            prop_assert!(
                report.errors.is_empty(),
                "valid Tag {:?} produced errors: {:?}",
                tag,
                report.errors
            );
        }
        else {
            prop_assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
            let finding = &report.errors[0];
            prop_assert_eq!(finding.rule, RULE_BAD_TAG);
            prop_assert_eq!(finding.file.as_str(), "validators.md");
            prop_assert_eq!(finding.title.as_str(), "Validator entry");
            prop_assert!(finding.message.contains("validators.md"), "{}", finding.message);
            prop_assert!(finding.message.contains("Validator entry"), "{}", finding.message);
        }
        prop_assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    /// **Validates: Requirements 3.3, 3.4, 3.5**
    ///
    /// `bad-date` is reported exactly when the Date is not a `YYYY-MM-DD` real
    /// Gregorian date, compared with an independent days-in-month model, and
    /// the rejection names the file and entry title.
    #[test]
    fn date_validator_matches_its_definition(date in date_string()) {
        let entry = validator_entry("Inferred", &date, "187408");
        let report = lint(std::slice::from_ref(&entry), &catalog(), None);
        let valid = date_is_valid(&date);

        if valid {
            prop_assert!(
                report.errors.is_empty(),
                "valid Date {:?} produced errors: {:?}",
                date,
                report.errors
            );
        }
        else {
            prop_assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
            let finding = &report.errors[0];
            prop_assert_eq!(finding.rule, RULE_BAD_DATE);
            prop_assert_eq!(finding.file.as_str(), "validators.md");
            prop_assert_eq!(finding.title.as_str(), "Validator entry");
            prop_assert!(finding.message.contains("validators.md"), "{}", finding.message);
            prop_assert!(finding.message.contains("Validator entry"), "{}", finding.message);
        }
        prop_assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    /// **Validates: Requirements 3.3, 3.4, 3.5**
    ///
    /// `bad-build` is reported exactly when Game_Build is neither `Unknown`
    /// nor a non-empty string of ASCII digits, and the rejection names the
    /// file and entry title.
    #[test]
    fn build_validator_matches_its_definition(build in build_string()) {
        let entry = validator_entry("Inferred", "2026-12-06", &build);
        let report = lint(std::slice::from_ref(&entry), &catalog(), None);
        let valid = build_is_valid(&build);

        if valid {
            prop_assert!(
                report.errors.is_empty(),
                "valid Game_Build {:?} produced errors: {:?}",
                build,
                report.errors
            );
        }
        else {
            prop_assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
            let finding = &report.errors[0];
            prop_assert_eq!(finding.rule, RULE_BAD_BUILD);
            prop_assert_eq!(finding.file.as_str(), "validators.md");
            prop_assert_eq!(finding.title.as_str(), "Validator entry");
            prop_assert!(finding.message.contains("validators.md"), "{}", finding.message);
            prop_assert!(finding.message.contains("Validator entry"), "{}", finding.message);
        }
        prop_assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }
}
// Feature: diagnosis-probes, Property 5: Rule errors equal the reference predicates

/// A question id selected for the generated entry. The generated catalog knows
/// `DQ-01` (layout), `DQ-02` (reach), and `DQ-03` (taking); `DQ-99` is unknown.
#[derive(Debug, Clone, Copy)]
enum PredicateQuestion {
    Layout,
    Reach,
    Taking,
    Unknown,
}

impl PredicateQuestion {
    const fn id(self) -> &'static str {
        match self {
            Self::Layout => "DQ-01",
            Self::Reach => "DQ-02",
            Self::Taking => "DQ-03",
            Self::Unknown => "DQ-99",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PredicateMethod {
    Absent,
    Valid(&'static str),
    Probe,
    Invalid(&'static str),
}

impl PredicateMethod {
    const fn field_value(self) -> Option<&'static str> {
        match self {
            Self::Absent => None,
            Self::Valid(method) | Self::Invalid(method) => Some(method),
            Self::Probe => Some("probe"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum CitationFragment {
    Missing,
    ValidEvidence,
    ValidSource,
    InvalidEvidence,
    InvalidSource,
}

#[derive(Debug, Clone, Copy)]
enum ReproMarker {
    Absent,
    Capitalized,
    Lowercase,
}

fn predicate_catalog() -> QuestionCatalog {
    parse_catalog(
        "| ID | Topic | Question | Needed by | Method |\n\
         |----|-------|----------|-----------|--------|\n\
         | DQ-01 | layout | Where is the store layout? | search-and-grid:Confirmed | static-scan, probe |\n\
         | DQ-02 | reach | Which containers are reachable? | search-and-grid:Inferred | reference, probe |\n\
         | DQ-03 | taking | How does taking work? | sort-and-organize:Inferred | reference, x64dbg |\n",
    )
    .expect("valid rule-predicate catalog")
}

fn predicate_question() -> impl Strategy<Value = PredicateQuestion> {
    prop::sample::select(vec![
        PredicateQuestion::Layout,
        PredicateQuestion::Reach,
        PredicateQuestion::Taking,
        PredicateQuestion::Unknown,
    ])
}

fn predicate_method() -> impl Strategy<Value = PredicateMethod> {
    prop_oneof![
        1 => Just(PredicateMethod::Absent),
        4 => prop::sample::select(vec!["reference", "static-scan", "ghidra", "x64dbg"])
            .prop_map(PredicateMethod::Valid),
        3 => Just(PredicateMethod::Probe),
        2 => prop::sample::select(vec!["", "Probe", "static scan", "reference ", "unknown"])
            .prop_map(PredicateMethod::Invalid),
    ]
}

fn citation_fragment() -> impl Strategy<Value = CitationFragment> {
    prop_oneof![
        3 => Just(CitationFragment::Missing),
        2 => Just(CitationFragment::ValidEvidence),
        2 => Just(CitationFragment::ValidSource),
        1 => Just(CitationFragment::InvalidEvidence),
        1 => Just(CitationFragment::InvalidSource),
    ]
}

fn append_fragment(target: &mut String, text: &str) {
    if !target.is_empty() {
        target.push_str("; ");
    }
    target.push_str(text);
}

fn add_citation_fragment(
    fragment: CitationFragment,
    valid: &str,
    invalid: &str,
    evidence: &mut String,
    source: &mut String,
) {
    match fragment {
        CitationFragment::Missing => {}
        CitationFragment::ValidEvidence => append_fragment(evidence, valid),
        CitationFragment::ValidSource => append_fragment(source, valid),
        CitationFragment::InvalidEvidence => append_fragment(evidence, invalid),
        CitationFragment::InvalidSource => append_fragment(source, invalid),
    }
}

fn predicate_citation_fields(
    repro_marker: ReproMarker,
    path_fragment: CitationFragment,
    build_fragment: CitationFragment,
    nmspy_fragment: CitationFragment,
) -> (String, String) {
    let mut evidence = "Observed behavior".to_owned();
    match repro_marker {
        ReproMarker::Absent => {}
        ReproMarker::Capitalized => {
            append_fragment(&mut evidence, "Reproduce: repeat on the test save");
        }
        ReproMarker::Lowercase => {
            append_fragment(&mut evidence, "reproduce on the test save");
        }
    }

    let mut source = "Reference source".to_owned();
    add_citation_fragment(
        path_fragment,
        "probes/output/20261206T120000Z-abcd/session.jsonl",
        "probes/output/20261206T120000Z-abcd/other.jsonl",
        &mut evidence,
        &mut source,
    );
    add_citation_fragment(
        build_fragment,
        "Game_Build 187408",
        "build 187408",
        &mut evidence,
        &mut source,
    );
    add_citation_fragment(
        nmspy_fragment,
        "nmspy 187080.0",
        "nmspy, marker 3",
        &mut evidence,
        &mut source,
    );
    (evidence, source)
}

/// An entry with valid required fields, date, build, and history. Its tag,
/// question ids, method, citation fragments, value, notes, and cross-check
/// presence are generated independently, so only the six rule predicates
/// under test can produce errors.
fn predicate_entry() -> impl Strategy<Value = FactEntry> {
    (
        prop::sample::select(vec!["Confirmed", "Inferred", "Unknown"]),
        prop::collection::vec(predicate_question(), 0..=4),
        predicate_method(),
        citation_fragment(),
        citation_fragment(),
        citation_fragment(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        prop::sample::select(vec![
            ReproMarker::Absent,
            ReproMarker::Capitalized,
            ReproMarker::Lowercase,
        ]),
    )
        .prop_map(
            |(
                tag,
                questions,
                method,
                path_fragment,
                build_fragment,
                nmspy_fragment,
                unknown_value,
                notes_present,
                cross_check_present,
                repro_marker,
            )| {
                let mut fields = BTreeMap::new();
                fields.insert("Tag".to_owned(), tag.to_owned());
                fields.insert("Game_Build".to_owned(), "187408".to_owned());
                fields.insert("Date".to_owned(), "2026-12-06".to_owned());
                fields.insert(
                    "Value".to_owned(),
                    if unknown_value {
                        "Unknown".to_owned()
                    } else {
                        "observed value".to_owned()
                    },
                );

                if notes_present {
                    fields.insert("Notes".to_owned(), "generated notes".to_owned());
                }
                if cross_check_present {
                    fields.insert(
                        "Cross_Check".to_owned(),
                        "the in-game UI shows the same value".to_owned(),
                    );
                }
                if !questions.is_empty() {
                    fields.insert(
                        "Question".to_owned(),
                        questions
                            .iter()
                            .map(|question| question.id())
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                }
                if let Some(method) = method.field_value() {
                    fields.insert("Method".to_owned(), method.to_owned());
                }

                let (evidence, source) = predicate_citation_fields(
                    repro_marker,
                    path_fragment,
                    build_fragment,
                    nmspy_fragment,
                );

                fields.insert("Evidence".to_owned(), evidence);
                fields.insert("Source".to_owned(), source);

                FactEntry {
                    file: "generated-rules.md".to_owned(),
                    title: "Generated rule entry".to_owned(),
                    line: 1,
                    fields,
                    history: vec!["2026-12-06 — Inferred: generated.".to_owned()],
                }
            },
        )
}

fn reference_question_ids(entry: &FactEntry) -> Vec<&str> {
    entry.field("Question").map_or_else(Vec::new, |value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .collect()
    })
}

fn reference_session_log_citation(text: &str) -> bool {
    text.split("probes/output/")
        .skip(1)
        .any(|tail| tail.contains("/session.jsonl"))
}

fn reference_nmspy_version(text: &str) -> bool {
    for tail in text.split("nmspy").skip(1) {
        let tail = tail.trim_start_matches(|c: char| {
            c.is_ascii_whitespace() || matches!(c, ':' | '=' | '"' | '`')
        });
        let tail = tail.strip_prefix("version").unwrap_or(tail);
        let tail = tail.trim_start_matches(|c: char| {
            c.is_ascii_whitespace() || matches!(c, ':' | '=' | '"' | '`' | 'v')
        });
        if tail.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return true;
        }
    }
    false
}

/// Independent reference for the rule predicates named by Property 5. It
/// reads the generated entry directly rather than calling the lint module's
/// rule helpers.
fn reference_rule_errors(entry: &FactEntry) -> BTreeSet<&'static str> {
    let mut errors = BTreeSet::new();
    let tag = entry.field("Tag");
    let evidence = entry.field("Evidence").unwrap_or_default();
    let question_ids = reference_question_ids(entry);

    if tag == Some("Confirmed")
        && !(evidence.contains("reproduce") || evidence.contains("Reproduce"))
    {
        errors.insert(RULE_CONFIRMED_NO_REPRO);
    }

    if tag == Some("Unknown")
        && (entry.field("Value") != Some("Unknown") || !entry.fields.contains_key("Notes"))
    {
        errors.insert(RULE_UNKNOWN_VALUE);
    }

    if question_ids
        .iter()
        .any(|id| !matches!(*id, "DQ-01" | "DQ-02" | "DQ-03"))
    {
        errors.insert(RULE_UNKNOWN_QUESTION);
    }

    if let Some(method) = entry.field("Method") {
        if !matches!(
            method,
            "reference" | "static-scan" | "ghidra" | "x64dbg" | "probe"
        ) {
            errors.insert(RULE_BAD_METHOD);
        }

        if method == "probe" {
            let source = entry.field("Source").unwrap_or_default();
            let citation = format!("{evidence}\n{source}");
            if !reference_session_log_citation(&citation)
                || !citation.to_ascii_lowercase().contains("game_build")
                || !reference_nmspy_version(&citation)
            {
                errors.insert(RULE_PROBE_CITATION);
            }
        }
    }

    if tag == Some("Confirmed")
        && question_ids.contains(&"DQ-01")
        && !entry.fields.contains_key("Cross_Check")
    {
        errors.insert(RULE_LAYOUT_CROSS_CHECK);
    }

    errors
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.6, 3.7, 3.9, 3.10, 3.11, 12.7, 12.8**
    ///
    /// For a generated Fact_Entry and catalog, the set of rule errors from the
    /// six predicates equals the set computed by the independent reference
    /// predicates over the same entry.
    #[test]
    fn rule_errors_equal_the_reference_predicates(entry in predicate_entry()) {
        let report = lint(std::slice::from_ref(&entry), &predicate_catalog(), None);
        let actual = report
            .errors
            .iter()
            .map(|finding| finding.rule)
            .collect::<BTreeSet<_>>();
        let expected = reference_rule_errors(&entry);

        prop_assert_eq!(actual, expected, "entry: {:#?}", entry);
        prop_assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }
}
// Feature: diagnosis-probes, Property 6: Exit status and staleness warnings

/// One generated entry for the exit-status and staleness property.
#[derive(Debug, Clone)]
struct StaleEntrySpec {
    tag: String,
    build: String,
    omit_source: bool,
}

fn stale_installed_build() -> impl Strategy<Value = Option<u32>> {
    prop_oneof![
        1 => Just(None),
        3 => (1u32..=999_999).prop_map(Some),
    ]
}

fn stale_tag() -> impl Strategy<Value = String> {
    prop_oneof![
        5 => prop::sample::select(vec!["Confirmed", "Inferred", "Unknown"])
            .prop_map(str::to_owned),
        1 => Just("confirmed".to_owned()),
        1 => Just(String::new()),
    ]
}

fn stale_build(installed: Option<u32>) -> impl Strategy<Value = String> {
    let installed_text = installed.map_or_else(|| "Unknown".to_owned(), |build| build.to_string());
    prop_oneof![
        4 => Just(installed_text),
        4 => (1u32..=999_999).prop_map(|build| build.to_string()),
        1 => Just("Unknown".to_owned()),
    ]
}

fn stale_entry_spec(installed: Option<u32>) -> impl Strategy<Value = StaleEntrySpec> {
    (stale_tag(), stale_build(installed), any::<bool>()).prop_map(|(tag, build, omit_source)| {
        StaleEntrySpec {
            tag,
            build,
            omit_source,
        }
    })
}

fn stale_scenario() -> impl Strategy<Value = (Option<u32>, Vec<StaleEntrySpec>)> {
    stale_installed_build().prop_flat_map(|installed| {
        (
            Just(installed),
            prop::collection::vec(stale_entry_spec(installed), 0..=8),
        )
    })
}

fn stale_entry(index: usize, spec: &StaleEntrySpec) -> FactEntry {
    let mut fields = BTreeMap::new();
    fields.insert("Tag".to_owned(), spec.tag.clone());
    fields.insert("Game_Build".to_owned(), spec.build.clone());
    if !spec.omit_source {
        fields.insert("Source".to_owned(), "generated source".to_owned());
    }
    fields.insert("Date".to_owned(), "2026-12-06".to_owned());
    fields.insert(
        "Value".to_owned(),
        if spec.tag == "Unknown" {
            "Unknown".to_owned()
        } else {
            "observed value".to_owned()
        },
    );
    fields.insert(
        "Evidence".to_owned(),
        "Reproduce: repeat the generated observation".to_owned(),
    );
    fields.insert("Notes".to_owned(), "generated notes".to_owned());
    fields.insert("Question".to_owned(), "DQ-02".to_owned());
    fields.insert("Method".to_owned(), "reference".to_owned());

    FactEntry {
        file: "generated-staleness.md".to_owned(),
        title: format!("Entry {index}"),
        line: index + 1,
        fields,
        history: vec!["2026-12-06 — Inferred: generated.".to_owned()],
    }
}

fn expected_stale_locations(
    entries: &[FactEntry],
    installed: Option<u32>,
) -> BTreeSet<(String, String, usize)> {
    let Some(installed) = installed else {
        return BTreeSet::new();
    };

    entries
        .iter()
        .filter(|entry| {
            entry.field("Tag") == Some("Confirmed")
                && entry
                    .field("Game_Build")
                    .is_some_and(|build| build != installed.to_string())
        })
        .map(|entry| (entry.file.clone(), entry.title.clone(), entry.line))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.12, 3.14, 3.15**
    ///
    /// The exit status is 1 exactly when the lint report has an error, so a
    /// warning-only report exits 0. With an installed build, the
    /// `stale-confirmed` warnings are exactly the Confirmed entries whose
    /// Game_Build differs from it; without one, no warnings are reported.
    #[test]
    fn exit_status_and_staleness_warnings(
        (installed, specs) in stale_scenario(),
    ) {
        let entries = specs
            .iter()
            .enumerate()
            .map(|(index, spec)| stale_entry(index, spec))
            .collect::<Vec<_>>();

        let report = lint(&entries, &catalog(), installed);

        prop_assert_eq!(
            report.exit_code(),
            i32::from(!report.errors.is_empty()),
            "errors: {:?}; warnings: {:?}",
            report.errors,
            report.warnings
        );
        if report.errors.is_empty() {
            prop_assert_eq!(report.exit_code(), 0);
        }

        let actual = report
            .warnings
            .iter()
            .filter(|finding| finding.rule == RULE_STALE_CONFIRMED)
            .map(|finding| {
                (
                    finding.file.clone(),
                    finding.title.clone(),
                    finding.line,
                )
            })
            .collect::<BTreeSet<_>>();
        let expected = expected_stale_locations(&entries, installed);

        prop_assert!(
            report
                .warnings
                .iter()
                .all(|finding| finding.rule == RULE_STALE_CONFIRMED),
            "{:?}",
            report.warnings
        );
        prop_assert_eq!(actual, expected, "entries: {:#?}", entries);

        if installed.is_none() {
            prop_assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        }
    }
}
