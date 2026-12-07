// Feature: diagnosis-probes, Property 2: Fact entry Markdown round trip

use iss_logic::re_notes::{FactEntry, KNOWN_FIELDS, parse_notes, render_notes};
use proptest::prelude::*;
use proptest::strategy::BoxedStrategy;
use std::collections::BTreeMap;

type EntryView<'a> = (&'a str, &'a BTreeMap<String, String>, &'a [String]);

/// The rendered representation preserves these values. `file` and `line` are
/// source metadata, so the renderer intentionally does not round-trip them.
fn entry_view(entry: &FactEntry) -> EntryView<'_> {
    (&entry.title, &entry.fields, &entry.history)
}

/// A nonempty, single-line word without whitespace or control-line prefixes.
fn word() -> impl Strategy<Value = String> {
    "[A-Za-z0-9][A-Za-z0-9_./()+-]{0,15}"
}

/// A nonempty single line suitable for a title, field, or history line.
fn text_line() -> impl Strategy<Value = String> {
    prop::collection::vec(word(), 1..=6).prop_map(|words| words.join(" "))
}

/// A continuation line. Indentation keeps it inside the current field instead
/// of letting it become a field, `History:` marker, or heading at column zero.
fn indented_line() -> impl Strategy<Value = String> {
    text_line().prop_map(|line| format!("  {line}"))
}

fn multiline_text() -> impl Strategy<Value = String> {
    (text_line(), prop::collection::vec(indented_line(), 1..=3))
        .prop_map(|(first, continuations)| format!("{first}\n{}", continuations.join("\n")))
}

fn table_row() -> impl Strategy<Value = String> {
    (word(), any::<u8>()).prop_map(|(name, offset)| format!("  | `{name}` | `0x{offset:02X}` |"))
}

/// A Value-shaped text block with an indented Markdown table. The final line
/// is never blank, so rendering and parsing preserve the complete value.
fn table_text() -> impl Strategy<Value = String> {
    (text_line(), prop::collection::vec(table_row(), 1..=4)).prop_map(|(introduction, rows)| {
        format!(
            "{introduction}\n\n  | Field | Offset |\n  |---|---:|\n{}",
            rows.join("\n")
        )
    })
}

/// Parser-safe field text: every line after the first is indented or blank.
fn rich_text() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => text_line(),
        2 => multiline_text(),
        3 => table_text(),
    ]
}

fn valid_date() -> impl Strategy<Value = String> {
    // Day 28 or earlier is valid in every month, including February.
    (2020u16..=2030, 1u8..=12, 1u8..=28)
        .prop_map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
}

fn question_ids() -> impl Strategy<Value = String> {
    prop::collection::btree_set(0u8..=99, 1..=3).prop_map(|ids| {
        ids.into_iter()
            .map(|id| format!("DQ-{id:02}"))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// Values that satisfy the field-specific forms while remaining safe for the
/// line-oriented parser. Free-text fields include multiline values and tables.
fn field_value(name: &str) -> BoxedStrategy<String> {
    match name {
        "Tag" => prop::sample::select(vec!["Confirmed", "Inferred", "Unknown"])
            .prop_map(str::to_owned)
            .boxed(),
        "Game_Build" => prop_oneof![
            3 => (1u32..=999_999).prop_map(|build| build.to_string()),
            1 => Just("Unknown".to_owned()),
        ]
        .boxed(),
        "Date" => valid_date().boxed(),
        "Question" => question_ids().boxed(),
        "Method" => prop::sample::select(vec![
            "reference",
            "static-scan",
            "ghidra",
            "x64dbg",
            "probe",
        ])
        .prop_map(str::to_owned)
        .boxed(),
        _ => rich_text().boxed(),
    }
}

fn non_value_field() -> impl Strategy<Value = (String, String)> {
    prop::sample::select(KNOWN_FIELDS.to_vec())
        .prop_filter("Value is generated separately", |name| *name != "Value")
        .prop_flat_map(|name| field_value(name).prop_map(move |value| (name.to_owned(), value)))
}

/// An arbitrary subset of the known fields, always including a Value field so
/// every case exercises the renderer's multi-line field handling.
fn fields() -> impl Strategy<Value = BTreeMap<String, String>> {
    (
        prop::collection::vec(non_value_field(), 0..=10),
        field_value("Value"),
    )
        .prop_map(|(entries, value)| {
            let mut fields: BTreeMap<String, String> = entries.into_iter().collect();
            fields.insert("Value".to_owned(), value);
            fields
        })
}

fn history() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(text_line(), 0..=4)
}

fn fact_entry() -> impl Strategy<Value = FactEntry> {
    (text_line(), fields(), history()).prop_map(|(title, fields, history)| FactEntry {
        file: "generated.md".to_owned(),
        title,
        line: 1,
        fields,
        history,
    })
}

fn fact_entries() -> impl Strategy<Value = Vec<FactEntry>> {
    prop::collection::vec(fact_entry(), 1..=8)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.1**
    ///
    /// Rendering generated fact entries in the conventions format and parsing
    /// the result preserves every title, field name, field value, and history
    /// line, including indented multiline Values and Markdown tables.
    #[test]
    fn fact_entries_markdown_round_trip(entries in fact_entries()) {
        let rendered = render_notes(&entries);
        let parsed = parse_notes("generated.md", &rendered);

        let expected: Vec<EntryView<'_>> = entries.iter().map(entry_view).collect();
        let actual: Vec<EntryView<'_>> = parsed.iter().map(entry_view).collect();
        prop_assert_eq!(actual, expected);
    }
}
