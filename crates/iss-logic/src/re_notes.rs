//! Parser and renderer for the line-oriented RE notes entry format.
//!
//! The format is defined by `docs/re-notes/conventions.md`: each `###` heading
//! starts a fact, known `- Field: value` lines at column zero hold its fields,
//! and a trailing `History:` list records confidence changes. The parser is
//! deliberately line-based; it is not a general Markdown parser.

use crate::question_catalog::{ConfidenceTag, Method, QuestionCatalog, Topic};
use std::collections::BTreeMap;

/// Field names recognised at column zero by [`parse_notes`]..
pub const KNOWN_FIELDS: [&str; 10] = [
    "Tag",
    "Game_Build",
    "Source",
    "Date",
    "Value",
    "Evidence",
    "Notes",
    "Question",
    "Method",
    "Cross_Check",
];

/// RE notes files that do not contain fact entries.
pub const EXCLUDED_FILES: [&str; 3] = [
    "conventions.md",
    "diagnosis-questions.md",
    "diagnosis-summary.md",
];

/// One parsed fact entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactEntry {
    /// Path or name of the file the entry was parsed from.
    pub file: String,
    /// Text of the `###` heading, without the heading marker.
    pub title: String,
    /// One-based line number of the `###` heading in `file`.
    pub line: usize,
    /// Known fields, keyed by field name.
    pub fields: BTreeMap<String, String>,
    /// History lines in source order, without their leading `- ` marker.
    pub history: Vec<String>,
}

impl FactEntry {
    /// Returns the value of `name`, if the entry has that field.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }
}

#[derive(Debug)]
struct PendingField {
    name: String,
    lines: Vec<String>,
}

#[derive(Debug)]
struct EntryBuilder {
    file: String,
    title: String,
    line: usize,
    fields: BTreeMap<String, String>,
    history: Vec<String>,
    current_field: Option<PendingField>,
    in_history: bool,
}

impl EntryBuilder {
    fn new(file: &str, title: String, line: usize) -> Self {
        Self {
            file: file.to_owned(),
            title,
            line,
            fields: BTreeMap::new(),
            history: Vec::new(),
            current_field: None,
            in_history: false,
        }
    }

    fn finish_field(&mut self) {
        let Some(mut pending) = self.current_field.take() else {
            return;
        };

        // Blank lines separate fields in the notes format. Keep blank lines
        // inside a value, but do not let a separator become trailing content.
        while pending
            .lines
            .last()
            .is_some_and(|line| line.trim().is_empty())
        {
            pending.lines.pop();
        }

        self.fields.insert(pending.name, pending.lines.join("\n"));
    }

    fn start_field(&mut self, name: &str, value: &str) {
        self.finish_field();
        self.current_field = Some(PendingField {
            name: name.to_owned(),
            lines: vec![value.to_owned()],
        });
    }

    fn append_to_field(&mut self, line: &str) {
        if let Some(field) = self.current_field.as_mut() {
            field.lines.push(line.to_owned());
        }
    }

    fn start_history(&mut self) {
        self.finish_field();
        self.in_history = true;
    }

    fn push_history_line(&mut self, line: &str) {
        if let Some(text) = line.strip_prefix("- ") {
            self.history.push(text.to_owned());
        } else if !line.trim().is_empty() {
            // The format defines one bullet per history line. Preserve an
            // indented or wrapped continuation rather than dropping it.
            if let Some(last) = self.history.last_mut() {
                last.push('\n');
                last.push_str(line);
            }
        }
    }

    fn finish(mut self) -> FactEntry {
        self.finish_field();
        FactEntry {
            file: self.file,
            title: self.title,
            line: self.line,
            fields: self.fields,
            history: self.history,
        }
    }
}

/// Parses all `###` fact entries in `text`.
///
/// Entries are recognised only outside fenced code blocks. A level-two or
/// level-three heading ends the current entry; a level-three heading also
/// starts the next one. Known fields must begin at column zero. Continuation
/// lines, indented lines, and unknown `- Name:` bullets are kept as text of
/// the current field.
#[must_use]
pub fn parse_notes(file: &str, text: &str) -> Vec<FactEntry> {
    let mut entries = Vec::new();
    let mut current: Option<EntryBuilder> = None;
    let mut fence: Option<(u8, usize)> = None;

    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_number = index + 1;

        // While inside fenced code, lines are content only. A closing fence
        // is appended to the current field too, then normal parsing resumes.
        if let Some((fence_char, fence_len)) = fence {
            if let Some(entry) = current.as_mut() {
                entry.append_to_field(line);
            }
            if is_closing_fence(line, fence_char, fence_len) {
                fence = None;
            }
            continue;
        }

        if let Some(opening) = opening_fence(line) {
            fence = Some(opening);
            if let Some(entry) = current.as_mut() {
                entry.append_to_field(line);
            }
            continue;
        }

        let level = heading_level(line);
        if matches!(level, Some(2 | 3))
            && let Some(entry) = current.take()
        {
            entries.push(entry.finish());
        }

        if let Some(title) = line.strip_prefix("### ") {
            current = Some(EntryBuilder::new(
                file,
                title.trim().to_owned(),
                line_number,
            ));
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };

        if entry.in_history {
            entry.push_history_line(line);
            continue;
        }

        if is_history_marker(line) {
            entry.start_history();
            continue;
        }

        if let Some((name, value)) = known_field(line) {
            entry.start_field(name, value);
            continue;
        }

        // This includes indented lines, blank separator lines, and unknown
        // `- Name:` bullets at column zero.
        entry.append_to_field(line);
    }

    if let Some(entry) = current.take() {
        entries.push(entry.finish());
    }

    entries
}

/// Returns whether `path` is a Markdown fact-notes file to lint.
///
/// The three non-entry files named by the design are excluded by basename, so
/// both `conventions.md` and `docs/re-notes/conventions.md` are rejected.
#[must_use]
pub fn is_notes_file(path: &str) -> bool {
    let basename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if EXCLUDED_FILES.contains(&basename) {
        return false;
    }
    basename
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("md"))
}

/// Rule id for a missing required field or an empty history.
pub const RULE_MISSING_FIELD: &str = "missing-field";
/// Rule id for a `Tag` outside the allowed set.
pub const RULE_BAD_TAG: &str = "bad-tag";
/// Rule id for a malformed `Date`.
pub const RULE_BAD_DATE: &str = "bad-date";
/// Rule id for a malformed `Game_Build`.
pub const RULE_BAD_BUILD: &str = "bad-build";
/// Rule id for a Confirmed entry without reproduction steps.
pub const RULE_CONFIRMED_NO_REPRO: &str = "confirmed-no-repro";
/// Rule id for an Unknown entry with a value or without notes.
pub const RULE_UNKNOWN_VALUE: &str = "unknown-value";
/// Rule id for a `Question` id absent from the catalog.
pub const RULE_UNKNOWN_QUESTION: &str = "unknown-question";
/// Rule id for a `Method` outside the allowed set.
pub const RULE_BAD_METHOD: &str = "bad-method";
/// Rule id for a probe entry without a complete session citation.
pub const RULE_PROBE_CITATION: &str = "probe-citation";
/// Rule id for a Confirmed layout entry without a `Cross_Check`.
pub const RULE_LAYOUT_CROSS_CHECK: &str = "layout-cross-check";
/// Rule id for the warning on a Confirmed entry from another build.
pub const RULE_STALE_CONFIRMED: &str = "stale-confirmed";

/// The required fields checked by [`RULE_MISSING_FIELD`].
const REQUIRED_FIELDS: [&str; 4] = ["Tag", "Game_Build", "Source", "Date"];

/// One lint error or warning, located by file, entry title, and line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintFinding {
    /// Path or name of the file the entry came from.
    pub file: String,
    /// Text of the entry's `###` heading.
    pub title: String,
    /// One-based line number of the entry in `file`.
    pub line: usize,
    /// The rule that produced this finding, such as `missing-field`.
    pub rule: &'static str,
    /// Human-readable message naming the file, entry, rule, and detail.
    pub message: String,
}

impl LintFinding {
    fn new(entry: &FactEntry, rule: &'static str, detail: &str) -> Self {
        let message = format!(
            "{}:{}: {}: {}: {}",
            entry.file, entry.line, entry.title, rule, detail
        );
        Self {
            file: entry.file.clone(),
            title: entry.title.clone(),
            line: entry.line,
            rule,
            message,
        }
    }
}

/// The errors and warnings produced by [`lint`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LintReport {
    /// Errors: each one must be fixed before the notes are committed.
    pub errors: Vec<LintFinding>,
    /// Warnings: informational only; they do not change the exit status.
    pub warnings: Vec<LintFinding>,
}

impl LintReport {
    /// Returns the process exit status: 1 when any error exists, else 0.
    ///
    /// Warnings never fail the linter, matching Requirement 3.15.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        i32::from(!self.errors.is_empty())
    }

    /// Returns true when no error was found.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Checks every entry against the RE notes conventions and the question catalog.
///
/// Errors cover missing required fields, invalid tags, dates and builds,
/// missing reproduction steps, malformed Unknown entries, unknown question
/// ids and methods, incomplete probe citations, and Confirmed layout entries
/// without a `Cross_Check`. `stale-confirmed` is a warning: a Confirmed entry
/// whose `Game_Build` differs from `installed_build`. Staleness is skipped when
/// `installed_build` is `None`, as on CI without a `Local_Config`.
#[must_use]
pub fn lint(
    entries: &[FactEntry],
    catalog: &QuestionCatalog,
    installed_build: Option<u32>,
) -> LintReport {
    let mut report = LintReport::default();

    for entry in entries {
        let tag_text = entry.field("Tag");
        let tag = tag_text.and_then(ConfidenceTag::parse);
        let question_ids = entry
            .field("Question")
            .map_or_else(Vec::new, parse_question_ids);

        check_required_fields(entry, &mut report);
        check_tag(entry, tag_text, tag, &mut report);
        check_date(entry, &mut report);
        check_build(entry, &mut report);
        check_method(entry, &mut report);
        check_questions(entry, catalog, &question_ids, &mut report);

        match tag {
            Some(ConfidenceTag::Confirmed) => {
                check_confirmed(entry, catalog, &question_ids, installed_build, &mut report);
            }
            Some(ConfidenceTag::Unknown) => check_unknown(entry, &mut report),
            Some(ConfidenceTag::Inferred) | None => {}
        }
    }

    report
}

fn check_required_fields(entry: &FactEntry, report: &mut LintReport) {
    for field in REQUIRED_FIELDS {
        if !entry.fields.contains_key(field) {
            report.errors.push(LintFinding::new(
                entry,
                RULE_MISSING_FIELD,
                &format!("missing required field `{field}`"),
            ));
        }
    }
    if entry.history.is_empty() {
        report.errors.push(LintFinding::new(
            entry,
            RULE_MISSING_FIELD,
            "missing required field `History` (the History section has no line)",
        ));
    }
}

fn check_tag(
    entry: &FactEntry,
    tag_text: Option<&str>,
    tag: Option<ConfidenceTag>,
    report: &mut LintReport,
) {
    if let Some(value) = tag_text
        && tag.is_none()
    {
        report.errors.push(LintFinding::new(
            entry,
            RULE_BAD_TAG,
            &format!("invalid Tag `{value}`; expected Confirmed, Inferred, or Unknown"),
        ));
    }
}

fn check_date(entry: &FactEntry, report: &mut LintReport) {
    if let Some(value) = entry.field("Date")
        && !is_valid_date(value)
    {
        report.errors.push(LintFinding::new(
            entry,
            RULE_BAD_DATE,
            &format!("invalid Date `{value}`; expected a Gregorian YYYY-MM-DD date"),
        ));
    }
}

fn check_build(entry: &FactEntry, report: &mut LintReport) {
    if let Some(value) = entry.field("Game_Build")
        && !is_valid_build(value)
    {
        report.errors.push(LintFinding::new(
            entry,
            RULE_BAD_BUILD,
            &format!("invalid Game_Build `{value}`; expected a decimal build number or `Unknown`"),
        ));
    }
}

fn check_method(entry: &FactEntry, report: &mut LintReport) {
    let Some(method_text) = entry.field("Method") else {
        return;
    };

    let method = Method::parse(method_text);
    if method.is_none() {
        report.errors.push(LintFinding::new(
            entry,
            RULE_BAD_METHOD,
            &format!(
                "invalid Method `{method_text}`; expected reference, static-scan, ghidra, x64dbg, or probe"
            ),
        ));
    }

    if method == Some(Method::Probe) {
        let missing = missing_probe_citation_parts(entry);
        if !missing.is_empty() {
            report.errors.push(LintFinding::new(
                entry,
                RULE_PROBE_CITATION,
                &format!(
                    "Method `probe` requires a Session_Log path \
                     (`probes/output/…/session.jsonl`), a Game_Build, and an \
                     nmspy version in Evidence or Source; missing: {}",
                    missing.join(", ")
                ),
            ));
        }
    }
}

fn check_questions(
    entry: &FactEntry,
    catalog: &QuestionCatalog,
    question_ids: &[String],
    report: &mut LintReport,
) {
    for id in question_ids {
        if catalog.get(id).is_none() {
            report.errors.push(LintFinding::new(
                entry,
                RULE_UNKNOWN_QUESTION,
                &format!("Question `{id}` is not in the Question_Catalog"),
            ));
        }
    }
}

fn check_confirmed(
    entry: &FactEntry,
    catalog: &QuestionCatalog,
    question_ids: &[String],
    installed_build: Option<u32>,
    report: &mut LintReport,
) {
    if !has_reproduction_marker(entry.field("Evidence")) {
        report.errors.push(LintFinding::new(
            entry,
            RULE_CONFIRMED_NO_REPRO,
            "Confirmed entry lacks reproduction steps in Evidence \
             (expected a `reproduce`/`Reproduce` marker)",
        ));
    }

    let layout_ids = layout_question_ids(catalog, question_ids);
    if !layout_ids.is_empty() && !entry.fields.contains_key("Cross_Check") {
        report.errors.push(LintFinding::new(
            entry,
            RULE_LAYOUT_CROSS_CHECK,
            &format!(
                "Confirmed layout entry ({}) must be tagged Inferred until a \
                 `Cross_Check` is added",
                layout_ids.join(", ")
            ),
        ));
    }

    if let (Some(build), Some(installed)) = (entry.field("Game_Build"), installed_build)
        && build != installed.to_string()
    {
        report.warnings.push(LintFinding::new(
            entry,
            RULE_STALE_CONFIRMED,
            &format!(
                "Confirmed Game_Build `{build}` differs from installed build \
                 `{installed}`; re-verify or downgrade"
            ),
        ));
    }
}

fn check_unknown(entry: &FactEntry, report: &mut LintReport) {
    let value = entry.field("Value");
    let mut problems = Vec::new();
    if value != Some("Unknown") {
        problems.push(format!(
            "Value is `{}`, not `Unknown`",
            value.unwrap_or("<absent>")
        ));
    }
    if !entry.fields.contains_key("Notes") {
        problems.push("Notes field is absent".to_owned());
    }
    if !problems.is_empty() {
        report.errors.push(LintFinding::new(
            entry,
            RULE_UNKNOWN_VALUE,
            &format!(
                "Unknown entry must have Value `Unknown` and a Notes field ({})",
                problems.join("; ")
            ),
        ));
    }
}

/// Returns the ids in `question_ids` whose catalog topic is `layout`.
fn layout_question_ids<'a>(catalog: &QuestionCatalog, question_ids: &'a [String]) -> Vec<&'a str> {
    question_ids
        .iter()
        .map(String::as_str)
        .filter(|id| {
            catalog
                .get(id)
                .is_some_and(|row| row.topic == Topic::Layout)
        })
        .collect()
}
pub(crate) fn parse_question_ids(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Returns true when `value` is a four-digit year, two-digit month, and
/// two-digit day naming a real Gregorian date.
///
/// This is intentionally independent of any date crate. The year `0000` is
/// treated as a leap year (divisible by 400), matching the proleptic
/// Gregorian calendar used by ISO 8601.
fn is_valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if index == 4 || index == 7 {
            continue;
        }
        if !byte.is_ascii_digit() {
            return false;
        }
    }

    let year = decimal_value(&bytes[0..4]);
    let month = decimal_value(&bytes[5..7]);
    let day = decimal_value(&bytes[8..10]);
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    day <= days_in_month(year, month)
}

fn decimal_value(digits: &[u8]) -> u32 {
    digits
        .iter()
        .fold(0, |value, digit| value * 10 + u32::from(digit - b'0'))
}

fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Returns true for `Unknown` or a non-empty run of ASCII digits.
fn is_valid_build(value: &str) -> bool {
    value == "Unknown" || (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
}

fn has_reproduction_marker(evidence: Option<&str>) -> bool {
    evidence.is_some_and(|text| text.contains("reproduce") || text.contains("Reproduce"))
}

/// Returns the citation parts absent from a `Method: probe` entry.
fn missing_probe_citation_parts(entry: &FactEntry) -> Vec<&'static str> {
    let evidence = entry.field("Evidence").unwrap_or_default();
    let source = entry.field("Source").unwrap_or_default();
    let text = format!("{evidence}\n{source}");

    let mut missing = Vec::new();
    if !has_session_log_path(&text) {
        missing.push("Session_Log path");
    }
    if !text.to_ascii_lowercase().contains("game_build") {
        missing.push("Game_Build");
    }
    if !has_nmspy_version(&text) {
        missing.push("nmspy version");
    }
    missing
}

/// Matches the conventions' `probes/output/…/session.jsonl` citation shape.
fn has_session_log_path(text: &str) -> bool {
    let Some(start) = text.find("probes/output/") else {
        return false;
    };
    text[start + "probes/output/".len()..].contains("/session.jsonl")
}

/// Looks for `nmspy` followed directly by a version number.
///
/// Accepts the spellings used in session citations, such as `nmspy 187080.0`,
/// `nmspy: 187080.0`, `nmspy version 187080.0`, and the session header form
/// `"nmspy": "187080.0"`. A digit elsewhere in the sentence does not count:
/// `nmspy, marker 3` is not a version citation.
fn has_nmspy_version(text: &str) -> bool {
    const SEPARATORS: [char; 6] = [' ', '\t', ':', '=', '"', '`'];

    text.match_indices("nmspy").any(|(index, _)| {
        let rest = &text[index + "nmspy".len()..];
        let rest =
            rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || SEPARATORS.contains(&c));
        let rest = rest.strip_prefix("version").unwrap_or(rest);
        let rest = rest.trim_start_matches(|c: char| {
            c.is_ascii_whitespace() || SEPARATORS.contains(&c) || c == 'v'
        });
        rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
    })
}

/// Renders one entry in the conventions format.
#[must_use]
pub fn render_entry(entry: &FactEntry) -> String {
    let mut out = String::new();
    out.push_str("### ");
    out.push_str(&entry.title);
    out.push_str("\n\n");

    let mut written = Vec::new();
    for name in KNOWN_FIELDS {
        if let Some(value) = entry.fields.get(name) {
            write_field(&mut out, name, value);
            written.push(name);
        }
    }

    // Only known fields are produced by the parser. Rendering unknown keys
    // as plain bullets would make them part of the previous field, so this
    // path is intentionally limited to keeping arbitrary map values visible
    // for callers that build an entry by hand.
    for (name, value) in &entry.fields {
        if !written.contains(&name.as_str()) {
            write_field(&mut out, name, value);
        }
    }

    if !entry.history.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
        out.push_str("History:\n");
        for line in &entry.history {
            out.push_str("- ");
            out.push_str(line);
            out.push('\n');
        }
    }

    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Renders entries as a Markdown notes document.
#[must_use]
pub fn render_notes(entries: &[FactEntry]) -> String {
    let mut out = String::new();
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&render_entry(entry));
    }
    out
}

fn write_field(out: &mut String, name: &str, value: &str) {
    out.push_str("- ");
    out.push_str(name);
    out.push(':');
    if !value.is_empty() {
        out.push(' ');
        out.push_str(value);
    }
    out.push('\n');
}

fn known_field(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("- ")?;
    let (name, value) = rest.split_once(':')?;
    if !KNOWN_FIELDS.contains(&name) {
        return None;
    }
    Some((name, value.strip_prefix(' ').unwrap_or(value)))
}

fn is_history_marker(line: &str) -> bool {
    line == "History:" || line.starts_with("History: ")
}

/// Returns the Markdown heading level for exact level-two or level-three
/// headings. A run of four or more `#` characters is a different level.
fn heading_level(line: &str) -> Option<u8> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if hashes != 2 && hashes != 3 {
        return None;
    }
    let rest = &line[hashes..];
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        match hashes {
            2 => Some(2),
            3 => Some(3),
            _ => None,
        }
    } else {
        None
    }
}

/// Returns the fence character and length when `line` opens a fenced block.
fn opening_fence(line: &str) -> Option<(u8, usize)> {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() && start < 3 && bytes[start] == b' ' {
        start += 1;
    }

    let marker = *bytes.get(start)?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = bytes[start..]
        .iter()
        .take_while(|byte| **byte == marker)
        .count();
    (len >= 3).then_some((marker, len))
}

fn is_closing_fence(line: &str, marker: u8, opening_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() && start < 3 && bytes[start] == b' ' {
        start += 1;
    }
    if bytes.get(start) != Some(&marker) {
        return false;
    }

    let len = bytes[start..]
        .iter()
        .take_while(|byte| **byte == marker)
        .count();
    len >= opening_len && line[start + len..].trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::{is_notes_file, parse_notes, render_entry, render_notes};
    use std::collections::BTreeMap;

    fn field(entry: &super::FactEntry, name: &str) -> String {
        entry.field(name).unwrap_or_default().to_owned()
    }

    #[test]
    fn entries_end_at_level_two_or_three_headings() {
        let text = "# Notes\n\n### First entry\n- Tag: Inferred\n\n### Second entry\n- Tag: Unknown\ncontinued\n## Next section\n### Third entry\n- Tag: Confirmed\n";
        let entries = parse_notes("notes.md", text);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].file, "notes.md");
        assert_eq!(entries[0].title, "First entry");
        assert_eq!(entries[0].line, 3);
        assert_eq!(field(&entries[0], "Tag"), "Inferred");
        assert_eq!(entries[1].title, "Second entry");
        assert_eq!(entries[1].line, 6);
        assert_eq!(field(&entries[1], "Tag"), "Unknown\ncontinued");
        assert_eq!(entries[2].title, "Third entry");
        assert_eq!(entries[2].line, 10);
    }

    #[test]
    fn level_one_and_level_four_headings_do_not_end_an_entry() {
        let text = "### Entry\n- Value: before\n# not a boundary\n#### not a boundary either\n- Notes: after\n";
        let entries = parse_notes("notes.md", text);

        assert_eq!(entries.len(), 1);
        assert_eq!(
            field(&entries[0], "Value"),
            "before\n# not a boundary\n#### not a boundary either"
        );
        assert_eq!(field(&entries[0], "Notes"), "after");
    }

    #[test]
    fn fenced_code_is_skipped_outside_entries_and_kept_inside_a_field() {
        let text = "```markdown\n### Not an entry\n- Tag: Confirmed\n```\n### Real entry\n- Value: before\n  ```text\n  ### Still not a heading\n  - Tag: Unknown\n  History:\n  ```\n  after\n- History:\n  - this is still Value, not a history line\n### Second real entry\n- Tag: Inferred\n";
        let entries = parse_notes("notes.md", text);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].title, "Real entry");
        assert_eq!(
            field(&entries[0], "Value"),
            "before\n  ```text\n  ### Still not a heading\n  - Tag: Unknown\n  History:\n  ```\n  after\n- History:\n  - this is still Value, not a history line"
        );
        assert_eq!(entries[0].history, Vec::<String>::new());
        assert_eq!(entries[1].title, "Second real entry");
    }

    #[test]
    fn tilde_fences_also_hide_entry_headings() {
        let text = "~~~\n### Hidden\n~~~\n### Visible\n- Tag: Inferred\n";
        let entries = parse_notes("notes.md", text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Visible");
    }

    #[test]
    fn multi_line_values_keep_blank_lines_tables_and_prose() {
        let text = "### Layout\n- Tag: Inferred\n- Value:\n\n  | Field | Offset |\n  |---|---:|\n  | `mWidth` | `0x80` |\n\n  The stride follows the table.\n- Evidence: source declaration\n";
        let entries = parse_notes("notes.md", text);

        assert_eq!(entries.len(), 1);
        assert_eq!(
            field(&entries[0], "Value"),
            "\n\n  | Field | Offset |\n  |---|---:|\n  | `mWidth` | `0x80` |\n\n  The stride follows the table."
        );
        assert_eq!(field(&entries[0], "Evidence"), "source declaration");
    }

    #[test]
    fn history_lines_are_collected_in_order() {
        let text = "### Entry\n- Tag: Unknown\n- Value: Unknown\n- Notes: gap\n\nHistory:\n- 2026-12-01 — Unknown: recorded.\n- 2026-12-02 — Inferred: source added.\n- Tag: this is a history line after History:\n";
        let entries = parse_notes("notes.md", text);

        assert_eq!(
            entries[0].history,
            vec![
                "2026-12-01 — Unknown: recorded.",
                "2026-12-02 — Inferred: source added.",
                "Tag: this is a history line after History:",
            ]
        );
        assert_eq!(field(&entries[0], "Notes"), "gap");
    }

    #[test]
    fn missing_or_empty_history_is_an_empty_list() {
        let no_history = parse_notes("notes.md", "### Entry\n- Tag: Inferred\n");
        let empty_history = parse_notes("notes.md", "### Entry\n- Tag: Inferred\nHistory:\n");
        assert_eq!(no_history[0].history, Vec::<String>::new());
        assert_eq!(empty_history[0].history, Vec::<String>::new());
    }

    #[test]
    fn unknown_bullets_stay_in_the_previous_field() {
        let text = "### Entry\n- Value: first line\n- Custom_Field: kept as text\n  with its continuation\n- Unknown_Note: also kept\n- Notes: actual notes field\n";
        let entries = parse_notes("notes.md", text);

        assert_eq!(
            field(&entries[0], "Value"),
            "first line\n- Custom_Field: kept as text\n  with its continuation\n- Unknown_Note: also kept"
        );
        assert_eq!(field(&entries[0], "Notes"), "actual notes field");
        assert!(!entries[0].fields.contains_key("Custom_Field"));
        assert!(!entries[0].fields.contains_key("Unknown_Note"));
    }

    #[test]
    fn file_selector_excludes_the_three_non_entry_files() {
        assert!(!is_notes_file("conventions.md"));
        assert!(!is_notes_file("docs/re-notes/conventions.md"));
        assert!(!is_notes_file("docs\\re-notes\\diagnosis-questions.md"));
        assert!(!is_notes_file("diagnosis-summary.md"));

        assert!(is_notes_file("inferred-baseline.md"));
        assert!(is_notes_file("docs/re-notes/inventory-layout.md"));
        assert!(!is_notes_file("docs/re-notes/data/signatures.toml"));
    }

    #[test]
    fn renderer_round_trips_entries() {
        let mut first_fields = BTreeMap::new();
        first_fields.insert("Tag".to_owned(), "Inferred".to_owned());
        first_fields.insert("Game_Build".to_owned(), "187408".to_owned());
        first_fields.insert("Source".to_owned(), "reference/example @ abc".to_owned());
        first_fields.insert("Date".to_owned(), "2026-12-06".to_owned());
        first_fields.insert(
            "Value".to_owned(),
            "first line\n\n  | Field | Offset |\n  |---|---:|\n  | `mWidth` | `0x80` |".to_owned(),
        );
        first_fields.insert("Question".to_owned(), "DQ-01, DQ-02".to_owned());
        let first = super::FactEntry {
            file: "ignored-by-renderer.md".to_owned(),
            title: "A multi-line fact".to_owned(),
            line: 99,
            fields: first_fields,
            history: vec![
                "2026-12-06 — Inferred: seeded.".to_owned(),
                "2026-12-07 — Inferred: re-checked.".to_owned(),
            ],
        };

        let mut second_fields = BTreeMap::new();
        second_fields.insert("Tag".to_owned(), "Unknown".to_owned());
        second_fields.insert("Game_Build".to_owned(), "Unknown".to_owned());
        second_fields.insert("Source".to_owned(), "No source".to_owned());
        second_fields.insert("Date".to_owned(), "2026-12-06".to_owned());
        second_fields.insert("Value".to_owned(), "Unknown".to_owned());
        second_fields.insert("Notes".to_owned(), "Still unresolved.".to_owned());
        let second = super::FactEntry {
            file: "ignored-by-renderer.md".to_owned(),
            title: "An unknown fact".to_owned(),
            line: 1,
            fields: second_fields,
            history: vec!["2026-12-06 — Unknown: gap recorded.".to_owned()],
        };

        let rendered = render_notes(&[first.clone(), second.clone()]);
        let parsed = parse_notes("reparsed.md", &rendered);

        assert_eq!(parsed.len(), 2);
        for (actual, expected) in parsed.iter().zip([&first, &second]) {
            assert_eq!(actual.title, expected.title);
            assert_eq!(actual.fields, expected.fields);
            assert_eq!(actual.history, expected.history);
        }

        assert!(render_entry(&first).starts_with("### A multi-line fact\n\n- Tag: Inferred\n"));
    }

    #[test]
    fn real_inferred_baseline_parses_without_losing_entries_or_fields() {
        let text = include_str!("../../../docs/re-notes/inferred-baseline.md");
        let entries = parse_notes("docs/re-notes/inferred-baseline.md", text);

        assert_eq!(entries.len(), 20);
        for entry in &entries {
            assert!(!entry.title.is_empty(), "line {}", entry.line);
            assert_eq!(entry.file, "docs/re-notes/inferred-baseline.md");
            for required in ["Tag", "Game_Build", "Source", "Date", "Value", "Evidence"] {
                assert!(
                    entry.fields.contains_key(required),
                    "{:?} at line {} lacks {required}",
                    entry.title,
                    entry.line
                );
            }
            assert!(
                !entry.history.is_empty(),
                "{:?} at line {} has no history",
                entry.title,
                entry.line
            );
        }

        let layout = entries
            .iter()
            .find(|entry| entry.title == "cGcPlayerState inventory arrays and their strides")
            .expect("baseline layout entry is present");
        let value = layout.field("Value").expect("layout value is present");
        assert!(value.contains("| `mInventories` | `0x910` | `0x21` (33) |"));
        assert!(value.contains("The stride between adjacent array") || value.contains("stride"));
    }
}
#[cfg(test)]
mod lint_tests {
    use super::*;
    use crate::question_catalog::{QuestionCatalog, parse_catalog};

    const FILE: &str = "docs/re-notes/test.md";
    const TITLE: &str = "A test fact";

    fn catalog() -> QuestionCatalog {
        parse_catalog(
            "| ID | Topic | Question | Needed by | Method |\n\
             |----|-------|----------|-----------|--------|\n\
             | DQ-01 | layout | Where is mInventories? | search-and-grid:Confirmed | static-scan, probe |\n\
             | DQ-02 | reach | Which containers are reachable? | search-and-grid:Inferred | reference, probe |\n",
        )
        .expect("valid test catalog")
    }

    fn entry(fields: &[(&str, &str)], history: &[&str]) -> FactEntry {
        let mut map = BTreeMap::new();
        for (name, value) in fields {
            map.insert((*name).to_owned(), (*value).to_owned());
        }
        FactEntry {
            file: FILE.to_owned(),
            title: TITLE.to_owned(),
            line: 7,
            fields: map,
            history: history.iter().map(|line| (*line).to_owned()).collect(),
        }
    }

    /// An entry that satisfies every rule, with no layout or probe traps.
    fn clean_entry() -> FactEntry {
        entry(
            &[
                ("Tag", "Inferred"),
                ("Game_Build", "187408"),
                ("Source", "reference/NMS.rs/example.rs @ abc123"),
                ("Date", "2026-12-06"),
                ("Value", "some value"),
                ("Evidence", "the pinned source declares this value"),
                ("Notes", "no caveats"),
                ("Question", "DQ-02"),
                ("Method", "reference"),
            ],
            &["2026-12-06 — Inferred: seeded."],
        )
    }

    /// A Confirmed entry for a non-layout question.
    fn confirmed_entry() -> FactEntry {
        entry(
            &[
                ("Tag", "Confirmed"),
                ("Game_Build", "187408"),
                ("Source", "Ghidra headless analysis of Binaries\\NMS.exe"),
                ("Date", "2026-12-06"),
                ("Value", "0x910"),
                (
                    "Evidence",
                    "instruction at RVA 0x1234; reproduce with analyzeHeadless",
                ),
                ("Notes", "verified on the installed build"),
                ("Question", "DQ-02"),
                ("Method", "ghidra"),
                ("Cross_Check", "the game UI shows the same value"),
            ],
            &["2026-12-06 — Confirmed: reproduced on 187408."],
        )
    }

    fn unknown_entry() -> FactEntry {
        entry(
            &[
                ("Tag", "Unknown"),
                ("Game_Build", "Unknown"),
                ("Source", "no source found"),
                ("Date", "2026-12-06"),
                ("Value", "Unknown"),
                ("Notes", "searched the pinned NMS.rs tree; try a probe next"),
                ("Question", "DQ-02"),
                ("Method", "reference"),
            ],
            &["2026-12-06 — Unknown: gap recorded."],
        )
    }

    fn probe_entry() -> FactEntry {
        entry(
            &[
                ("Tag", "Inferred"),
                ("Game_Build", "187408"),
                (
                    "Source",
                    "probes/output/20261206T150000Z-3fa2/session.jsonl",
                ),
                ("Date", "2026-12-06"),
                ("Value", "miCapacity = 48"),
                ("Evidence", "Game_Build 187408, nmspy 187080.0, marker 3"),
                ("Question", "DQ-02"),
                ("Method", "probe"),
            ],
            &["2026-12-06 — Inferred: probe observation under mismatch."],
        )
    }

    fn errors_for(entry: &FactEntry, installed_build: Option<u32>) -> LintReport {
        lint(std::slice::from_ref(entry), &catalog(), installed_build)
    }

    fn has_rule(report: &LintReport, rule: &str) -> bool {
        report.errors.iter().any(|finding| finding.rule == rule)
    }

    #[test]
    fn clean_entry_has_no_findings() {
        let report = errors_for(&clean_entry(), Some(187_408));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(report.is_clean());
        assert_eq!(report.exit_code(), 0);
    }

    #[test]
    fn missing_required_field_is_reported_one_at_a_time() {
        for field in ["Tag", "Game_Build", "Source", "Date"] {
            let mut entry = clean_entry();
            entry.fields.remove(field);

            let report = errors_for(&entry, Some(187_408));
            assert_eq!(report.errors.len(), 1, "{field}: {:?}", report.errors);
            let finding = &report.errors[0];
            assert_eq!(finding.rule, RULE_MISSING_FIELD);
            assert_eq!(finding.file, FILE);
            assert_eq!(finding.title, TITLE);
            assert!(finding.message.contains(field), "{}", finding.message);
            assert!(finding.message.contains(FILE));
            assert!(finding.message.contains(TITLE));
        }
    }

    #[test]
    fn empty_or_absent_history_is_a_missing_field() {
        let mut entry = clean_entry();
        entry.history.clear();

        let report = errors_for(&entry, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_MISSING_FIELD);
        assert!(report.errors[0].message.contains("History"));
    }

    #[test]
    fn bad_tag_names_the_invalid_value() {
        let mut entry = clean_entry();
        entry.fields.insert("Tag".to_owned(), "Certain".to_owned());

        let report = errors_for(&entry, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_BAD_TAG);
        assert!(report.errors[0].message.contains("Certain"));
    }

    #[test]
    fn bad_dates_are_rejected_by_the_gregorian_check() {
        for date in [
            "2026-02-29", // 2026 is not a leap year
            "2025-02-29",
            "2026-13-01",
            "2026-00-01",
            "2026-01-00",
            "2026-01-32",
            "2026-1-01",
            "2026/01/01",
            "20260101",
            " 2026-01-01",
            "2026-01-01T00:00",
            "２０２６-01-01",
            "not-a-date",
        ] {
            let mut entry = clean_entry();
            entry.fields.insert("Date".to_owned(), date.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert_eq!(report.errors.len(), 1, "{date}: {:?}", report.errors);
            assert_eq!(report.errors[0].rule, RULE_BAD_DATE, "{date}");
            assert!(report.errors[0].message.contains(date));
        }
    }

    #[test]
    fn valid_dates_include_leap_days_and_year_zero() {
        for date in [
            "2024-02-29",
            "2000-02-29",
            "1900-02-28",
            "2026-12-31",
            "0000-02-29",
            "9999-12-31",
        ] {
            let mut entry = clean_entry();
            entry.fields.insert("Date".to_owned(), date.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert!(!has_rule(&report, RULE_BAD_DATE), "{date}: {report:?}");
        }

        assert!(!is_valid_date("1900-02-29"));
        assert!(!is_valid_date("2100-02-29"));
        assert!(is_leap_year(2000));
        assert!(!is_leap_year(1900));
        assert!(is_leap_year(2024));
    }

    #[test]
    fn bad_build_is_rejected() {
        for build in [
            "", "+187408", "-187408", " 187408", "187408 ", "12a", "0x123",
        ] {
            let mut entry = clean_entry();
            entry
                .fields
                .insert("Game_Build".to_owned(), build.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert_eq!(report.errors.len(), 1, "{build:?}: {:?}", report.errors);
            assert_eq!(report.errors[0].rule, RULE_BAD_BUILD, "{build:?}");
            assert!(report.errors[0].message.contains(build));
        }
    }

    #[test]
    fn valid_builds_are_digits_or_unknown() {
        for build in ["Unknown", "0", "00187408", "187408"] {
            let mut entry = clean_entry();
            entry
                .fields
                .insert("Game_Build".to_owned(), build.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert!(!has_rule(&report, RULE_BAD_BUILD), "{build:?}: {report:?}");
        }
    }

    #[test]
    fn confirmed_without_reproduction_marker_is_an_error() {
        let mut entry = confirmed_entry();
        entry.fields.insert(
            "Evidence".to_owned(),
            "Ghidra shows the instruction at RVA 0x1234".to_owned(),
        );

        let report = errors_for(&entry, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_CONFIRMED_NO_REPRO);
        assert!(report.errors[0].message.contains("reproduce"));
    }

    #[test]
    fn confirmed_with_reproduce_or_reproduce_capitalized_passes() {
        for evidence in [
            "reproduce with the headless script",
            "Reproduce: run the script and compare the RVA",
        ] {
            let mut entry = confirmed_entry();
            entry
                .fields
                .insert("Evidence".to_owned(), evidence.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert!(!has_rule(&report, RULE_CONFIRMED_NO_REPRO), "{report:?}");
        }
    }

    #[test]
    fn confirmed_without_evidence_is_a_reproduction_error() {
        let mut entry = confirmed_entry();
        entry.fields.remove("Evidence");

        let report = errors_for(&entry, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_CONFIRMED_NO_REPRO);
    }

    #[test]
    fn clean_unknown_entry_passes() {
        let report = errors_for(&unknown_entry(), Some(187_408));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.warnings, Vec::new());
    }

    #[test]
    fn unknown_with_a_value_or_without_notes_is_an_error() {
        let mut valued = unknown_entry();
        valued.fields.insert("Value".to_owned(), "0x910".to_owned());
        let report = errors_for(&valued, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_UNKNOWN_VALUE);
        assert!(report.errors[0].message.contains("Value"));

        let mut no_notes = unknown_entry();
        no_notes.fields.remove("Notes");
        let report = errors_for(&no_notes, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_UNKNOWN_VALUE);
        assert!(report.errors[0].message.contains("Notes"));

        let mut no_value = unknown_entry();
        no_value.fields.remove("Value");
        let report = errors_for(&no_value, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_UNKNOWN_VALUE);
        assert!(report.errors[0].message.contains("<absent>"));
    }

    #[test]
    fn unknown_question_ids_are_reported_individually() {
        let mut entry = clean_entry();
        entry
            .fields
            .insert("Question".to_owned(), "DQ-01, DQ-99".to_owned());

        let report = errors_for(&entry, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_UNKNOWN_QUESTION);
        assert!(report.errors[0].message.contains("DQ-99"));
    }

    #[test]
    fn known_or_empty_question_fields_pass() {
        for question in ["DQ-01", "DQ-01, DQ-02", "DQ-01, , DQ-02"] {
            let mut entry = clean_entry();
            entry
                .fields
                .insert("Question".to_owned(), question.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert!(
                !has_rule(&report, RULE_UNKNOWN_QUESTION),
                "{question}: {report:?}"
            );
        }

        let mut absent = clean_entry();
        absent.fields.remove("Question");
        let report = errors_for(&absent, Some(187_408));
        assert!(!has_rule(&report, RULE_UNKNOWN_QUESTION), "{report:?}");
    }

    #[test]
    fn bad_method_is_reported() {
        for method in ["Probe", "static_scan", "probe ", "", "cheat-engine"] {
            let mut entry = clean_entry();
            entry.fields.insert("Method".to_owned(), method.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert_eq!(report.errors.len(), 1, "{method:?}: {:?}", report.errors);
            assert_eq!(report.errors[0].rule, RULE_BAD_METHOD, "{method:?}");
            assert!(report.errors[0].message.contains(method));
        }
    }

    #[test]
    fn every_allowed_method_is_accepted() {
        for method in ["reference", "static-scan", "ghidra", "x64dbg", "probe"] {
            let mut entry = clean_entry();
            entry.fields.insert("Method".to_owned(), method.to_owned());

            let report = errors_for(&entry, Some(187_408));
            assert!(!has_rule(&report, RULE_BAD_METHOD), "{method}: {report:?}");
        }

        let mut absent = clean_entry();
        absent.fields.remove("Method");
        let report = errors_for(&absent, Some(187_408));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }

    #[test]
    fn complete_probe_citation_passes() {
        let report = errors_for(&probe_entry(), Some(187_408));
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        // All three parts may live in Evidence instead of being split.
        let mut evidence_only = probe_entry();
        evidence_only.fields.insert(
            "Evidence".to_owned(),
            "probes/output/20261206T150000Z-3fa2/session.jsonl game_build=187408 nmspy 187080.0"
                .to_owned(),
        );
        evidence_only
            .fields
            .insert("Source".to_owned(), "session notes".to_owned());
        let report = errors_for(&evidence_only, Some(187_408));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }

    #[test]
    fn probe_citation_requires_path_build_and_nmspy_version() {
        let mut no_path = probe_entry();
        no_path.fields.insert(
            "Source".to_owned(),
            "probes/output/20261206T150000Z-3fa2/notes.txt".to_owned(),
        );
        let report = errors_for(&no_path, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_PROBE_CITATION);
        assert!(report.errors[0].message.contains("Session_Log path"));

        let mut no_build = probe_entry();
        no_build
            .fields
            .insert("Evidence".to_owned(), "nmspy 187080.0, marker 3".to_owned());
        let report = errors_for(&no_build, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_PROBE_CITATION);
        assert!(report.errors[0].message.contains("Game_Build"));

        let mut no_version = probe_entry();
        no_version.fields.insert(
            "Evidence".to_owned(),
            "Game_Build 187408, nmspy, marker 3".to_owned(),
        );
        let report = errors_for(&no_version, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_PROBE_CITATION);
        assert!(report.errors[0].message.contains("nmspy version"));

        let mut no_session_dir = probe_entry();
        no_session_dir.fields.insert(
            "Source".to_owned(),
            "probes/output/session.jsonl".to_owned(),
        );
        let report = errors_for(&no_session_dir, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_PROBE_CITATION);

        let mut no_fields = probe_entry();
        no_fields.fields.remove("Evidence");
        no_fields.fields.remove("Source");
        let report = errors_for(&no_fields, Some(187_408));
        assert!(has_rule(&report, RULE_MISSING_FIELD), "{:?}", report.errors);
        assert!(
            has_rule(&report, RULE_PROBE_CITATION),
            "{:?}",
            report.errors
        );
    }

    #[test]
    fn confirmed_layout_entry_needs_cross_check() {
        let mut entry = confirmed_entry();
        entry
            .fields
            .insert("Question".to_owned(), "DQ-01".to_owned());
        entry.fields.remove("Cross_Check");

        let report = errors_for(&entry, Some(187_408));
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].rule, RULE_LAYOUT_CROSS_CHECK);
        assert!(report.errors[0].message.contains("DQ-01"));
        assert!(report.errors[0].message.contains("Inferred"));
    }

    #[test]
    fn non_layout_or_non_confirmed_entries_do_not_need_cross_check() {
        // Confirmed reach entry without Cross_Check.
        let mut reach = confirmed_entry();
        reach.fields.remove("Cross_Check");
        let report = errors_for(&reach, Some(187_408));
        assert!(!has_rule(&report, RULE_LAYOUT_CROSS_CHECK), "{report:?}");

        // Inferred layout entry without Cross_Check.
        let mut inferred = clean_entry();
        inferred
            .fields
            .insert("Question".to_owned(), "DQ-01".to_owned());
        inferred.fields.remove("Cross_Check");
        let report = errors_for(&inferred, Some(187_408));
        assert!(!has_rule(&report, RULE_LAYOUT_CROSS_CHECK), "{report:?}");

        // Confirmed layout entry with a Cross_Check field (even empty) passes.
        let mut checked = confirmed_entry();
        checked
            .fields
            .insert("Question".to_owned(), "DQ-01".to_owned());
        checked
            .fields
            .insert("Cross_Check".to_owned(), String::new());
        let report = errors_for(&checked, Some(187_408));
        assert!(!has_rule(&report, RULE_LAYOUT_CROSS_CHECK), "{report:?}");
    }

    #[test]
    fn stale_confirmed_is_a_warning_and_does_not_fail() {
        let mut entry = confirmed_entry();
        entry
            .fields
            .insert("Game_Build".to_owned(), "187080".to_owned());

        let report = errors_for(&entry, Some(187_408));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(report.warnings[0].rule, RULE_STALE_CONFIRMED);
        assert!(report.warnings[0].message.contains("187080"));
        assert!(report.warnings[0].message.contains("187408"));
        assert_eq!(report.exit_code(), 0);
    }

    #[test]
    fn stale_confirmed_is_skipped_for_current_build_or_unknown_installed_build() {
        let current = confirmed_entry();
        let report = errors_for(&current, Some(187_408));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let mut old = confirmed_entry();
        old.fields
            .insert("Game_Build".to_owned(), "187080".to_owned());
        let report = errors_for(&old, None);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        // Inferred entries never warn, and an entry with no Game_Build field
        // gets the missing-field error rather than a staleness warning.
        let mut inferred = clean_entry();
        inferred
            .fields
            .insert("Game_Build".to_owned(), "187080".to_owned());
        let report = errors_for(&inferred, Some(187_408));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let mut missing_build = confirmed_entry();
        missing_build.fields.remove("Game_Build");
        let report = errors_for(&missing_build, Some(187_408));
        assert!(has_rule(&report, RULE_MISSING_FIELD));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn exit_code_is_one_only_when_errors_exist() {
        let clean = errors_for(&clean_entry(), Some(187_408));
        assert_eq!(clean.exit_code(), 0);

        let mut stale = confirmed_entry();
        stale
            .fields
            .insert("Game_Build".to_owned(), "187080".to_owned());
        let warning_only = errors_for(&stale, Some(187_408));
        assert_eq!(warning_only.exit_code(), 0);

        let mut bad = clean_entry();
        bad.fields.remove("Tag");
        let failed = errors_for(&bad, Some(187_408));
        assert_eq!(failed.exit_code(), 1);
    }
}
/// Tests against the real committed RE notes in `docs/re-notes/`.
///
/// These guard Requirement 2.8: the parser and lint rules must accept the
/// existing baseline unchanged. A failure here is a bug in this module, not a
/// reason to edit `inferred-baseline.md`.
#[cfg(test)]
mod real_notes_tests {
    use super::{lint, parse_notes};
    use crate::question_catalog::QuestionCatalog;

    const BASELINE_PATH: &str = "docs/re-notes/inferred-baseline.md";
    const BASELINE: &str = include_str!("../../../docs/re-notes/inferred-baseline.md");

    #[test]
    fn baseline_entries_have_no_question_fields() {
        let entries = parse_notes(BASELINE_PATH, BASELINE);
        assert!(!entries.is_empty(), "the baseline must contain entries");

        let with_question = entries
            .iter()
            .filter(|entry| entry.fields.contains_key("Question"))
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>();
        assert!(
            with_question.is_empty(),
            "inferred-baseline.md predates the Question field; these entries have one: {with_question:?}"
        );
    }

    #[test]
    fn baseline_lints_with_zero_errors_using_an_empty_catalog() {
        let entries = parse_notes(BASELINE_PATH, BASELINE);
        let catalog = QuestionCatalog::default();
        assert!(catalog.is_empty(), "test requires an empty catalog");

        let report = lint(&entries, &catalog, None);
        let messages = report
            .errors
            .iter()
            .map(|finding| finding.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            report.errors.is_empty(),
            "inferred-baseline.md must lint clean without edits; \
             the parser or lint rules are wrong:\n{messages}"
        );
        assert_eq!(report.exit_code(), 0);
        assert!(report.is_clean());
    }
}
