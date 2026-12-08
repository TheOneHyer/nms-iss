// Feature: probe-session-companion, Property 5: Tail results are independent of chunking
//! Property 5: Tail results are independent of chunking
//!
//! **Validates: Requirements 6.1, 6.2, 6.3, 6.4, 17.4**

use std::collections::BTreeSet;

use iss_logic::companion_tail::{
    AnomalyKind, ByteRange, CloseInfo, EvidenceKey, FileIdentity, FileObservation, HeaderState,
    IntegrityCounters, IntegrityState, RecordEntry, SequenceViolation, TailAnomaly, TailConfig,
    TailError, TailErrorKind, TailEvent, TailState, TailStatus, TailStatusReport, TailTime,
    TruncationInfo, TruncationReason,
};
use iss_logic::session_log::{
    AnomalyData, DroppedData, ErrorData, ExceptionData, MarkerData, OverlapData, Record,
    RecordBody, SkippedHookData,
};
use proptest::prelude::*;
use serde_json::{Map, Value};

const CASES: u32 = 256;
const MULTIBYTE_ANCHOR: &str = "π🦀中";
const FIXED_UNIX_MS: u64 = 1_767_225_600_000;
const FIXED_TIME_TEXT: &str = "2026-01-01T00:00:00Z";
const KNOWN_PROBES: [&str; 6] = [
    "inventory_layout",
    "reach_watch",
    "take_trace",
    "picker_scroll",
    "item_names",
    "entry_points",
];

fn fixed_time() -> TailTime {
    TailTime::new(FIXED_UNIX_MS, FIXED_TIME_TEXT)
}

#[derive(Debug, Clone, Copy)]
enum LineEnding {
    Lf,
    Crlf,
}

impl LineEnding {
    const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Lf => b"\n",
            Self::Crlf => b"\r\n",
        }
    }
}

#[derive(Debug, Clone)]
enum SeqChoice {
    Auto,
    Fixed(u64),
}

impl SeqChoice {
    fn resolve(&self, auto_index: usize) -> u64 {
        match self {
            Self::Auto => u64::try_from(auto_index).unwrap_or(u64::MAX),
            Self::Fixed(seq) => *seq,
        }
    }
}

#[derive(Debug, Clone)]
struct RecordTemplate {
    t: String,
    probe: String,
    body: RecordBody,
}

impl RecordTemplate {
    fn to_record(&self, seq: u64) -> Record {
        Record {
            seq,
            t: self.t.clone(),
            probe: self.probe.clone(),
            body: self.body.clone(),
        }
    }

    fn to_bytes(&self, seq: u64) -> Vec<u8> {
        serde_json::to_vec(&self.to_record(seq)).expect("generated record serializes")
    }
}

#[derive(Debug, Clone)]
enum LineContent {
    Record(RecordTemplate),
    MissingField(RecordTemplate, &'static str),
    Json(Value),
    Raw(Vec<u8>),
}

impl LineContent {
    fn to_bytes(&self, seq: u64) -> Vec<u8> {
        match self {
            Self::Record(template) => template.to_bytes(seq),
            Self::MissingField(template, field) => {
                let mut value = serde_json::to_value(template.to_record(seq))
                    .expect("generated record is JSON");
                let object = value
                    .as_object_mut()
                    .expect("a generated record is always a JSON object");
                let _removed = object.remove(*field);
                serde_json::to_vec(&value).expect("mutated record serializes")
            }
            Self::Json(value) => serde_json::to_vec(value).expect("generated JSON serializes"),
            Self::Raw(bytes) => bytes.clone(),
        }
    }
}

#[derive(Debug, Clone)]
struct LineSpec {
    content: LineContent,
    seq: SeqChoice,
    ending: LineEnding,
}

impl LineSpec {
    fn to_bytes(&self, auto_index: usize) -> Vec<u8> {
        self.content.to_bytes(self.seq.resolve(auto_index))
    }
}

#[derive(Debug, Clone, Copy)]
enum HeaderDefect {
    None,
    BadSchema(u32),
    BadProbe,
    BadSeq(u64),
    MissingField(&'static str),
}

#[derive(Debug, Clone)]
struct HeaderSpec {
    session_id: String,
    game_build: String,
    nmspy: String,
    pymhf: String,
    build_mismatch: bool,
    probes: Vec<String>,
    started_at: String,
    defect: HeaderDefect,
    ending: LineEnding,
}

impl HeaderSpec {
    fn to_bytes(&self) -> Vec<u8> {
        let mut record = Record {
            seq: 0,
            t: self.started_at.clone(),
            probe: "session".to_owned(),
            body: RecordBody::Header {
                schema: 1,
                session_id: self.session_id.clone(),
                game_build: self.game_build.clone(),
                nmspy: self.nmspy.clone(),
                pymhf: self.pymhf.clone(),
                build_mismatch: self.build_mismatch,
                probes: self.probes.clone(),
                started_at: self.started_at.clone(),
            },
        };

        match self.defect {
            HeaderDefect::None => {}
            HeaderDefect::BadSchema(schema) => {
                if let RecordBody::Header { schema: actual, .. } = &mut record.body {
                    *actual = schema;
                }
            }
            HeaderDefect::BadProbe => "not_session".clone_into(&mut record.probe),
            HeaderDefect::BadSeq(seq) => record.seq = seq,
            HeaderDefect::MissingField(field) => {
                let mut value = serde_json::to_value(&record).expect("header is JSON");
                let _removed = value
                    .as_object_mut()
                    .expect("a header record is a JSON object")
                    .remove(field);
                return serde_json::to_vec(&value).expect("mutated header serializes");
            }
        }

        serde_json::to_vec(&record).expect("header record serializes")
    }
}

#[derive(Debug, Clone)]
struct CloseSpec {
    t: String,
    ended_at: String,
    observation_count: u64,
    ending: LineEnding,
}

impl CloseSpec {
    fn to_bytes(&self, seq: u64) -> Vec<u8> {
        let record = Record {
            seq,
            t: self.t.clone(),
            probe: "session".to_owned(),
            body: RecordBody::Close {
                ended_at: self.ended_at.clone(),
                observation_count: self.observation_count,
            },
        };
        serde_json::to_vec(&record).expect("close record serializes")
    }
}

#[derive(Debug, Clone)]
enum SplitMode {
    Start,
    End,
    Offset(u8),
    InsideMultibyte,
}

impl SplitMode {
    fn resolve(&self, bytes: &[u8]) -> usize {
        match self {
            Self::Start => 0,
            Self::End => bytes.len(),
            Self::Offset(offset) => {
                if bytes.is_empty() {
                    0
                } else {
                    1 + usize::from(*offset) % bytes.len()
                }
            }
            Self::InsideMultibyte => first_multibyte_cut(bytes).unwrap_or(bytes.len()),
        }
    }
}

#[derive(Debug, Clone)]
struct FinalLineSpec {
    content: LineContent,
    seq: SeqChoice,
    ending: LineEnding,
    split: SplitMode,
}

impl FinalLineSpec {
    fn to_bytes(&self, auto_index: usize) -> Vec<u8> {
        self.content.to_bytes(self.seq.resolve(auto_index))
    }
}

#[derive(Debug, Clone)]
struct Scenario {
    header: HeaderSpec,
    lines: Vec<LineSpec>,
    close: Option<CloseSpec>,
    final_line: FinalLineSpec,
    chunk_widths: Vec<usize>,
}

#[derive(Debug)]
struct RenderedCase {
    full: Vec<u8>,
    prefix: Vec<u8>,
    completion: Vec<u8>,
    expected_pending: Vec<u8>,
    complete_line_count: usize,
}

impl Scenario {
    fn render(&self) -> RenderedCase {
        let mut complete_lines = Vec::new();
        complete_lines.extend_from_slice(&self.header.to_bytes());
        complete_lines.extend_from_slice(self.header.ending.bytes());

        for (index, line) in self.lines.iter().enumerate() {
            complete_lines.extend_from_slice(&line.to_bytes(index + 1));
            complete_lines.extend_from_slice(line.ending.bytes());
        }

        let mut complete_line_count = 1 + self.lines.len();
        if let Some(close) = &self.close {
            complete_lines.extend_from_slice(&close.to_bytes(as_u64(complete_line_count)));
            complete_lines.extend_from_slice(close.ending.bytes());
            complete_line_count += 1;
        }

        let final_bytes = self.final_line.to_bytes(complete_line_count);
        let split = self.final_line.split.resolve(&final_bytes);
        let (pending, remainder) = final_bytes.split_at(split);

        let mut prefix = complete_lines;
        prefix.extend_from_slice(pending);

        let mut completion = remainder.to_vec();
        completion.extend_from_slice(self.final_line.ending.bytes());

        let mut full = prefix.clone();
        full.extend_from_slice(&completion);

        RenderedCase {
            full,
            prefix,
            completion,
            expected_pending: pending.to_vec(),
            complete_line_count,
        }
    }
}

fn as_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn first_multibyte_cut(bytes: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.char_indices()
        .find_map(|(index, character)| (character.len_utf8() > 1).then_some(index + 1))
}

fn anchor_cut(bytes: &[u8]) -> Option<usize> {
    let anchor = MULTIBYTE_ANCHOR.as_bytes();
    bytes
        .windows(anchor.len())
        .position(|window| window == anchor)
        .map(|start| start + 1)
}

#[derive(Debug)]
struct Run {
    state: TailState,
    events: Vec<TailEvent>,
}

#[derive(Debug, PartialEq)]
struct TailSnapshot {
    pending: Vec<u8>,
    byte_offset: u64,
    bytes_fed: u64,
    read_offset: u64,
    next_line: usize,
    header_state: HeaderState,
    records: Vec<Record>,
    entries: Vec<RecordEntry>,
    errors: Vec<TailError>,
    sequence_violations: Vec<SequenceViolation>,
    anomalies: Vec<TailAnomaly>,
    counters: IntegrityCounters,
    last_seq: Option<u64>,
    close: Option<CloseInfo>,
    closes: Vec<CloseInfo>,
    closed: bool,
    observed_observations: u64,
    open_or_incomplete: bool,
    complete: bool,
    last_update: Option<TailTime>,
    status_report: TailStatusReport,
    integrity: IntegrityState,
}

impl TailSnapshot {
    fn capture(state: &TailState) -> Self {
        Self {
            pending: state.pending().to_vec(),
            byte_offset: state.byte_offset(),
            bytes_fed: state.bytes_fed(),
            read_offset: state.read_offset(),
            next_line: state.next_line(),
            header_state: state.header_state().clone(),
            records: state.records().to_vec(),
            entries: state.record_entries().to_vec(),
            errors: state.errors().to_vec(),
            sequence_violations: state.sequence_violations().to_vec(),
            anomalies: state.anomalies().to_vec(),
            counters: *state.counters(),
            last_seq: state.last_seq(),
            close: state.close().cloned(),
            closes: state.closes().to_vec(),
            closed: state.closed(),
            observed_observations: state.observed_observations(),
            open_or_incomplete: state.open_or_incomplete(),
            complete: state.is_complete(),
            last_update: state.last_update().cloned(),
            status_report: state.status_report_at(fixed_time()),
            integrity: state.integrity_at(fixed_time()),
        }
    }
}

fn run_whole(bytes: &[u8]) -> Run {
    let mut state = TailState::new();
    let events = state.feed_at(bytes, fixed_time());
    Run { state, events }
}

fn chunk_ranges(bytes: &[u8], widths: &[usize], forced_cut: Option<usize>) -> Vec<(usize, usize)> {
    if bytes.is_empty() {
        return Vec::new();
    }

    let mut cuts = vec![0, bytes.len()];
    if let Some(cut) = forced_cut.filter(|cut| *cut > 0 && *cut < bytes.len()) {
        cuts.push(cut);
    }

    if !widths.is_empty() {
        let mut position = 0usize;
        let mut index = 0usize;
        while position < bytes.len() {
            position = position
                .saturating_add(widths[index % widths.len()])
                .min(bytes.len());
            cuts.push(position);
            index += 1;
        }
    }

    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2).map(|pair| (pair[0], pair[1])).collect()
}

fn run_chunked(bytes: &[u8], widths: &[usize], forced_cut: Option<usize>) -> Run {
    let mut state = TailState::new();
    let mut events = Vec::new();
    for (start, end) in chunk_ranges(bytes, widths, forced_cut) {
        events.extend(state.feed_at(&bytes[start..end], fixed_time()));
    }
    Run { state, events }
}

fn run_bytewise(bytes: &[u8]) -> Run {
    let mut state = TailState::new();
    let mut events = Vec::new();
    for byte in bytes {
        events.extend(state.feed_at(std::slice::from_ref(byte), fixed_time()));
    }
    Run { state, events }
}

fn assert_same_run(expected: &Run, actual: &Run) -> Result<(), TestCaseError> {
    prop_assert_eq!(&actual.events, &expected.events);
    prop_assert_eq!(
        TailSnapshot::capture(&actual.state),
        TailSnapshot::capture(&expected.state)
    );
    Ok(())
}

fn session_id() -> impl Strategy<Value = String> {
    any::<u16>().prop_map(|suffix| format!("20261206T153000Z-{suffix:04x}-{MULTIBYTE_ANCHOR}"))
}

fn timestamp() -> impl Strategy<Value = String> {
    (0u32..24, 0u32..60, 0u32..60)
        .prop_map(|(hour, minute, second)| format!("2026-12-06T{hour:02}:{minute:02}:{second:02}Z"))
}

fn probe_name() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => prop::sample::select(&KNOWN_PROBES).prop_map(str::to_owned),
        1 => "[a-z][a-z0-9_]{0,12}",
    ]
}

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(&['a', 'Z', '0', ' ', 'π', 'é', '中', '🦀', '\n', '"', '\\']),
        0..24,
    )
    .prop_map(|characters| characters.into_iter().collect())
}

fn json_key() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,8}"
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        text().prop_map(Value::String),
    ];

    leaf.prop_recursive(2, 16, 4, |inner| {
        let array = prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array);
        let object = prop::collection::vec((json_key(), inner), 0..4)
            .prop_map(|entries| Value::Object(entries.into_iter().collect()));
        prop_oneof![array, object]
    })
}

fn data_object() -> impl Strategy<Value = Map<String, Value>> {
    prop::collection::vec((json_key(), json_value()), 0..5)
        .prop_map(|entries| entries.into_iter().collect())
}

fn observation_body() -> impl Strategy<Value = RecordBody> {
    (
        data_object(),
        prop::option::of(any::<bool>()),
        prop::option::of(any::<u64>()),
        prop::option::of(any::<bool>()),
        prop::option::of(any::<u64>()),
    )
        .prop_map(
            |(data, layout_unverified, thread, on_game_thread, marker)| RecordBody::Observation {
                data,
                layout_unverified,
                thread,
                on_game_thread,
                marker,
            },
        )
}

fn header_body() -> impl Strategy<Value = RecordBody> {
    (
        any::<u32>(),
        session_id(),
        "[0-9]{1,9}",
        "[0-9A-Za-z.+-]{1,12}",
        "[0-9A-Za-z.+-]{1,12}",
        any::<bool>(),
        prop::collection::vec(probe_name(), 0..4),
        timestamp(),
    )
        .prop_map(
            |(schema, session_id, game_build, nmspy, pymhf, build_mismatch, probes, started_at)| {
                RecordBody::Header {
                    schema,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    probes,
                    started_at,
                }
            },
        )
}

fn record_body() -> impl Strategy<Value = RecordBody> {
    prop_oneof![
        8 => observation_body(),
        2 => any::<u64>().prop_map(|number| RecordBody::Marker {
            data: MarkerData { number },
        }),
        1 => text().prop_map(|reason| RecordBody::Anomaly {
            data: AnomalyData { reason },
        }),
        1 => text().prop_map(|message| RecordBody::Error {
            data: ErrorData { message },
        }),
        1 => (text(), text()).prop_map(|(hook, traceback)| RecordBody::Exception {
            data: ExceptionData { hook, traceback },
        }),
        1 => (text(), text()).prop_map(|(hook, reason)| RecordBody::SkippedHook {
            data: SkippedHookData { hook, reason },
        }),
        1 => (text(), prop::collection::vec(text(), 0..4))
            .prop_map(|(hook, owners)| RecordBody::Overlap {
                data: OverlapData { hook, owners },
            }),
        1 => (text(), any::<u64>(), any::<u64>()).prop_map(|(hook, count, window)| {
            RecordBody::Dropped {
                data: DroppedData {
                    hook,
                    count,
                    window,
                },
            }
        }),
        1 => header_body(),
        1 => (timestamp(), any::<u64>()).prop_map(|(ended_at, observation_count)| {
            RecordBody::Close {
                ended_at,
                observation_count,
            }
        }),
    ]
}

fn record_template() -> impl Strategy<Value = RecordTemplate> {
    (timestamp(), probe_name(), record_body()).prop_map(|(t, probe, body)| RecordTemplate {
        t,
        probe,
        body,
    })
}

fn line_content() -> impl Strategy<Value = LineContent> {
    prop_oneof![
        6 => record_template().prop_map(LineContent::Record),
        2 => (record_template(), required_field())
            .prop_map(|(template, field)| LineContent::MissingField(template, field)),
        2 => json_value().prop_map(LineContent::Json),
        1 => raw_line().prop_map(LineContent::Raw),
    ]
}

fn required_field() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&["seq", "t", "probe", "kind"])
}

fn raw_line() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(
        any::<u8>().prop_filter("a line cannot contain LF", |byte| *byte != b'\n'),
        0..40,
    )
}

fn seq_choice() -> impl Strategy<Value = SeqChoice> {
    prop_oneof![
        3 => Just(SeqChoice::Auto),
        1 => any::<u64>().prop_map(SeqChoice::Fixed),
    ]
}

fn line_ending() -> impl Strategy<Value = LineEnding> {
    prop_oneof![Just(LineEnding::Lf), Just(LineEnding::Crlf)]
}

fn line_spec() -> impl Strategy<Value = LineSpec> {
    (line_content(), seq_choice(), line_ending()).prop_map(|(content, seq, ending)| LineSpec {
        content,
        seq,
        ending,
    })
}

fn header_defect() -> impl Strategy<Value = HeaderDefect> {
    prop_oneof![
        5 => Just(HeaderDefect::None),
        1 => (0u32..10)
            .prop_filter("schema 1 is the valid header schema", |schema| *schema != 1)
            .prop_map(HeaderDefect::BadSchema),
        1 => Just(HeaderDefect::BadProbe),
        1 => (1u64..10).prop_map(HeaderDefect::BadSeq),
        1 => prop::sample::select(&[
            "nmspy",
            "game_build",
            "started_at",
            "probes",
            "build_mismatch",
            "t",
        ])
        .prop_map(HeaderDefect::MissingField),
    ]
}

fn header_spec() -> impl Strategy<Value = HeaderSpec> {
    (
        session_id(),
        "[0-9]{1,9}",
        "[0-9A-Za-z.+-]{1,12}",
        "[0-9A-Za-z.+-]{1,12}",
        any::<bool>(),
        prop::collection::vec(probe_name(), 0..4),
        timestamp(),
        header_defect(),
        line_ending(),
    )
        .prop_map(
            |(
                session_id,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                probes,
                started_at,
                defect,
                ending,
            )| HeaderSpec {
                session_id,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                probes,
                started_at,
                defect,
                ending,
            },
        )
}

fn close_spec() -> impl Strategy<Value = CloseSpec> {
    (timestamp(), timestamp(), any::<u64>(), line_ending()).prop_map(
        |(t, ended_at, observation_count, ending)| CloseSpec {
            t,
            ended_at,
            observation_count,
            ending,
        },
    )
}

fn split_mode() -> impl Strategy<Value = SplitMode> {
    prop_oneof![
        1 => Just(SplitMode::Start),
        2 => Just(SplitMode::End),
        5 => any::<u8>().prop_map(SplitMode::Offset),
        2 => Just(SplitMode::InsideMultibyte),
    ]
}

fn final_line_spec() -> impl Strategy<Value = FinalLineSpec> {
    (line_content(), seq_choice(), line_ending(), split_mode()).prop_map(
        |(content, seq, ending, split)| FinalLineSpec {
            content,
            seq,
            ending,
            split,
        },
    )
}

fn scenario() -> impl Strategy<Value = Scenario> {
    (
        header_spec(),
        prop::collection::vec(line_spec(), 0..10),
        prop::option::of(close_spec()),
        final_line_spec(),
        prop::collection::vec(1usize..=64, 0..24),
    )
        .prop_map(
            |(header, lines, close, final_line, chunk_widths)| Scenario {
                header,
                lines,
                close,
                final_line,
                chunk_widths,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 6.1, 6.2, 6.3, 6.4, 17.4**
    #[test]
    fn tail_results_are_independent_of_chunking(scenario in scenario()) {
        let case = scenario.render();

        // Every status/time field uses the same injected clock sample, so the
        // comparison includes last-update and staleness without wall time.
        let full_whole = run_whole(&case.full);
        let full_varied = run_chunked(&case.full, &scenario.chunk_widths, anchor_cut(&case.full));
        let full_bytewise = run_bytewise(&case.full);
        assert_same_run(&full_whole, &full_varied)?;
        assert_same_run(&full_whole, &full_bytewise)?;
        prop_assert!(full_whole.state.pending().is_empty());
        prop_assert_eq!(
            full_whole.state.next_line(),
            case.complete_line_count + 2
        );

        let mut prefix_whole = run_whole(&case.prefix);
        let mut prefix_varied =
            run_chunked(&case.prefix, &scenario.chunk_widths, anchor_cut(&case.prefix));
        let mut prefix_bytewise = run_bytewise(&case.prefix);

        assert_same_run(&prefix_whole, &prefix_varied)?;
        assert_same_run(&prefix_whole, &prefix_bytewise)?;

        // The trailing partial line is still pending, not parsed or rejected.
        prop_assert_eq!(
            prefix_whole.state.pending(),
            case.expected_pending.as_slice()
        );
        prop_assert_eq!(
            prefix_whole.state.next_line(),
            case.complete_line_count + 1
        );
        prop_assert!(prefix_whole
            .state
            .errors()
            .iter()
            .all(|error| error.line <= case.complete_line_count));
        prop_assert!(prefix_whole
            .state
            .sequence_violations()
            .iter()
            .all(|violation| violation.line <= case.complete_line_count));

        // Completing the partial line must produce the same state as feeding
        // the whole stream, and must emit its records/errors exactly once.
        let completion_events = prefix_whole.state.feed_at(&case.completion, fixed_time());
        prefix_whole.events.extend(completion_events);
        let completion_events = prefix_varied.state.feed_at(&case.completion, fixed_time());
        prefix_varied.events.extend(completion_events);
        let completion_events = prefix_bytewise.state.feed_at(&case.completion, fixed_time());
        prefix_bytewise.events.extend(completion_events);

        assert_same_run(&full_whole, &prefix_whole)?;
        assert_same_run(&full_whole, &prefix_varied)?;
        assert_same_run(&full_whole, &prefix_bytewise)?;
    }
}
// Feature: probe-session-companion, Property 6: Tail corruption is located and later complete lines survive

const INVALID_JSON_PREFIX: &[u8] = b"{iss-property-6-not-json ";

/// Record bodies that are never the session header or close. Keeping control
/// records out of the generated data lines makes the independent fold exact.
fn tail_data_body() -> impl Strategy<Value = RecordBody> {
    prop_oneof![
        8 => observation_body(),
        2 => any::<u64>().prop_map(|number| RecordBody::Marker {
            data: MarkerData { number },
        }),
        1 => text().prop_map(|reason| RecordBody::Anomaly {
            data: AnomalyData { reason },
        }),
        1 => text().prop_map(|message| RecordBody::Error {
            data: ErrorData { message },
        }),
        1 => (text(), text()).prop_map(|(hook, traceback)| RecordBody::Exception {
            data: ExceptionData { hook, traceback },
        }),
        1 => (text(), text()).prop_map(|(hook, reason)| RecordBody::SkippedHook {
            data: SkippedHookData { hook, reason },
        }),
        1 => (text(), prop::collection::vec(text(), 0..4))
            .prop_map(|(hook, owners)| RecordBody::Overlap {
                data: OverlapData { hook, owners },
            }),
        1 => (text(), any::<u64>(), any::<u64>()).prop_map(|(hook, count, window)| {
            RecordBody::Dropped {
                data: DroppedData {
                    hook,
                    count,
                    window,
                },
            }
        }),
    ]
}

fn tail_data_template() -> impl Strategy<Value = RecordTemplate> {
    (timestamp(), probe_name(), tail_data_body()).prop_map(|(t, probe, body)| RecordTemplate {
        t,
        probe,
        body,
    })
}

fn valid_header_spec() -> impl Strategy<Value = HeaderSpec> {
    header_spec().prop_map(|mut header| {
        header.defect = HeaderDefect::None;
        header
    })
}

/// The `Record` represented by a defect-free generated header.
fn header_record(header: &HeaderSpec) -> Record {
    Record {
        seq: 0,
        t: header.started_at.clone(),
        probe: "session".to_owned(),
        body: RecordBody::Header {
            schema: 1,
            session_id: header.session_id.clone(),
            game_build: header.game_build.clone(),
            nmspy: header.nmspy.clone(),
            pymhf: header.pymhf.clone(),
            build_mismatch: header.build_mismatch,
            probes: header.probes.clone(),
            started_at: header.started_at.clone(),
        },
    }
}

/// Bytes that can never form a JSON record, with the prefix making the
/// malformed classification independent of the random suffix.
fn invalid_json_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(
        any::<u8>().prop_filter("a line cannot contain LF", |byte| *byte != b'\n'),
        0..24,
    )
    .prop_map(|suffix| {
        let mut bytes = INVALID_JSON_PREFIX.to_vec();
        bytes.extend_from_slice(&suffix);
        bytes
    })
}

#[derive(Debug, Clone)]
enum CorruptLine {
    InvalidJson(Vec<u8>),
    MissingField(RecordTemplate, &'static str),
}

impl CorruptLine {
    fn to_bytes(&self, seq: u64) -> Vec<u8> {
        match self {
            Self::InvalidJson(bytes) => bytes.clone(),
            Self::MissingField(template, field) => {
                LineContent::MissingField(template.clone(), field).to_bytes(seq)
            }
        }
    }

    const fn error_kind(&self) -> TailErrorKind {
        match self {
            Self::InvalidJson(_) => TailErrorKind::MalformedJson,
            Self::MissingField(..) => TailErrorKind::InvalidRecord,
        }
    }
}

fn corrupt_line() -> impl Strategy<Value = CorruptLine> {
    prop_oneof![
        invalid_json_bytes().prop_map(CorruptLine::InvalidJson),
        (tail_data_template(), required_field())
            .prop_map(|(template, field)| CorruptLine::MissingField(template, field)),
    ]
}

#[derive(Debug, Clone)]
struct CorruptionCase {
    header: HeaderSpec,
    lines: Vec<RecordTemplate>,
    corrupt_index: usize,
    corruption: CorruptLine,
    partial: Vec<u8>,
}

impl CorruptionCase {
    fn complete_bytes(&self) -> Vec<u8> {
        let mut bytes = self.header.to_bytes();
        bytes.push(b'\n');
        for (index, template) in self.lines.iter().enumerate() {
            let seq = as_u64(index).saturating_add(1);
            let line = if index == self.corrupt_index {
                self.corruption.to_bytes(seq)
            } else {
                template.to_bytes(seq)
            };
            bytes.extend_from_slice(&line);
            bytes.push(b'\n');
        }
        bytes
    }

    fn expected_records(&self) -> Vec<Record> {
        let mut records = vec![header_record(&self.header)];
        records.extend(
            self.lines
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != self.corrupt_index)
                .map(|(index, template)| template.to_record(as_u64(index).saturating_add(1))),
        );
        records
    }
}

fn corruption_case() -> impl Strategy<Value = CorruptionCase> {
    (
        valid_header_spec(),
        prop::collection::vec(tail_data_template(), 2..12),
        corrupt_line(),
        invalid_json_bytes(),
    )
        .prop_flat_map(|(header, lines, corruption, partial)| {
            let max_index = lines.len() - 1;
            (
                Just(header),
                Just(lines),
                0..max_index,
                Just(corruption),
                Just(partial),
            )
        })
        .prop_map(
            |(header, lines, corrupt_index, corruption, partial)| CorruptionCase {
                header,
                lines,
                corrupt_index,
                corruption,
                partial,
            },
        )
}

#[derive(Debug, Clone)]
struct OutOfOrderCase {
    header: HeaderSpec,
    lines: Vec<RecordTemplate>,
    violation_index: usize,
    found_seq: u64,
}

impl OutOfOrderCase {
    fn complete_bytes(&self) -> Vec<u8> {
        let mut bytes = self.header.to_bytes();
        bytes.push(b'\n');
        for (index, template) in self.lines.iter().enumerate() {
            let seq = if index == self.violation_index {
                self.found_seq
            } else {
                as_u64(index).saturating_add(1)
            };
            bytes.extend_from_slice(&template.to_bytes(seq));
            bytes.push(b'\n');
        }
        bytes
    }

    fn expected_records(&self) -> Vec<Record> {
        let mut records = vec![header_record(&self.header)];
        records.extend(self.lines.iter().enumerate().map(|(index, template)| {
            let seq = if index == self.violation_index {
                self.found_seq
            } else {
                as_u64(index).saturating_add(1)
            };
            template.to_record(seq)
        }));
        records
    }
}

fn out_of_order_case() -> impl Strategy<Value = OutOfOrderCase> {
    (
        valid_header_spec(),
        prop::collection::vec(tail_data_template(), 2..12),
    )
        .prop_flat_map(|(header, lines)| {
            let max_index = lines.len() - 1;
            (Just(header), Just(lines), 0..max_index)
        })
        .prop_flat_map(|(header, lines, violation_index)| {
            let previous = as_u64(violation_index);
            (
                Just(header),
                Just(lines),
                Just(violation_index),
                0..=previous,
            )
        })
        .prop_map(
            |(header, lines, violation_index, found_seq)| OutOfOrderCase {
                header,
                lines,
                violation_index,
                found_seq,
            },
        )
}

#[derive(Debug, Clone)]
enum CounterContent {
    Record(RecordTemplate),
    InvalidJson(Vec<u8>),
    MissingField(RecordTemplate, &'static str),
}

impl CounterContent {
    fn to_bytes(&self, seq: u64) -> Vec<u8> {
        match self {
            Self::Record(template) => template.to_bytes(seq),
            Self::InvalidJson(bytes) => bytes.clone(),
            Self::MissingField(template, field) => {
                LineContent::MissingField(template.clone(), field).to_bytes(seq)
            }
        }
    }
}

#[derive(Debug, Clone)]
struct CounterLine {
    content: CounterContent,
    seq: SeqChoice,
}

impl CounterLine {
    fn record(template: RecordTemplate) -> Self {
        Self {
            content: CounterContent::Record(template),
            seq: SeqChoice::Auto,
        }
    }

    fn to_bytes(&self, auto_index: usize) -> Vec<u8> {
        self.content.to_bytes(self.seq.resolve(auto_index))
    }
}

#[derive(Debug, Clone)]
struct CounterCase {
    header: HeaderSpec,
    lines: Vec<CounterLine>,
    partial: Vec<u8>,
}

impl CounterCase {
    fn complete_bytes(&self) -> Vec<u8> {
        let mut bytes = self.header.to_bytes();
        bytes.push(b'\n');
        for (index, line) in self.lines.iter().enumerate() {
            bytes.extend_from_slice(&line.to_bytes(index + 1));
            bytes.push(b'\n');
        }
        bytes
    }
}

#[derive(Debug, Default)]
struct ExpectedFold {
    counters: IntegrityCounters,
    observations: u64,
    records: Vec<Record>,
    malformed: Vec<(usize, TailErrorKind)>,
    violations: Vec<(usize, u64, u64)>,
}

/// Independent counter model: a plain fold over the generated line
/// descriptions, including the sequence rule and the malformed lines.
fn fold_counter_lines(lines: &[CounterLine]) -> ExpectedFold {
    let mut expected = ExpectedFold::default();
    // The valid header has sequence 0 and establishes the first predecessor.
    let mut previous_seq = Some(0);

    for (index, line) in lines.iter().enumerate() {
        let line_number = index + 2;
        match &line.content {
            CounterContent::InvalidJson(_) => {
                expected.counters.malformed += 1;
                expected
                    .malformed
                    .push((line_number, TailErrorKind::MalformedJson));
            }
            CounterContent::MissingField(..) => {
                expected.counters.malformed += 1;
                expected
                    .malformed
                    .push((line_number, TailErrorKind::InvalidRecord));
            }
            CounterContent::Record(template) => {
                let seq = line.seq.resolve(index + 1);
                if let Some(previous) = previous_seq
                    && seq <= previous
                {
                    expected.counters.out_of_order += 1;
                    expected.violations.push((line_number, previous, seq));
                }
                previous_seq = Some(seq);

                let record = template.to_record(seq);
                match &record.body {
                    RecordBody::Error { .. } => expected.counters.errors += 1,
                    RecordBody::Anomaly { .. } => expected.counters.anomalies += 1,
                    RecordBody::Observation {
                        layout_unverified: Some(true),
                        ..
                    } => expected.counters.layout_unverified += 1,
                    RecordBody::SkippedHook { .. } => expected.counters.skipped_hooks += 1,
                    RecordBody::Dropped { .. } => expected.counters.dropped += 1,
                    _ => {}
                }
                if matches!(record.body, RecordBody::Observation { .. }) {
                    expected.observations += 1;
                }
                expected.records.push(record);
            }
        }
    }

    expected
}

fn fixed_template(body: RecordBody) -> RecordTemplate {
    RecordTemplate {
        t: "2026-12-06T15:00:01Z".to_owned(),
        probe: "inventory_layout".to_owned(),
        body,
    }
}

fn required_counter_lines() -> Vec<CounterLine> {
    let observation = RecordBody::Observation {
        data: Map::new(),
        layout_unverified: Some(true),
        thread: None,
        on_game_thread: None,
        marker: None,
    };
    let skipped = RecordBody::SkippedHook {
        data: SkippedHookData {
            hook: "nmspy.example.hook".to_owned(),
            reason: "ambiguous".to_owned(),
        },
    };
    let dropped = RecordBody::Dropped {
        data: DroppedData {
            hook: "nmspy.example.hook".to_owned(),
            count: 2,
            window: 1,
        },
    };
    let error = RecordBody::Error {
        data: ErrorData {
            message: "probe error".to_owned(),
        },
    };
    let anomaly = RecordBody::Anomaly {
        data: AnomalyData {
            reason: "probe anomaly".to_owned(),
        },
    };
    let missing_field = RecordBody::Marker {
        data: MarkerData { number: 1 },
    };

    vec![
        CounterLine::record(fixed_template(observation)),
        CounterLine::record(fixed_template(skipped)),
        CounterLine::record(fixed_template(dropped)),
        CounterLine::record(fixed_template(error)),
        CounterLine::record(fixed_template(anomaly)),
        CounterLine {
            content: CounterContent::InvalidJson(INVALID_JSON_PREFIX.to_vec()),
            seq: SeqChoice::Auto,
        },
        CounterLine {
            content: CounterContent::MissingField(fixed_template(missing_field), "t"),
            seq: SeqChoice::Auto,
        },
    ]
}

fn counter_line() -> impl Strategy<Value = CounterLine> {
    (
        prop_oneof![
            6 => tail_data_template().prop_map(CounterContent::Record),
            2 => invalid_json_bytes().prop_map(CounterContent::InvalidJson),
            2 => (tail_data_template(), required_field())
                .prop_map(|(template, field)| CounterContent::MissingField(template, field)),
        ],
        seq_choice(),
    )
        .prop_map(|(content, seq)| CounterLine { content, seq })
}

fn counter_case() -> impl Strategy<Value = CounterCase> {
    (
        valid_header_spec(),
        prop::collection::vec(counter_line(), 0..8),
        tail_data_template(),
        invalid_json_bytes(),
    )
        .prop_map(|(header, mut lines, final_template, partial)| {
            lines.extend(required_counter_lines());
            // Sequence 0 is non-increasing after every possible predecessor.
            lines.push(CounterLine {
                content: CounterContent::Record(final_template),
                seq: SeqChoice::Fixed(0),
            });
            CounterCase {
                header,
                lines,
                partial,
            }
        })
}

/// Independent record fold for the counters asserted by Property 6.
fn fold_record_counters(records: &[Record]) -> IntegrityCounters {
    let mut counters = IntegrityCounters::default();
    for record in records {
        match &record.body {
            RecordBody::Error { .. } => counters.errors += 1,
            RecordBody::Anomaly { .. } => counters.anomalies += 1,
            RecordBody::Observation {
                layout_unverified: Some(true),
                ..
            } => counters.layout_unverified += 1,
            RecordBody::SkippedHook { .. } => counters.skipped_hooks += 1,
            RecordBody::Dropped { .. } => counters.dropped += 1,
            _ => {}
        }
    }
    counters
}

fn count_observations(records: &[Record]) -> u64 {
    as_u64(
        records
            .iter()
            .filter(|record| matches!(record.body, RecordBody::Observation { .. }))
            .count(),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 6.2, 6.3, 6.5, 6.8**
    #[test]
    fn corrupt_lines_are_located_and_later_complete_records_survive(
        case in corruption_case()
    ) {
        let complete = case.complete_bytes();
        let expected_records = case.expected_records();
        let mut expected_counters = fold_record_counters(&expected_records);
        expected_counters.malformed = 1;
        let expected_observations = count_observations(&expected_records);

        let mut tail = TailState::new();
        tail.feed_at(&complete, fixed_time());

        let error_line = case.corrupt_index + 2;
        prop_assert_eq!(tail.counters(), &expected_counters);
        prop_assert_eq!(tail.errors().len(), 1);
        let error = &tail.errors()[0];
        prop_assert_eq!(error.line, error_line);
        prop_assert_eq!(error.kind, case.corruption.error_kind());
        prop_assert!(
            error
                .context
                .as_deref()
                .is_some_and(|context| !context.is_empty())
        );
        prop_assert!(error.byte_range.is_some());
        prop_assert_eq!(tail.malformed_errors().count(), 1);

        // Every complete line after the corruption is still parsed and counted.
        prop_assert_eq!(tail.records(), expected_records.as_slice());
        prop_assert_eq!(
            tail.record_entries().last().map(|entry| entry.line),
            Some(case.lines.len() + 1)
        );
        prop_assert_eq!(tail.observed_observations(), expected_observations);
        prop_assert_eq!(
            tail.integrity_at(fixed_time()).observations,
            expected_observations
        );

        // A malformed-looking trailing partial is deferred, not classified.
        let mut partial_tail = TailState::new();
        partial_tail.feed_at(&complete, fixed_time());
        partial_tail.feed_at(&case.partial, fixed_time());
        prop_assert_eq!(partial_tail.pending(), case.partial.as_slice());
        prop_assert_eq!(partial_tail.counters(), &expected_counters);
        prop_assert_eq!(partial_tail.errors(), tail.errors());
        prop_assert_eq!(partial_tail.next_line(), case.lines.len() + 2);

        // Its newline completes the line and classifies it exactly once.
        partial_tail.feed_at(b"\n", fixed_time());
        prop_assert!(partial_tail.pending().is_empty());
        prop_assert_eq!(partial_tail.counters().malformed, 2);
        prop_assert_eq!(partial_tail.counters().out_of_order, 0);
        prop_assert_eq!(partial_tail.records(), expected_records.as_slice());
        let final_error = partial_tail
            .errors()
            .last()
            .expect("the completed partial line is invalid");
        prop_assert_eq!(final_error.line, case.lines.len() + 2);
        prop_assert_eq!(final_error.kind, TailErrorKind::MalformedJson);
    }

    /// **Validates: Requirements 6.2, 6.3, 6.5, 6.8**
    #[test]
    fn first_out_of_order_sequence_reports_line_and_both_values(
        case in out_of_order_case()
    ) {
        let expected_records = case.expected_records();
        let mut expected_counters = fold_record_counters(&expected_records);
        expected_counters.out_of_order = 1;
        let previous = as_u64(case.violation_index);
        let violation_line = case.violation_index + 2;

        let mut tail = TailState::new();
        tail.feed_at(&case.complete_bytes(), fixed_time());

        prop_assert_eq!(tail.counters(), &expected_counters);
        prop_assert_eq!(tail.sequence_violations().len(), 1);
        let violation = tail
            .first_out_of_order()
            .expect("one sequence violation was generated");
        prop_assert_eq!(violation.line, violation_line);
        prop_assert_eq!(violation.previous_seq, previous);
        prop_assert_eq!(violation.found_seq, case.found_seq);
        prop_assert_eq!(violation.previous(), previous);
        prop_assert_eq!(violation.found(), case.found_seq);
        prop_assert!(violation.byte_range.is_some());

        prop_assert_eq!(tail.errors().len(), 1);
        let error = &tail.errors()[0];
        prop_assert_eq!(error.line, violation_line);
        prop_assert_eq!(error.kind, TailErrorKind::OutOfOrderSequence);
        prop_assert!(error.message.contains(&previous.to_string()));
        prop_assert!(error.message.contains(&case.found_seq.to_string()));
        prop_assert!(error.context.is_some());

        prop_assert_eq!(tail.records(), expected_records.as_slice());
        prop_assert_eq!(
            tail.record_entries().last().map(|entry| entry.line),
            Some(case.lines.len() + 1)
        );
        prop_assert_eq!(tail.last_seq(), Some(as_u64(case.lines.len())));
        prop_assert_eq!(
            tail.observed_observations(),
            count_observations(&expected_records)
        );
    }

    /// **Validates: Requirements 6.2, 6.3, 6.5, 6.8**
    #[test]
    fn counters_match_an_independent_fold_and_partials_stay_pending(
        case in counter_case()
    ) {
        let mut expected = fold_counter_lines(&case.lines);
        expected.records.insert(0, header_record(&case.header));
        let mut tail = TailState::new();
        tail.feed_at(&case.complete_bytes(), fixed_time());

        prop_assert_eq!(tail.counters(), &expected.counters);
        prop_assert_eq!(tail.records(), expected.records.as_slice());
        prop_assert_eq!(tail.observed_observations(), expected.observations);
        let integrity = tail.integrity_at(fixed_time());
        prop_assert_eq!(integrity.counters, expected.counters);
        prop_assert_eq!(integrity.observations, expected.observations);
        prop_assert!(integrity.open_or_incomplete);

        // Every malformed line is located with context, while every later
        // complete line is still parsed.
        prop_assert_eq!(
            tail.errors().len(),
            expected.malformed.len() + expected.violations.len()
        );
        prop_assert_eq!(
            tail.malformed_errors().count(),
            expected.malformed.len()
        );
        for (line, kind) in &expected.malformed {
            let error = tail
                .errors()
                .iter()
                .find(|error| error.line == *line)
                .expect("the malformed line has a located error");
            prop_assert_eq!(error.kind, *kind);
            prop_assert!(error.context.is_some());
            prop_assert!(error.byte_range.is_some());
        }

        prop_assert_eq!(
            tail.sequence_violations().len(),
            expected.violations.len()
        );
        for (line, previous, found) in &expected.violations {
            let violation = tail
                .sequence_violations()
                .iter()
                .find(|violation| violation.line == *line)
                .expect("the out-of-order line has a violation");
            prop_assert_eq!(violation.previous_seq, *previous);
            prop_assert_eq!(violation.found_seq, *found);
            let error = tail
                .errors()
                .iter()
                .find(|error| {
                    error.line == *line
                        && error.kind == TailErrorKind::OutOfOrderSequence
                })
                .expect("the out-of-order line has an integrity error");
            prop_assert!(error.message.contains(&previous.to_string()));
            prop_assert!(error.message.contains(&found.to_string()));
        }
        if let Some((line, previous, found)) = expected.violations.first() {
            let first = tail
                .first_out_of_order()
                .expect("the generated stream has a violation");
            prop_assert_eq!(first.line, *line);
            prop_assert_eq!(first.previous_seq, *previous);
            prop_assert_eq!(first.found_seq, *found);
        }

        // The Requirement 6.8 details are exact folds over the records.
        prop_assert_eq!(
            as_u64(tail.error_records().len()),
            expected.counters.errors
        );
        prop_assert_eq!(
            as_u64(tail.anomaly_records().len()),
            expected.counters.anomalies
        );
        prop_assert_eq!(
            as_u64(tail.layout_unverified_records().len()),
            expected.counters.layout_unverified
        );
        prop_assert_eq!(
            as_u64(tail.skipped_hooks().len()),
            expected.counters.skipped_hooks
        );
        prop_assert_eq!(
            as_u64(tail.dropped_records().len()),
            expected.counters.dropped
        );
        prop_assert!(expected.counters.errors >= 1);
        prop_assert!(expected.counters.anomalies >= 1);
        prop_assert!(expected.counters.layout_unverified >= 1);
        prop_assert!(expected.counters.skipped_hooks >= 1);
        prop_assert!(expected.counters.dropped >= 1);
        prop_assert!(expected.counters.malformed >= 2);
        prop_assert!(expected.counters.out_of_order >= 1);

        // The final valid line follows the malformed lines and survives.
        prop_assert_eq!(tail.records().last(), expected.records.last());

        // The trailing partial stays pending without changing counters.
        let counters_before = *tail.counters();
        let error_count_before = tail.errors().len();
        let record_count_before = tail.records().len();
        tail.feed_at(&case.partial, fixed_time());
        prop_assert_eq!(tail.pending(), case.partial.as_slice());
        prop_assert_eq!(*tail.counters(), counters_before);
        prop_assert_eq!(tail.errors().len(), error_count_before);
        prop_assert_eq!(tail.records().len(), record_count_before);
        prop_assert_eq!(tail.next_line(), case.lines.len() + 2);

        // Completing it adds exactly one malformed line and no record.
        tail.feed_at(b"\n", fixed_time());
        prop_assert!(tail.pending().is_empty());
        prop_assert_eq!(
            tail.counters().malformed,
            counters_before.malformed + 1
        );
        prop_assert_eq!(
            tail.counters().out_of_order,
            counters_before.out_of_order
        );
        prop_assert_eq!(tail.records().len(), record_count_before);
        let error = tail
            .errors()
            .last()
            .expect("the completed partial line is invalid");
        prop_assert_eq!(error.line, case.lines.len() + 2);
        prop_assert_eq!(error.kind, TailErrorKind::MalformedJson);
    }
}
// Feature: probe-session-companion, Property 7: Close, truncation, and replacement states preserve evidence honestly

/// A generated log with an optional valid close and records that follow it.
/// The sequence numbers are contiguous from header 0, so every data line is
/// otherwise valid and the first close is the authoritative one.
#[derive(Debug, Clone)]
struct CloseCase {
    header: HeaderSpec,
    before_close: Vec<RecordTemplate>,
    close: Option<CloseSpec>,
    after_close: Vec<RecordTemplate>,
}

impl CloseCase {
    fn close_line(&self) -> Option<usize> {
        self.close
            .as_ref()
            .map(|_| self.before_close.len().saturating_add(2))
    }

    fn close_seq(&self) -> Option<u64> {
        self.close
            .as_ref()
            .map(|_| as_u64(self.before_close.len()).saturating_add(1))
    }

    fn observations_before_close(&self) -> u64 {
        as_u64(
            self.before_close
                .iter()
                .filter(|template| matches!(&template.body, RecordBody::Observation { .. }))
                .count(),
        )
    }

    fn observations_after_close(&self) -> u64 {
        as_u64(
            self.after_close
                .iter()
                .filter(|template| matches!(&template.body, RecordBody::Observation { .. }))
                .count(),
        )
    }

    fn expected_records(&self) -> Vec<Record> {
        let mut records = vec![header_record(&self.header)];
        let mut seq = 1_u64;
        for template in &self.before_close {
            records.push(template.to_record(seq));
            seq = seq.saturating_add(1);
        }
        if let Some(close) = &self.close {
            records.push(Record {
                seq,
                t: close.t.clone(),
                probe: "session".to_owned(),
                body: RecordBody::Close {
                    ended_at: close.ended_at.clone(),
                    observation_count: close.observation_count,
                },
            });
            seq = seq.saturating_add(1);
            for template in &self.after_close {
                records.push(template.to_record(seq));
                seq = seq.saturating_add(1);
            }
        }
        records
    }

    fn next_sequence(&self) -> u64 {
        as_u64(self.expected_records().len())
    }

    fn render(&self) -> Vec<u8> {
        let mut bytes = self.header.to_bytes();
        bytes.extend_from_slice(self.header.ending.bytes());
        for record in self.expected_records().iter().skip(1) {
            bytes.extend_from_slice(
                &serde_json::to_vec(record).expect("generated log record serializes"),
            );
            bytes.push(b'\n');
        }
        bytes
    }
}

fn open_case() -> impl Strategy<Value = CloseCase> {
    (
        valid_header_spec(),
        prop::collection::vec(tail_data_template(), 0..8),
    )
        .prop_map(|(header, before_close)| CloseCase {
            header,
            before_close,
            close: None,
            after_close: Vec::new(),
        })
}

fn close_case() -> impl Strategy<Value = CloseCase> {
    (
        valid_header_spec(),
        prop::collection::vec(tail_data_template(), 0..8),
        prop::option::of((
            close_spec(),
            prop::collection::vec(tail_data_template(), 0..4),
        )),
    )
        .prop_map(|(header, before_close, closed)| {
            let (close, after_close) = closed.unzip();
            CloseCase {
                header,
                before_close,
                close,
                after_close: after_close.unwrap_or_default(),
            }
        })
}

fn file_identity() -> impl Strategy<Value = FileIdentity> {
    (any::<u64>(), any::<u64>())
        .prop_map(|(volume, file_index)| FileIdentity::new(volume, file_index))
}

#[derive(Debug, Clone, Copy)]
enum DiscontinuityKind {
    Shrunk,
    Replaced,
    Unreadable,
}

#[derive(Debug, Clone)]
enum Discontinuity {
    Shrunk { fraction: u8 },
    Replaced { new_identity: FileIdentity },
    Unreadable,
}

#[derive(Debug, Clone)]
struct DiscontinuityCase {
    stream: CloseCase,
    pending: Vec<u8>,
    old_identity: FileIdentity,
    discontinuity: Discontinuity,
    continuation: Vec<RecordTemplate>,
}

fn discontinuity_kind() -> impl Strategy<Value = DiscontinuityKind> {
    prop::sample::select(&[
        DiscontinuityKind::Shrunk,
        DiscontinuityKind::Replaced,
        DiscontinuityKind::Unreadable,
    ])
}

fn discontinuity_case() -> impl Strategy<Value = DiscontinuityCase> {
    (
        close_case(),
        invalid_json_bytes(),
        file_identity(),
        discontinuity_kind(),
        any::<u8>(),
        file_identity(),
        prop::collection::vec(tail_data_template(), 1..4),
    )
        .prop_map(
            |(stream, pending, old_identity, kind, fraction, mut new_identity, continuation)| {
                if new_identity == old_identity {
                    new_identity = FileIdentity::new(
                        new_identity.volume,
                        new_identity.file_index.wrapping_add(1),
                    );
                }
                let discontinuity = match kind {
                    DiscontinuityKind::Shrunk => Discontinuity::Shrunk { fraction },
                    DiscontinuityKind::Replaced => Discontinuity::Replaced { new_identity },
                    DiscontinuityKind::Unreadable => Discontinuity::Unreadable,
                };
                DiscontinuityCase {
                    stream,
                    pending,
                    old_identity,
                    discontinuity,
                    continuation,
                }
            },
        )
}

#[derive(Debug, Clone)]
struct PausedCase {
    stream: CloseCase,
    extra: Vec<RecordTemplate>,
    stale_after_ms: u64,
}

fn paused_case() -> impl Strategy<Value = PausedCase> {
    (
        open_case(),
        prop::collection::vec(tail_data_template(), 1..4),
        1_u64..60_000,
    )
        .prop_map(|(stream, extra, stale_after_ms)| PausedCase {
            stream,
            extra,
            stale_after_ms,
        })
}

#[derive(Debug, Clone, PartialEq)]
struct CapturedEvidence {
    records: Vec<Record>,
    entries: Vec<RecordEntry>,
    errors: Vec<TailError>,
    sequence_violations: Vec<SequenceViolation>,
    anomalies: Vec<TailAnomaly>,
    counters: IntegrityCounters,
    last_seq: Option<u64>,
    close: Option<CloseInfo>,
    closes: Vec<CloseInfo>,
    observed_observations: u64,
    evidence_keys: BTreeSet<EvidenceKey>,
    evidence_records: Vec<Record>,
}

impl CapturedEvidence {
    fn capture(state: &TailState) -> Self {
        Self {
            records: state.records().to_vec(),
            entries: state.record_entries().to_vec(),
            errors: state.errors().to_vec(),
            sequence_violations: state.sequence_violations().to_vec(),
            anomalies: state.anomalies().to_vec(),
            counters: *state.counters(),
            last_seq: state.last_seq(),
            close: state.close().cloned(),
            closes: state.closes().to_vec(),
            observed_observations: state.observed_observations(),
            evidence_keys: state.evidence_keys().clone(),
            evidence_records: state.evidence_records(),
        }
    }
}

fn render_data_records(templates: &[RecordTemplate], first_seq: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (index, template) in templates.iter().enumerate() {
        let seq = first_seq.saturating_add(as_u64(index));
        bytes.extend_from_slice(&template.to_bytes(seq));
        bytes.push(b'\n');
    }
    bytes
}

fn assert_affected_ranges(tail: &TailState, info: &TruncationInfo) -> Result<(), TestCaseError> {
    prop_assert!(!info.line_ranges.is_empty());
    prop_assert_eq!(tail.affected_line_ranges(), info.line_ranges.as_slice());
    for range in &info.line_ranges {
        prop_assert!(range.start_line >= 1);
        prop_assert!(range.end_line >= range.start_line);
        prop_assert!(!range.reason.is_empty());
    }
    let expected_byte_ranges: Vec<ByteRange> = info.byte_range.into_iter().collect();
    prop_assert_eq!(tail.affected_byte_ranges(), expected_byte_ranges.as_slice());
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 6.6, 6.7, 6.9, 6.10, 10.5, 15.3**
    #[test]
    fn close_state_is_honest_and_records_after_close_remain_anomalies(
        case in close_case()
    ) {
        let bytes = case.render();
        let mut tail = TailState::new();
        let events = tail.feed_at(&bytes, fixed_time());
        let expected_records = case.expected_records();
        let before_close_records: Vec<Record> = expected_records
            .iter()
            .take(case.before_close.len().saturating_add(1))
            .cloned()
            .collect();

        prop_assert_eq!(tail.records(), expected_records.as_slice());
        prop_assert_eq!(
            tail.observed_observations(),
            count_observations(&expected_records)
        );

        if let Some(close_spec) = &case.close {
            let close_line = case.close_line().expect("closed case has a close line");
            let close_seq = case.close_seq().expect("closed case has a close sequence");
            let expected_close = CloseInfo {
                line: close_line,
                seq: close_seq,
                t: close_spec.t.clone(),
                ended_at: close_spec.ended_at.clone(),
                observation_count: close_spec.observation_count,
                observed_observations: case.observations_before_close(),
            };
            let expected_before_close = count_observations(&before_close_records);
            prop_assert_eq!(expected_close.observed_observations, expected_before_close);

            prop_assert!(tail.closed());
            prop_assert_eq!(tail.close(), Some(&expected_close));
            prop_assert_eq!(tail.closes(), std::slice::from_ref(&expected_close));
            prop_assert_eq!(tail.ended_at(), Some(close_spec.ended_at.as_str()));
            prop_assert_eq!(
                tail.close_observation_count(),
                Some(close_spec.observation_count)
            );
            prop_assert!(!tail.open_or_incomplete());
            prop_assert!(!tail.integrity_at(fixed_time()).open_or_incomplete);
            prop_assert_eq!(tail.status_at(fixed_time()), TailStatus::Closed);

            let close_events: Vec<&CloseInfo> = events
                .iter()
                .filter_map(|event| match event {
                    TailEvent::Close(close) => Some(close),
                    _ => None,
                })
                .collect();
            prop_assert_eq!(close_events, vec![&expected_close]);

            for entry in tail.record_entries() {
                prop_assert_eq!(entry.after_close, entry.line > close_line);
            }
            let post_close_anomalies: Vec<&TailAnomaly> = tail
                .anomalies()
                .iter()
                .filter(|anomaly| anomaly.kind == AnomalyKind::RecordAfterClose)
                .collect();
            prop_assert_eq!(post_close_anomalies.len(), case.after_close.len());
            for (index, anomaly) in post_close_anomalies.iter().enumerate() {
                prop_assert_eq!(
                    anomaly.line,
                    Some(close_line.saturating_add(index).saturating_add(1))
                );
                prop_assert!(anomaly.byte_range.is_some());
            }
            prop_assert_eq!(
                tail.observed_observations(),
                case.observations_before_close()
                    .saturating_add(case.observations_after_close())
            );
        } else {
            prop_assert!(!tail.closed());
            prop_assert_eq!(tail.close(), None);
            prop_assert!(tail.closes().is_empty());
            prop_assert_eq!(tail.ended_at(), None);
            prop_assert_eq!(tail.close_observation_count(), None);
            prop_assert!(tail.open_or_incomplete());
            prop_assert!(!tail.is_complete());
            prop_assert_eq!(tail.status_at(fixed_time()), TailStatus::Live);
            let integrity = tail.integrity_at(fixed_time());
            prop_assert!(integrity.open_or_incomplete);
            prop_assert!(!integrity.complete);
            prop_assert_eq!(integrity.close, None);
            prop_assert!(!events
                .iter()
                .any(|event| matches!(event, TailEvent::Close(_))));
        }

        let report = tail.status_report_at(fixed_time());
        prop_assert!(!report.text.is_empty());
        prop_assert_eq!(report.last_update, Some(FIXED_TIME_TEXT.to_owned()));
        prop_assert_eq!(report.last_update_unix_ms, Some(FIXED_UNIX_MS));
    }

    /// **Validates: Requirements 6.6, 6.7, 6.9, 6.10, 10.5, 15.3**
    #[test]
    #[allow(clippy::too_many_lines)]
    fn discontinuity_stops_continuous_updates_and_rescan_deduplicates(
        case in discontinuity_case()
    ) {
        let original = case.stream.render();
        let mut tail = TailState::new();
        tail.feed_at(&original, fixed_time());
        tail.feed_at(&case.pending, TailTime::new(FIXED_UNIX_MS + 1, "pending"));
        prop_assert_eq!(tail.pending(), case.pending.as_slice());

        let read_offset = tail.read_offset();
        prop_assert!(read_offset > 0);
        let initial = tail.observe_file_at(
            TailTime::new(FIXED_UNIX_MS + 2, "observed"),
            &FileObservation::new(case.old_identity.clone(), read_offset),
        );
        prop_assert!(initial.is_empty());

        let captured_before = CapturedEvidence::capture(&tail);
        let truncation_events = match &case.discontinuity {
            Discontinuity::Shrunk { fraction } => {
                let new_length = u64::from(*fraction) % read_offset;
                tail.observe_file_at(
                    TailTime::new(FIXED_UNIX_MS + 3, "shrunk"),
                    &FileObservation::new(case.old_identity.clone(), new_length),
                )
            }
            Discontinuity::Replaced { new_identity } => tail.observe_file_at(
                TailTime::new(FIXED_UNIX_MS + 3, "replaced"),
                &FileObservation::new(new_identity.clone(), read_offset / 2),
            ),
            Discontinuity::Unreadable => tail.observe_file_at(
                TailTime::new(FIXED_UNIX_MS + 3, "unreadable"),
                &FileObservation::unreadable(Some(case.old_identity.clone())),
            ),
        };

        prop_assert_eq!(truncation_events.len(), 1);
        let info = match &truncation_events[0] {
            TailEvent::Truncated(info) => info,
            other => {
                return Err(TestCaseError::fail(format!(
                    "expected a truncation event, got {other:?}"
                )));
            }
        };
        prop_assert_eq!(tail.truncation(), Some(info));
        prop_assert!(!tail.is_continuous());
        prop_assert!(!tail.is_complete());
        prop_assert!(!tail.open_or_incomplete());
        prop_assert_eq!(tail.status_at(FIXED_UNIX_MS + 4), TailStatus::Truncated);
        prop_assert!(tail.pending().is_empty());
        prop_assert_eq!(tail.read_offset(), read_offset);
        prop_assert_eq!(info.previous_offset, read_offset);
        prop_assert_eq!(info.generation, 0);
        prop_assert_eq!(
            info.previous_identity.clone(),
            Some(case.old_identity.clone())
        );
        prop_assert!(!info.message.is_empty());
        prop_assert_eq!(
            CapturedEvidence::capture(&tail),
            captured_before.clone()
        );

        match &case.discontinuity {
            Discontinuity::Shrunk { .. } => {
                prop_assert_eq!(info.reason, TruncationReason::Shrunk);
                prop_assert_eq!(
                    info.byte_range,
                    Some(ByteRange::new(
                        info.new_length.expect("shrink reports its new length"),
                        read_offset,
                    ))
                );
                prop_assert!(info.new_length.is_some_and(|length| length < read_offset));
                prop_assert_eq!(info.new_identity.clone(), None);
            }
            Discontinuity::Replaced { new_identity } => {
                prop_assert_eq!(info.reason, TruncationReason::Replaced);
                prop_assert_eq!(info.new_length, None);
                prop_assert_eq!(info.new_identity.clone(), Some(new_identity.clone()));
                prop_assert_eq!(
                    info.byte_range,
                    Some(ByteRange::new(0, read_offset))
                );
                prop_assert!(info.message.contains("replaced"));
            }
            Discontinuity::Unreadable => {
                prop_assert_eq!(info.reason, TruncationReason::Unreadable);
                prop_assert_eq!(info.new_length, None);
                prop_assert_eq!(info.new_identity.clone(), None);
                prop_assert_eq!(info.byte_range, None);
                prop_assert!(info.message.contains("unreadable"));
            }
        }
        assert_affected_ranges(&tail, info)?;
        let report = tail.status_report_at(FIXED_UNIX_MS + 4);
        prop_assert_eq!(report.status, TailStatus::Truncated);
        prop_assert_eq!(report.text, info.message.clone());

        // New bytes cannot be appended to the stopped generation.
        let extra = render_data_records(&case.continuation, case.stream.next_sequence());
        prop_assert!(tail
            .feed_at(&extra, TailTime::new(FIXED_UNIX_MS + 5, "rejected"))
            .is_empty());
        prop_assert!(tail
            .observe_file_at(
                TailTime::new(FIXED_UNIX_MS + 5, "rejected"),
                &FileObservation::new(case.old_identity.clone(), read_offset),
            )
            .is_empty());
        prop_assert_eq!(CapturedEvidence::capture(&tail), captured_before.clone());

        // A user rescan starts a new generation while preserving the old one.
        let records_before = captured_before.records.clone();
        let keys_before: Vec<EvidenceKey> = records_before
            .iter()
            .map(|record| tail.evidence_key("", record))
            .collect();
        let evidence_before = captured_before.evidence_records.clone();
        prop_assert_eq!(&evidence_before, &records_before);
        let close_before = captured_before.close.clone();
        let counters_before = captured_before.counters;
        let truncation_before = tail.truncation().cloned();
        let rescan_identity = match &case.discontinuity {
            Discontinuity::Replaced { new_identity } => new_identity.clone(),
            Discontinuity::Shrunk { .. } | Discontinuity::Unreadable => {
                case.old_identity.clone()
            }
        };
        let rescan_events = tail.rescan_with_identity(
            TailTime::new(FIXED_UNIX_MS + 6, "rescanned"),
            Some(rescan_identity),
        );
        prop_assert_eq!(rescan_events, vec![TailEvent::Rescan { generation: 1 }]);
        prop_assert_eq!(tail.generation(), 1);
        prop_assert!(tail.records().is_empty());
        prop_assert!(tail.record_entries().is_empty());
        prop_assert!(!tail.closed());
        prop_assert_eq!(tail.close(), None);
        prop_assert_eq!(tail.observed_observations(), 0);
        prop_assert_eq!(tail.status_at(FIXED_UNIX_MS + 6), TailStatus::Waiting);
        prop_assert!(tail.is_continuous());
        prop_assert_eq!(tail.evidence_keys(), &captured_before.evidence_keys);
        prop_assert_eq!(tail.evidence_records(), evidence_before.clone());

        prop_assert_eq!(tail.preserved_generations().len(), 1);
        let preserved = &tail.preserved_generations()[0];
        prop_assert_eq!(preserved.generation, 0);
        prop_assert_eq!(&preserved.records, &records_before);
        prop_assert_eq!(&preserved.record_keys, &keys_before);
        prop_assert_eq!(&preserved.close, &close_before);
        prop_assert_eq!(preserved.counters, counters_before);
        prop_assert_eq!(&preserved.truncation, &truncation_before);

        // Re-feeding overlapping records deduplicates them; genuinely new
        // sequence numbers extend the evidence set in the new generation.
        let extra_records: Vec<Record> = case
            .continuation
            .iter()
            .enumerate()
            .map(|(index, template)| {
                template.to_record(
                    case.stream
                        .next_sequence()
                        .saturating_add(as_u64(index)),
                )
            })
            .collect();
        let mut replacement = original;
        replacement.extend_from_slice(&extra);
        tail.feed_at(
            &replacement,
            TailTime::new(FIXED_UNIX_MS + 7, "replacement"),
        );

        let mut expected_current = case.stream.expected_records();
        expected_current.extend(extra_records.iter().cloned());
        prop_assert_eq!(tail.records(), expected_current.as_slice());
        prop_assert!(tail
            .record_entries()
            .iter()
            .all(|entry| entry.generation == 1));
        prop_assert_eq!(tail.closed(), case.stream.close.is_some());

        let mut expected_keys = captured_before.evidence_keys.clone();
        for record in &extra_records {
            expected_keys.insert(tail.evidence_key("", record));
        }
        prop_assert_eq!(tail.evidence_keys(), &expected_keys);
        prop_assert_eq!(
            tail.evidence_keys().len(),
            captured_before.evidence_keys.len() + extra_records.len()
        );
        let mut expected_evidence = evidence_before;
        expected_evidence.extend(extra_records);
        prop_assert_eq!(tail.evidence_records(), expected_evidence);
        prop_assert_eq!(tail.preserved_generations().len(), 1);
    }

    /// **Validates: Requirements 6.6, 6.7, 6.9, 6.10, 10.5, 15.3**
    #[test]
    fn pausing_holds_the_display_state_without_losing_new_records(
        case in paused_case()
    ) {
        let original = case.stream.render();
        let extra_bytes = render_data_records(&case.extra, case.stream.next_sequence());
        let mut tail = TailState::with_config(TailConfig::new(case.stale_after_ms));
        tail.feed_at(&original, fixed_time());
        tail.pause();

        prop_assert!(tail.is_paused());
        prop_assert_eq!(tail.status_at(fixed_time()), TailStatus::Paused);
        let paused_report = tail.status_report_at(fixed_time());
        prop_assert_eq!(paused_report.status, TailStatus::Paused);
        prop_assert_eq!(paused_report.text, TailStatus::Paused.text());
        prop_assert_eq!(
            paused_report.last_update,
            Some(FIXED_TIME_TEXT.to_owned())
        );

        let later = TailTime::new(FIXED_UNIX_MS + 1, "2026-01-01T00:00:00.001Z");
        let events = tail.feed_at(&extra_bytes, later.clone());
        prop_assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, TailEvent::Record { .. }))
                .count(),
            case.extra.len()
        );
        let mut expected_records = case.stream.expected_records();
        expected_records.extend(case.extra.iter().enumerate().map(
            |(index, template)| {
                template.to_record(
                    case.stream
                        .next_sequence()
                        .saturating_add(as_u64(index)),
                )
            },
        ));
        prop_assert_eq!(tail.records(), expected_records.as_slice());
        prop_assert!(tail.is_paused());
        prop_assert_eq!(tail.status_at(later.clone()), TailStatus::Paused);
        prop_assert_eq!(
            tail.status_report_at(later.clone()).last_update,
            later.text.clone()
        );
        prop_assert!(tail.open_or_incomplete());
        prop_assert!(!tail.is_complete());

        tail.resume();
        prop_assert!(!tail.is_paused());
        prop_assert_eq!(tail.status_at(later.clone()), TailStatus::Live);
        prop_assert_eq!(tail.records(), expected_records.as_slice());
    }
}
