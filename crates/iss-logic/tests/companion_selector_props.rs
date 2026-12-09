// Feature: probe-session-companion, Property 2: Selector evaluation equals the reference filter
//! Property 2: Selector evaluation equals the reference filter
//!
//! **Validates: Requirements 3.1, 3.3, 7.1, 7.3**
//!
//! Generated record streams and valid selectors are evaluated by both the
//! production selector implementation and an independent JSON-value reference
//! filter. The reference model intentionally works from serialized records and
//! its own grouping keys rather than calling the production matching helpers.

use std::collections::BTreeMap;

use iss_logic::companion_checklist::{
    ChecklistStep, FieldSource, FieldType, MatchRule, ObservationSpec, Phase, RECORD_KINDS,
    Selector, SelectorGroup, StepField,
};
use iss_logic::companion_selector::{
    CandidateResolution, ExpectedObservation, LabelAssociationFailure, MarkerObservation,
    MarkerReference, MarkerSelection, NONE_OBSERVED, ObservationAnomalyKind,
    ObservationAvailability, ObservationRecord, ObservationReference, ResolvedGroup,
    ResolvedRecord, associate_candidate_index, associate_label, associate_label_target,
    expected_id_anomaly, expected_observations, latest, latest_marker, latest_marker_availability,
    latest_marker_reference, latest_observations, latest_reference, latest_reference_with_marker,
    latest_snapshot, latest_snapshot_availability, latest_snapshot_reference, latest_with_marker,
    marker_interval_sequences, marker_snapshot_anomalies, plausible_candidates, plausible_for_step,
    resolve, resolve_plausible_candidates, resolve_references, resolve_references_with_marker,
    resolve_with_marker, validate_selector,
};
use iss_logic::session_log::{Record, RecordBody};
use proptest::prelude::*;
use serde_json::{Map, Number, Value, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const SELECTOR_ID: &str = "generated_selector";
const KNOWN_PROBES: [&str; 6] = [
    "inventory_layout",
    "reach_watch",
    "take_trace",
    "picker_scroll",
    "item_names",
    "entry_points",
];

#[derive(Debug, Clone)]
struct RawRecord {
    t: String,
    probe: String,
    body: RecordBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkerPick {
    Latest,
    Sequence,
    Number,
}

#[derive(Debug, Clone)]
struct Scenario {
    records: Vec<Record>,
    selector: Selector,
    target_probe: String,
    marker_pick: MarkerPick,
    marker_pick_index: usize,
}

impl Scenario {
    /// Pick an existing in-scope Marker for `marker-interval` resolution.
    /// Non-marker-interval grouping modes ignore this selection.
    fn marker_selection(&self) -> MarkerSelection {
        let probe_filter = self.selector.probe.as_deref();
        let markers = self
            .records
            .iter()
            .filter(|record| matches!(record.body, RecordBody::Marker { .. }))
            .filter(|record| match probe_filter {
                Some(probe) => record.probe == probe,
                None => record.probe == self.target_probe,
            })
            .collect::<Vec<_>>();
        let Some(marker) = markers.get(self.marker_pick_index % markers.len().max(1)) else {
            return MarkerSelection::Latest;
        };
        match self.marker_pick {
            MarkerPick::Latest => MarkerSelection::Latest,
            MarkerPick::Sequence => MarkerSelection::Sequence(marker.seq),
            MarkerPick::Number => match &marker.body {
                RecordBody::Marker { data } => MarkerSelection::Number(data.number),
                _ => MarkerSelection::Latest,
            },
        }
    }
}

fn timestamp() -> impl Strategy<Value = String> {
    (0u32..24, 0u32..60, 0u32..60, 0u32..1_000).prop_map(|(hour, minute, second, millis)| {
        format!("2026-12-06T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    })
}

fn short_text() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9 _./+-]{0,24}"
}

fn probe_name() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => prop::sample::select(&KNOWN_PROBES).prop_map(str::to_owned),
        1 => "[a-z][a-z0-9_]{0,12}",
    ]
}

fn session_id() -> impl Strategy<Value = String> {
    "[a-z0-9][a-z0-9_.-]{0,24}"
}

fn scalar() -> impl Strategy<Value = Value> {
    prop_oneof![
        1 => Just(Value::Null),
        2 => any::<bool>().prop_map(Value::Bool),
        3 => (-8i64..=8).prop_map(|value| json!(value)),
        2 => (-32i32..=32).prop_map(|value| json!(f64::from(value) / 4.0)),
        3 => prop::sample::select(&["alpha", "beta", "sample", "snapshot-complete", "x"])
            .prop_map(|value| Value::String((*value).to_owned())),
    ]
}

fn observation_data() -> impl Strategy<Value = Map<String, Value>> {
    (
        prop::sample::select(&["snapshot-complete", "sample", "window", "call", "other"]),
        scalar(),
        -5i64..=5,
        -5i64..=5,
        prop::option::of(0u64..=20),
        any::<bool>(),
        0u64..=20,
    )
        .prop_map(
            |(record, value, window, sample, snapshot, flag, sequence)| {
                let mut data = Map::new();
                data.insert("record".to_owned(), Value::String((*record).to_owned()));
                data.insert("value".to_owned(), value.clone());
                data.insert("window".to_owned(), json!(window));
                data.insert("sample".to_owned(), json!(sample));
                data.insert(
                    "nested".to_owned(),
                    json!({
                        "alpha": sample,
                        "beta": flag,
                        "gamma": value,
                    }),
                );
                // Exercise RFC 6901 escaping in both pointer generation and
                // the independent reference lookup.
                data.insert("slash/key~name".to_owned(), json!(sequence));
                if let Some(snapshot) = snapshot {
                    data.insert("snapshot".to_owned(), json!(snapshot));
                }
                data
            },
        )
}

#[allow(clippy::too_many_lines)]
fn raw_for_kind(kind: &'static str) -> BoxedStrategy<RawRecord> {
    match kind {
        "header" => (
            timestamp(),
            session_id(),
            short_text(),
            short_text(),
            short_text(),
            any::<bool>(),
            prop::collection::vec(probe_name(), 0..=3),
            timestamp(),
        )
            .prop_map(
                |(t, session_id, game_build, nmspy, pymhf, build_mismatch, probes, started_at)| {
                    RawRecord {
                        t,
                        probe: "session".to_owned(),
                        body: RecordBody::Header {
                            schema: 1,
                            session_id,
                            game_build,
                            nmspy,
                            pymhf,
                            build_mismatch,
                            probes,
                            started_at,
                        },
                    }
                },
            )
            .boxed(),
        "observation" => (
            timestamp(),
            probe_name(),
            observation_data(),
            prop::option::of(any::<bool>()),
            prop::option::of(any::<u64>()),
            prop::option::of(any::<bool>()),
            prop::option::of(0u64..=20),
        )
            .prop_map(
                |(t, probe, data, layout_unverified, thread, on_game_thread, marker)| RawRecord {
                    t,
                    probe,
                    body: RecordBody::Observation {
                        data,
                        layout_unverified,
                        thread,
                        on_game_thread,
                        marker,
                    },
                },
            )
            .boxed(),
        "marker" => (timestamp(), probe_name(), 0u64..=20)
            .prop_map(|(t, probe, number)| RawRecord {
                t,
                probe,
                body: RecordBody::Marker {
                    data: iss_logic::session_log::MarkerData { number },
                },
            })
            .boxed(),
        "anomaly" => (timestamp(), probe_name(), short_text())
            .prop_map(|(t, probe, reason)| RawRecord {
                t,
                probe,
                body: RecordBody::Anomaly {
                    data: iss_logic::session_log::AnomalyData { reason },
                },
            })
            .boxed(),
        "error" => (timestamp(), probe_name(), short_text())
            .prop_map(|(t, probe, message)| RawRecord {
                t,
                probe,
                body: RecordBody::Error {
                    data: iss_logic::session_log::ErrorData { message },
                },
            })
            .boxed(),
        "exception" => (timestamp(), probe_name(), short_text(), short_text())
            .prop_map(|(t, probe, hook, traceback)| RawRecord {
                t,
                probe,
                body: RecordBody::Exception {
                    data: iss_logic::session_log::ExceptionData { hook, traceback },
                },
            })
            .boxed(),
        "skipped-hook" => (timestamp(), probe_name(), short_text(), short_text())
            .prop_map(|(t, probe, hook, reason)| RawRecord {
                t,
                probe,
                body: RecordBody::SkippedHook {
                    data: iss_logic::session_log::SkippedHookData { hook, reason },
                },
            })
            .boxed(),
        "overlap" => (
            timestamp(),
            probe_name(),
            short_text(),
            prop::collection::vec(short_text(), 0..=3),
        )
            .prop_map(|(t, probe, hook, owners)| RawRecord {
                t,
                probe,
                body: RecordBody::Overlap {
                    data: iss_logic::session_log::OverlapData { hook, owners },
                },
            })
            .boxed(),
        "dropped" => (
            timestamp(),
            probe_name(),
            short_text(),
            0u64..=50,
            0u64..=50,
        )
            .prop_map(|(t, probe, hook, count, window)| RawRecord {
                t,
                probe,
                body: RecordBody::Dropped {
                    data: iss_logic::session_log::DroppedData {
                        hook,
                        count,
                        window,
                    },
                },
            })
            .boxed(),
        "close" => (timestamp(), short_text(), 0u64..=100)
            .prop_map(|(t, ended_at, observation_count)| RawRecord {
                t,
                probe: "session".to_owned(),
                body: RecordBody::Close {
                    ended_at,
                    observation_count,
                },
            })
            .boxed(),
        _ => unreachable!("RECORD_KINDS contains only known record kinds"),
    }
}

fn any_raw_record() -> BoxedStrategy<RawRecord> {
    prop::sample::select(&RECORD_KINDS)
        .prop_flat_map(raw_for_kind)
        .boxed()
}

fn any_kind() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&RECORD_KINDS)
}

fn non_marker_kind() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&[
        "header",
        "observation",
        "anomaly",
        "error",
        "exception",
        "skipped-hook",
        "overlap",
        "dropped",
        "close",
    ])
}

fn group_mode() -> impl Strategy<Value = SelectorGroup> {
    prop::sample::select(&[
        SelectorGroup::None,
        SelectorGroup::MarkerInterval,
        SelectorGroup::Field,
    ])
}

fn records_for_kind(kind: &'static str) -> impl Strategy<Value = (Vec<Record>, usize)> {
    let header = raw_for_kind("header");
    let target = raw_for_kind(kind);
    let middle = prop::collection::vec(any_raw_record(), 0..=12);

    (header, middle, target).prop_map(move |(header, middle, generated_target)| {
        let mut raw_records = vec![header];
        raw_records.extend(middle);

        let target_index = if kind == "header" {
            0
        } else {
            raw_records.push(generated_target);
            raw_records.len() - 1
        };

        let records = raw_records
            .into_iter()
            .enumerate()
            .map(|(index, raw)| Record {
                seq: u64::try_from(index).unwrap_or(u64::MAX),
                t: raw.t,
                probe: raw.probe,
                body: raw.body,
            })
            .collect();
        (records, target_index)
    })
}

/// Collect every RFC 6901 pointer and its value, including the empty root
/// pointer and object/array paths used by existence rules and grouping.
fn pointer_values(value: &Value) -> Vec<(String, Value)> {
    fn visit(value: &Value, pointer: &str, output: &mut Vec<(String, Value)>) {
        output.push((pointer.to_owned(), value.clone()));
        match value {
            Value::Object(object) => {
                for (key, child) in object {
                    let escaped = key.replace('~', "~0").replace('/', "~1");
                    visit(child, &format!("{pointer}/{escaped}"), output);
                }
            }
            Value::Array(array) => {
                for (index, child) in array.iter().enumerate() {
                    visit(child, &format!("{pointer}/{index}"), output);
                }
            }
            _ => {}
        }
    }

    let mut output = Vec::new();
    visit(value, "", &mut output);
    output
}

fn is_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

/// Convert a JSON scalar to the TOML literal used by selector equality. Null
/// has no TOML literal and can therefore only be tested with `exists = true`.
fn toml_literal(value: &Value) -> Option<toml::Value> {
    match value {
        Value::String(value) => Some(toml::Value::String(value.clone())),
        Value::Bool(value) => Some(toml::Value::Boolean(*value)),
        Value::Number(number) if number.is_f64() => number
            .as_f64()
            .filter(|value| value.is_finite())
            .map(toml::Value::Float),
        Value::Number(number) => number.as_i64().map(toml::Value::Integer),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

fn match_rules_for(
    candidate_pointers: Vec<String>,
    target_value: Value,
) -> BoxedStrategy<Vec<MatchRule>> {
    if candidate_pointers.is_empty() {
        return Just(Vec::new()).boxed();
    }

    let count = prop::sample::select(&[0usize, 1, 2, 3]);
    count
        .prop_flat_map(move |count| {
            prop::collection::btree_set(
                prop::sample::select(candidate_pointers.clone()),
                count..=count,
            )
            .prop_flat_map({
                let target_value = target_value.clone();
                move |pointers| {
                    let options = pointers
                        .iter()
                        .map(|pointer| {
                            let mut choices = vec![MatchRule {
                                pointer: pointer.clone(),
                                equals: None,
                                exists: Some(true),
                            }];
                            if let Some(literal) =
                                target_value.pointer(pointer).and_then(toml_literal)
                            {
                                choices.push(MatchRule {
                                    pointer: pointer.clone(),
                                    equals: Some(literal),
                                    exists: None,
                                });
                            }
                            choices
                        })
                        .collect::<Vec<_>>();

                    if options.is_empty() {
                        return Just(Vec::new()).boxed();
                    }
                    let option_count = options.len();
                    prop::collection::vec(any::<usize>(), option_count)
                        .prop_map(move |picks| {
                            options
                                .iter()
                                .zip(picks)
                                .map(|(choices, pick)| choices[pick % choices.len()].clone())
                                .collect()
                        })
                        .boxed()
                }
            })
        })
        .boxed()
}

fn selector_for_target(
    records: &[Record],
    target_index: usize,
    group: SelectorGroup,
) -> BoxedStrategy<Selector> {
    let target = records[target_index].clone();
    let target_kind = target.body.kind_name();
    let target_probe = target.probe.clone();
    let target_value = serde_json::to_value(&target).expect("generated record serializes");
    let pointers = pointer_values(&target_value);
    let all_pointers = pointers
        .iter()
        .map(|(pointer, _)| pointer.clone())
        .collect::<Vec<_>>();
    let scalar_pointers = pointers
        .iter()
        .filter(|(_, value)| is_scalar(value))
        .map(|(pointer, _)| pointer.clone())
        .collect::<Vec<_>>();

    // Field groups need a scalar group value. Observation groups use a
    // mutable /data path so the test can add sibling groups; other kinds use
    // any scalar path, including common fields such as /probe or /kind.
    let group_pointer_candidates = if group == SelectorGroup::Field {
        if target_kind == "observation" {
            scalar_pointers
                .iter()
                .filter(|pointer| pointer.starts_with("/data/"))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            scalar_pointers
                .iter()
                .filter(|pointer| pointer.as_str() != "/seq" && pointer.as_str() != "/t")
                .cloned()
                .collect::<Vec<_>>()
        }
    } else {
        Vec::new()
    };

    let group_pointer = if group == SelectorGroup::Field {
        prop::sample::select(group_pointer_candidates)
            .prop_map(Some)
            .boxed()
    } else {
        Just(None).boxed()
    };

    group_pointer
        .prop_flat_map(move |group_pointer| {
            let match_candidates = all_pointers
                .iter()
                .filter(|pointer| pointer.as_str() != "/seq" && pointer.as_str() != "/t")
                .filter(|pointer| Some(pointer.as_str()) != group_pointer.as_deref())
                .cloned()
                .collect::<Vec<_>>();
            let matches = match_rules_for(match_candidates, target_value.clone());

            let mut id_candidates = scalar_pointers.clone();
            id_candidates.push("/data/__missing__".to_owned());
            let id_pointer = prop_oneof![
                1 => Just(None),
                3 => prop::sample::select(id_candidates).prop_map(Some),
            ];

            let mut context_candidates = all_pointers.clone();
            context_candidates.push("/data/__missing__".to_owned());
            let context_pointers =
                prop::collection::btree_set(prop::sample::select(context_candidates), 0..=3)
                    .prop_map(|pointers| pointers.into_iter().collect::<Vec<_>>());

            let probe = {
                let target_probe = target_probe.clone();
                prop::bool::weighted(0.75)
                    .prop_map(move |matches_probe| matches_probe.then(|| target_probe.clone()))
            };

            let target_kind = target_kind.to_owned();
            (probe, matches, id_pointer, context_pointers).prop_map(
                move |(probe, matches, id_pointer, context_pointers)| Selector {
                    label: format!("Generated {target_kind} selector"),
                    kind: target_kind.clone(),
                    probe,
                    group,
                    id_pointer,
                    context_pointers,
                    group_pointer: group_pointer.clone(),
                    matches,
                    annotation: None,
                },
            )
        })
        .boxed()
}

fn with_seq_and_time(record: &Record, seq: u64) -> Record {
    let mut clone = record.clone();
    clone.seq = seq;
    clone.t = format!("2026-12-06T17:00:00.{:03}Z", seq % 1_000);
    clone
}

fn decode_pointer_segment(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

fn set_json_pointer(root: &mut Value, pointer: &str, new_value: Value) -> bool {
    if pointer.is_empty() {
        *root = new_value;
        return true;
    }
    let segments = pointer
        .split('/')
        .skip(1)
        .map(decode_pointer_segment)
        .collect::<Vec<_>>();
    let mut current = root;
    for segment in segments {
        current = match current {
            Value::Object(object) => match object.get_mut(&segment) {
                Some(child) => child,
                None => return false,
            },
            Value::Array(array) => match segment
                .parse::<usize>()
                .ok()
                .and_then(|index| array.get_mut(index))
            {
                Some(child) => child,
                None => return false,
            },
            _ => return false,
        };
    }
    *current = new_value;
    true
}

fn alternate_scalar(value: &Value) -> Option<Value> {
    match value {
        Value::Null => Some(Value::Bool(true)),
        Value::Bool(value) => Some(Value::Bool(!value)),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                value
                    .checked_add(1)
                    .or_else(|| value.checked_sub(1))
                    .map(|value| json!(value))
            } else if let Some(value) = number.as_u64() {
                value
                    .checked_add(1)
                    .or_else(|| value.checked_sub(1))
                    .map(|value| json!(value))
            } else {
                number
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .and_then(|value| Number::from_f64(value + 1.0))
                    .map(Value::Number)
            }
        }
        Value::String(value) => Some(Value::String(format!("{value}-alternate"))),
        Value::Array(_) | Value::Object(_) => None,
    }
}

fn sibling_with_alternate_group(target: &Record, seq: u64, group_pointer: &str) -> Option<Record> {
    let mut value = serde_json::to_value(target).ok()?;
    let alternate = alternate_scalar(value.pointer(group_pointer)?)?;
    if !set_json_pointer(&mut value, group_pointer, alternate) {
        return None;
    }
    let mut sibling: Record = serde_json::from_value(value).ok()?;
    sibling.seq = seq;
    sibling.t = format!("2026-12-06T17:00:00.{:03}Z", seq % 1_000);
    Some(sibling)
}

/// Add records that exercise latest selection, marker intervals, multiple
/// records per field group, and distinct field group values. The generated
/// match rules exclude /seq, /t, and the field group pointer, so these copies
/// still satisfy exactly the rules the target satisfied.
fn augment_records(
    records: &mut Vec<Record>,
    selector: &Selector,
    target_index: usize,
    group: SelectorGroup,
) {
    let target = records[target_index].clone();
    let mut next_seq = records
        .iter()
        .map(|record| record.seq)
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    match group {
        SelectorGroup::None => {
            for _ in 0..2 {
                records.push(with_seq_and_time(&target, next_seq));
                next_seq = next_seq.saturating_add(1);
            }
        }
        SelectorGroup::MarkerInterval => {
            records.push(Record {
                seq: next_seq,
                t: format!("2026-12-06T17:00:00.{:03}Z", next_seq % 1_000),
                probe: target.probe.clone(),
                body: RecordBody::Marker {
                    data: iss_logic::session_log::MarkerData {
                        number: 9_000 + u64::try_from(target_index).unwrap_or(u64::MAX),
                    },
                },
            });
            next_seq = next_seq.saturating_add(1);
            for _ in 0..2 {
                records.push(with_seq_and_time(&target, next_seq));
                next_seq = next_seq.saturating_add(1);
            }
        }
        SelectorGroup::Field => {
            for _ in 0..2 {
                records.push(with_seq_and_time(&target, next_seq));
                next_seq = next_seq.saturating_add(1);
            }

            if selector.kind == "observation" {
                let group_pointer = selector
                    .group_pointer
                    .as_deref()
                    .expect("field grouping always has a group pointer");
                for _ in 0..2 {
                    if let Some(sibling) =
                        sibling_with_alternate_group(&target, next_seq, group_pointer)
                    {
                        records.push(sibling);
                        next_seq = next_seq.saturating_add(1);
                    }
                }
            }
        }
    }
}

fn marker_pick() -> impl Strategy<Value = MarkerPick> {
    prop::sample::select(&[MarkerPick::Latest, MarkerPick::Sequence, MarkerPick::Number])
}

fn scenario() -> BoxedStrategy<Scenario> {
    group_mode()
        .prop_flat_map(|group| {
            let kind = if group == SelectorGroup::MarkerInterval {
                non_marker_kind().boxed()
            } else {
                any_kind().boxed()
            };
            (Just(group), kind).prop_flat_map(|(group, kind)| {
                records_for_kind(kind).prop_flat_map(move |(records, target_index)| {
                    let target_probe = records[target_index].probe.clone();
                    let selector = selector_for_target(&records, target_index, group);
                    (selector, marker_pick(), any::<usize>()).prop_map(
                        move |(selector, marker_pick, marker_pick_index)| {
                            let mut records = records.clone();
                            augment_records(&mut records, &selector, target_index, group);
                            Scenario {
                                records,
                                selector,
                                target_probe: target_probe.clone(),
                                marker_pick,
                                marker_pick_index,
                            }
                        },
                    )
                })
            })
        })
        .boxed()
}

// ---------------------------------------------------------------------------
// Independent reference filter and grouping model
// ---------------------------------------------------------------------------

fn reference_literal_matches(value: &Value, literal: &toml::Value) -> bool {
    match literal {
        toml::Value::String(expected) => value.as_str() == Some(expected.as_str()),
        toml::Value::Integer(expected) => value.as_i64() == Some(*expected),
        toml::Value::Float(expected) => {
            expected.is_finite()
                && matches!(value, Value::Number(number)
                    if number.is_f64() && number.as_f64() == Some(*expected))
        }
        toml::Value::Boolean(expected) => value.as_bool() == Some(*expected),
        toml::Value::Datetime(_) | toml::Value::Array(_) | toml::Value::Table(_) => false,
    }
}

fn reference_record_matches(record_value: &Value, selector: &Selector) -> bool {
    if record_value.get("kind").and_then(Value::as_str) != Some(selector.kind.as_str()) {
        return false;
    }
    if let Some(probe) = &selector.probe
        && record_value.get("probe").and_then(Value::as_str) != Some(probe.as_str())
    {
        return false;
    }

    selector.matches.iter().all(|rule| {
        let Some(value) = record_value.pointer(&rule.pointer) else {
            return false;
        };
        match (&rule.equals, rule.exists) {
            (Some(literal), None) => reference_literal_matches(value, literal),
            (None, Some(true)) => true,
            _ => false,
        }
    })
}

fn reference_resolved_record(
    line: usize,
    record: &Record,
    record_value: &Value,
    selector: &Selector,
) -> ResolvedRecord {
    let id = selector
        .id_pointer
        .as_deref()
        .and_then(|pointer| record_value.pointer(pointer))
        .filter(|value| is_scalar(value))
        .cloned();
    let mut context = BTreeMap::new();
    for pointer in &selector.context_pointers {
        if let Some(value) = record_value.pointer(pointer)
            && is_scalar(value)
        {
            context.insert(pointer.clone(), value.clone());
        }
    }

    ResolvedRecord {
        seq: record.seq,
        line,
        t: record.t.clone(),
        probe: record_value
            .get("probe")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        kind: record_value
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        id,
        context,
        layout_unverified: record_value
            .get("layout_unverified")
            .and_then(Value::as_bool)
            == Some(true),
        record: record.clone(),
    }
}

fn reference_matching_records(records: &[Record], selector: &Selector) -> Vec<ResolvedRecord> {
    records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| {
            let value = serde_json::to_value(record).ok()?;
            if !reference_record_matches(&value, selector) {
                return None;
            }
            Some(reference_resolved_record(
                index + 1,
                record,
                &value,
                selector,
            ))
        })
        .collect()
}

fn reference_marker(record: &Record, line: usize) -> Option<MarkerReference> {
    let value = serde_json::to_value(record).ok()?;
    if value.get("kind").and_then(Value::as_str) != Some("marker") {
        return None;
    }
    Some(MarkerReference {
        seq: record.seq,
        line,
        number: value.pointer("/data/number")?.as_u64()?,
    })
}

fn reference_latest_marker_before(
    records: &[Record],
    seq: u64,
    probe: Option<&str>,
) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.seq < seq)
        .filter(|(_, record)| probe.is_none_or(|probe| record.probe == probe))
        .filter(|(_, record)| {
            serde_json::to_value(record)
                .ok()
                .and_then(|value| {
                    (value.get("kind").and_then(Value::as_str) == Some("marker")).then_some(())
                })
                .is_some()
        })
        .max_by_key(|(index, record)| (record.seq, *index))
        .map(|(index, _)| index)
}

fn reference_find_marker(
    records: &[Record],
    probe: Option<&str>,
    selection: MarkerSelection,
) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| probe.is_none_or(|probe| record.probe == probe))
        .filter(|(_, record)| {
            serde_json::to_value(record)
                .ok()
                .and_then(|value| {
                    (value.get("kind").and_then(Value::as_str) == Some("marker")).then_some(())
                })
                .is_some()
        })
        .filter(|(index, record)| match selection {
            MarkerSelection::Latest => true,
            MarkerSelection::Sequence(seq) => record.seq == seq,
            MarkerSelection::Number(number) => {
                reference_marker(record, index + 1).is_some_and(|marker| marker.number == number)
            }
        })
        .max_by_key(|(index, record)| (record.seq, *index))
        .map(|(index, _)| index)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ReferenceGroupKey {
    Null,
    Bool(bool),
    Number(ReferenceNumberKey),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ReferenceNumberKey {
    Negative(i64),
    Positive(u64),
    Float(u64),
}

impl ReferenceGroupKey {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(Self::Null),
            Value::Bool(value) => Some(Self::Bool(*value)),
            Value::Number(number) => Some(Self::Number(ReferenceNumberKey::from_number(number))),
            Value::String(value) => Some(Self::String(value.clone())),
            Value::Array(_) | Value::Object(_) => None,
        }
    }

    fn to_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(value) => Value::Bool(*value),
            Self::Number(ReferenceNumberKey::Negative(value)) => Value::Number((*value).into()),
            Self::Number(ReferenceNumberKey::Positive(value)) => Value::Number((*value).into()),
            Self::Number(ReferenceNumberKey::Float(bits)) => {
                Number::from_f64(f64::from_bits(*bits)).map_or(Value::Null, Value::Number)
            }
            Self::String(value) => Value::String(value.clone()),
        }
    }
}

impl ReferenceNumberKey {
    fn from_number(number: &Number) -> Self {
        if let Some(value) = number.as_i64()
            && value < 0
        {
            return Self::Negative(value);
        }
        if let Some(value) = number.as_u64() {
            return Self::Positive(value);
        }
        let value = number.as_f64().unwrap_or(0.0);
        let normalized = if value == 0.0 { 0.0 } else { value };
        Self::Float(normalized.to_bits())
    }
}

fn reference_build_group(
    all_records: &[Record],
    selector: &Selector,
    records: Vec<ResolvedRecord>,
    group_value: Option<Value>,
    marker_hint: Option<MarkerReference>,
    probe_hint: Option<String>,
) -> ResolvedGroup {
    let probe = selector
        .probe
        .clone()
        .or(probe_hint)
        .or_else(|| records.first().map(|record| record.probe.clone()))
        .unwrap_or_default();
    let kind = selector.kind.clone();
    let layout_unverified = records.iter().any(|record| record.layout_unverified);
    let marker = marker_hint.or_else(|| {
        let last = records.last()?;
        if let Some(marker) = reference_marker(&last.record, last.line) {
            return Some(marker);
        }
        let marker_index =
            reference_latest_marker_before(all_records, last.seq, Some(probe.as_str()))?;
        reference_marker(&all_records[marker_index], marker_index + 1)
    });

    ResolvedGroup {
        records,
        group_value,
        marker,
        probe,
        kind,
        layout_unverified,
    }
}

fn reference_marker_interval(
    records: &[Record],
    selector: &Selector,
    selection: MarkerSelection,
) -> Option<ResolvedGroup> {
    let marker_index = reference_find_marker(records, selector.probe.as_deref(), selection)?;
    let marker_record = &records[marker_index];
    let marker_probe = selector
        .probe
        .clone()
        .unwrap_or_else(|| marker_record.probe.clone());
    let marker = reference_marker(marker_record, marker_index + 1)?;

    let selected = reference_matching_records(records, selector)
        .into_iter()
        .filter(|candidate| {
            candidate.line > marker_index + 1
                && (selector.probe.is_some() || candidate.probe == marker_probe)
        })
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return None;
    }

    Some(reference_build_group(
        records,
        selector,
        selected,
        None,
        Some(marker),
        Some(marker_probe),
    ))
}

fn reference_groups(
    records: &[Record],
    selector: &Selector,
    selection: MarkerSelection,
) -> Vec<ResolvedGroup> {
    match selector.group {
        SelectorGroup::None => reference_matching_records(records, selector)
            .into_iter()
            .max_by_key(|record| (record.seq, record.line))
            .map(|record| reference_build_group(records, selector, vec![record], None, None, None))
            .into_iter()
            .collect(),
        SelectorGroup::MarkerInterval => reference_marker_interval(records, selector, selection)
            .into_iter()
            .collect(),
        SelectorGroup::Field => {
            let Some(group_pointer) = selector.group_pointer.as_deref() else {
                return Vec::new();
            };
            let mut grouped: BTreeMap<(String, ReferenceGroupKey), Vec<ResolvedRecord>> =
                BTreeMap::new();

            for (index, record) in records.iter().enumerate() {
                let Ok(value) = serde_json::to_value(record) else {
                    continue;
                };
                if !reference_record_matches(&value, selector) {
                    continue;
                }
                let Some(group_value) = value
                    .pointer(group_pointer)
                    .and_then(ReferenceGroupKey::from_value)
                else {
                    continue;
                };
                let probe = if selector.probe.is_some() {
                    String::new()
                } else {
                    record.probe.clone()
                };
                grouped
                    .entry((probe, group_value))
                    .or_default()
                    .push(reference_resolved_record(
                        index + 1,
                        record,
                        &value,
                        selector,
                    ));
            }

            grouped
                .into_iter()
                .map(|((probe, group_value), group_records)| {
                    let probe_hint = selector.probe.is_none().then_some(probe);
                    reference_build_group(
                        records,
                        selector,
                        group_records,
                        Some(group_value.to_value()),
                        None,
                        probe_hint,
                    )
                })
                .collect()
        }
    }
}

fn reference_group_order_key(group: &ResolvedGroup) -> (u64, usize) {
    group
        .records
        .iter()
        .map(|record| (record.seq, record.line))
        .max()
        .unwrap_or((0, 0))
}

fn reference_latest(
    records: &[Record],
    selector: &Selector,
    selection: MarkerSelection,
) -> Option<ResolvedGroup> {
    match selector.group {
        SelectorGroup::None | SelectorGroup::MarkerInterval => {
            reference_groups(records, selector, selection).pop()
        }
        SelectorGroup::Field => reference_groups(records, selector, selection)
            .into_iter()
            .max_by_key(reference_group_order_key),
    }
}

fn reference_observation(
    group: &ResolvedGroup,
    session_id: &str,
    selector_id: &str,
) -> ObservationReference {
    ObservationReference {
        session_id: session_id.to_owned(),
        selector: selector_id.to_owned(),
        probe: group.probe.clone(),
        kind: group.kind.clone(),
        records: group
            .records
            .iter()
            .map(|record| ObservationRecord {
                seq: record.seq,
                line: record.line,
                t: record.t.clone(),
                id: record.id.clone(),
                context: record.context.clone(),
            })
            .collect(),
        marker: group.marker.clone(),
        layout_unverified: group.layout_unverified,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.1, 3.3, 7.1, 7.3**
    ///
    /// `resolve` returns exactly the independently filtered records, including
    /// per-Probe field grouping order, the latest matching record for `none`,
    /// and records after the latest/selected Marker for marker intervals.
    /// `latest` and all Observation_Reference fields match the same model.
    #[test]
    fn selector_evaluation_equals_the_reference_filter(scenario in scenario()) {
        let records = &scenario.records;
        let selector = &scenario.selector;
        let selection = scenario.marker_selection();

        prop_assert!(
            validate_selector(selector).is_ok(),
            "generated selector must be valid: {:?}",
            validate_selector(selector).err()
        );

        let expected_groups = reference_groups(records, selector, MarkerSelection::Latest);
        let actual_groups = resolve(records, selector);
        prop_assert_eq!(&actual_groups, &expected_groups);
        prop_assert_eq!(
            latest(records, selector),
            reference_latest(records, selector, MarkerSelection::Latest)
        );

        let expected_selected = reference_groups(records, selector, selection);
        prop_assert_eq!(
            resolve_with_marker(records, selector, selection),
            expected_selected.clone()
        );
        prop_assert_eq!(
            latest_with_marker(records, selector, selection),
            reference_latest(records, selector, selection)
        );

        let expected_references = expected_groups
            .iter()
            .map(|group| reference_observation(group, SESSION_ID, SELECTOR_ID))
            .collect::<Vec<_>>();
        prop_assert_eq!(
            resolve_references(records, SESSION_ID, SELECTOR_ID, selector),
            expected_references
        );
        prop_assert_eq!(
            latest_reference(records, SESSION_ID, SELECTOR_ID, selector),
            reference_latest(records, selector, MarkerSelection::Latest)
                .map(|group| reference_observation(&group, SESSION_ID, SELECTOR_ID))
        );

        let expected_selected_references = expected_selected
            .iter()
            .map(|group| reference_observation(group, SESSION_ID, SELECTOR_ID))
            .collect::<Vec<_>>();
        prop_assert_eq!(
            resolve_references_with_marker(
                records,
                SESSION_ID,
                SELECTOR_ID,
                selector,
                selection,
            ),
            expected_selected_references
        );
        prop_assert_eq!(
            latest_reference_with_marker(
                records,
                SESSION_ID,
                SELECTOR_ID,
                selector,
                selection,
            ),
            reference_latest(records, selector, selection)
                .map(|group| reference_observation(&group, SESSION_ID, SELECTOR_ID))
        );

        // Every resolved record belongs to the selector's declared kind and
        // Probe; marker, snapshot, call/sequence, and window selectors cannot
        // satisfy one another through an accidental data-field match.
        for group in &actual_groups {
            prop_assert_eq!(&group.kind, &selector.kind);
            for record in &group.records {
                prop_assert_eq!(&record.kind, &selector.kind);
                if let Some(probe) = &selector.probe {
                    prop_assert_eq!(&record.probe, probe);
                }
            }
        }
    }
}
// Feature: probe-session-companion, Property 8: Observation resolution never invents or silently chooses evidence
// Property 8: Observation resolution never invents or silently chooses evidence
//
// Generated Marker/Probe_Snapshot streams, checklist expected ids, and
// marker-interval candidates exercise the observation-resolution API. The
// assertions use the independent reference filter above, explicit absence and
// ambiguity outcomes, and synthetic ordering/timestamp mismatches. They never
// perform I/O or touch the game, a window, or a user interface.

const OBSERVATION_CASES: u32 = 256;
const OBS_PROBE: &str = "inventory_layout";
const OTHER_PROBE: &str = "reach_watch";
const OBS_SELECTOR_ID: &str = "inventory_snapshot";
const USER_FIELD_ID: &str = "user-ui-field-7f3a";

fn obs_timestamp(second: u32, millis: u32) -> String {
    format!("2026-12-06T15:00:{second:02}.{millis:03}Z")
}

fn observation_selector(group: SelectorGroup) -> Selector {
    Selector {
        label: "Generated observation snapshot".to_owned(),
        kind: "observation".to_owned(),
        probe: Some(OBS_PROBE.to_owned()),
        group,
        id_pointer: Some("/data/snapshot".to_owned()),
        context_pointers: vec!["/data/record".to_owned()],
        group_pointer: (group == SelectorGroup::Field).then(|| "/data/window".to_owned()),
        matches: vec![MatchRule {
            pointer: "/data/record".to_owned(),
            equals: Some(toml::Value::String("snapshot-complete".to_owned())),
            exists: None,
        }],
        annotation: None,
    }
}

fn observation_body(data: &Value, layout_unverified: bool) -> RecordBody {
    RecordBody::Observation {
        data: data.as_object().expect("observation data object").clone(),
        layout_unverified: Some(layout_unverified),
        thread: None,
        on_game_thread: None,
        marker: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamPresence {
    Neither,
    MarkersOnly,
    SnapshotsOnly,
    Both,
}

impl StreamPresence {
    const fn has_markers(self) -> bool {
        matches!(self, Self::MarkersOnly | Self::Both)
    }

    const fn has_snapshots(self) -> bool {
        matches!(self, Self::SnapshotsOnly | Self::Both)
    }
}

fn stream_presence() -> impl Strategy<Value = StreamPresence> {
    prop::sample::select(&[
        StreamPresence::Neither,
        StreamPresence::MarkersOnly,
        StreamPresence::SnapshotsOnly,
        StreamPresence::Both,
    ])
}

#[derive(Debug, Clone)]
enum GeneratedObservation {
    Marker {
        order: u64,
        probe: String,
        number: u64,
        t: String,
    },
    Snapshot {
        order: u64,
        probe: String,
        id: u64,
        window: u64,
        layout_unverified: bool,
        t: String,
    },
    Unrelated {
        order: u64,
        probe: String,
        t: String,
    },
}

impl GeneratedObservation {
    const fn order(&self) -> u64 {
        match self {
            Self::Marker { order, .. }
            | Self::Snapshot { order, .. }
            | Self::Unrelated { order, .. } => *order,
        }
    }

    fn into_record(self, seq: u64) -> Record {
        match self {
            Self::Marker {
                probe, number, t, ..
            } => Record {
                seq,
                t,
                probe,
                body: RecordBody::Marker {
                    data: iss_logic::session_log::MarkerData { number },
                },
            },
            Self::Snapshot {
                probe,
                id,
                window,
                layout_unverified,
                t,
                ..
            } => Record {
                seq,
                t,
                probe,
                body: observation_body(
                    &json!({
                        "record": "snapshot-complete",
                        "snapshot": id,
                        "window": window,
                    }),
                    layout_unverified,
                ),
            },
            Self::Unrelated { probe, t, .. } => Record {
                seq,
                t,
                probe,
                body: observation_body(&json!({"record": "unrelated", "value": seq}), false),
            },
        }
    }
}

#[derive(Debug, Clone)]
struct ObservationStream {
    records: Vec<Record>,
    marker_numbers: Vec<u64>,
    snapshot_ids: Vec<u64>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn build_stream(
    target_markers: Vec<(u64, u64, u32, u32)>,
    target_snapshots: Vec<(u64, u64, u64, u32, u32, bool)>,
    other_markers: Vec<(u64, u64, u32, u32)>,
    other_snapshots: Vec<(u64, u64, u64, u32, u32, bool)>,
    unrelated: Vec<(u64, u32, u32)>,
) -> ObservationStream {
    let mut generated = Vec::new();
    let mut marker_numbers = Vec::new();
    let mut snapshot_ids = Vec::new();

    for (order, number, second, millis) in target_markers {
        marker_numbers.push(number);
        generated.push(GeneratedObservation::Marker {
            order,
            probe: OBS_PROBE.to_owned(),
            number,
            t: obs_timestamp(second, millis),
        });
    }
    for (order, id, window, second, millis, layout_unverified) in target_snapshots {
        snapshot_ids.push(id);
        generated.push(GeneratedObservation::Snapshot {
            order,
            probe: OBS_PROBE.to_owned(),
            id,
            window,
            layout_unverified,
            t: obs_timestamp(second, millis),
        });
    }
    for (order, number, second, millis) in other_markers {
        generated.push(GeneratedObservation::Marker {
            order,
            probe: OTHER_PROBE.to_owned(),
            number,
            t: obs_timestamp(second, millis),
        });
    }
    for (order, id, window, second, millis, layout_unverified) in other_snapshots {
        generated.push(GeneratedObservation::Snapshot {
            order,
            probe: OTHER_PROBE.to_owned(),
            id,
            window,
            layout_unverified,
            t: obs_timestamp(second, millis),
        });
    }
    for (order, second, millis) in unrelated {
        generated.push(GeneratedObservation::Unrelated {
            order,
            probe: OBS_PROBE.to_owned(),
            t: obs_timestamp(second, millis),
        });
    }

    generated.sort_by_key(GeneratedObservation::order);
    let records = generated
        .into_iter()
        .enumerate()
        .map(|(index, record)| record.into_record(u64::try_from(index).unwrap_or(u64::MAX)))
        .collect();

    ObservationStream {
        records,
        marker_numbers,
        snapshot_ids,
    }
}

fn observation_stream() -> BoxedStrategy<ObservationStream> {
    stream_presence()
        .prop_flat_map(|presence| {
            let marker_count = if presence.has_markers() {
                1usize..=4
            } else {
                0usize..=0
            };
            let snapshot_count = if presence.has_snapshots() {
                1usize..=4
            } else {
                0usize..=0
            };

            (
                prop::collection::vec(
                    (any::<u64>(), any::<u64>(), 0u32..60, 0u32..1_000),
                    marker_count,
                ),
                prop::collection::vec(
                    (
                        any::<u64>(),
                        any::<u64>(),
                        any::<u64>(),
                        0u32..60,
                        0u32..1_000,
                        any::<bool>(),
                    ),
                    snapshot_count,
                ),
                prop::collection::vec((any::<u64>(), any::<u64>(), 0u32..60, 0u32..1_000), 0..=2),
                prop::collection::vec(
                    (
                        any::<u64>(),
                        any::<u64>(),
                        any::<u64>(),
                        0u32..60,
                        0u32..1_000,
                        any::<bool>(),
                    ),
                    0..=2,
                ),
                prop::collection::vec((any::<u64>(), 0u32..60, 0u32..1_000), 0..=3),
            )
                .prop_map(
                    |(
                        target_markers,
                        target_snapshots,
                        other_markers,
                        other_snapshots,
                        unrelated,
                    )| {
                        build_stream(
                            target_markers,
                            target_snapshots,
                            other_markers,
                            other_snapshots,
                            unrelated,
                        )
                    },
                )
        })
        .boxed()
}

fn label_text() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9 _.,'!?-]{0,40}"
}

fn expected_id_value() -> impl Strategy<Value = Option<toml::Value>> {
    prop_oneof![
        1 => Just(None),
        3 => (0u64..=6).prop_map(|id| {
            Some(toml::Value::Integer(
                i64::try_from(id).unwrap_or(i64::MAX),
            ))
        }),
        1 => prop::sample::select(&["alpha", "snapshot-complete"])
            .prop_map(|value| Some(toml::Value::String((*value).to_owned()))),
        1 => any::<bool>().prop_map(|value| Some(toml::Value::Boolean(value))),
        1 => prop::sample::select(&[0.5f64, 1.5, 2.5])
            .prop_map(|value| Some(toml::Value::Float(value))),
    ]
}

fn reference_none_candidates(
    records: &[Record],
    selector: &Selector,
    expected: Option<&toml::Value>,
) -> Vec<ResolvedGroup> {
    reference_matching_records(records, selector)
        .into_iter()
        .filter(|record| {
            expected.is_none_or(|expected| {
                record
                    .id
                    .as_ref()
                    .is_some_and(|id| reference_literal_matches(id, expected))
            })
        })
        .map(|record| reference_build_group(records, selector, vec![record], None, None, None))
        .collect()
}

fn reference_interval_candidates(
    records: &[Record],
    selector: &Selector,
    expected: Option<&toml::Value>,
) -> Vec<ResolvedGroup> {
    reference_groups(records, selector, MarkerSelection::Latest)
        .into_iter()
        .filter(|group| !group.is_empty())
        .filter(|group| {
            expected.is_none_or(|expected| {
                group
                    .records
                    .iter()
                    .filter_map(|record| record.id.as_ref())
                    .any(|id| reference_literal_matches(id, expected))
            })
        })
        .collect()
}

fn toml_json_value(literal: &toml::Value) -> Option<Value> {
    match literal {
        toml::Value::String(value) => Some(Value::String(value.clone())),
        toml::Value::Integer(value) => Some(Value::Number((*value).into())),
        toml::Value::Float(value) => Number::from_f64(*value).map(Value::Number),
        toml::Value::Boolean(value) => Some(Value::Bool(*value)),
        toml::Value::Datetime(_) | toml::Value::Array(_) | toml::Value::Table(_) => None,
    }
}

fn user_field() -> StepField {
    StepField {
        id: USER_FIELD_ID.to_owned(),
        label: "User-observed UI value".to_owned(),
        field_type: FieldType::String,
        required: true,
        source: FieldSource::User,
        help: "Read this value from the game UI; never from the probe log.".to_owned(),
        unit: None,
        allowed: Vec::new(),
        min: None,
        max: None,
        metadata_pointer: None,
        selector: None,
        value_pointer: None,
    }
}

fn observation_step(expected_id: Option<toml::Value>) -> ChecklistStep {
    ChecklistStep {
        id: "observe-snapshot".to_owned(),
        order: 10,
        phase: Phase::Procedure,
        title: "Observe a snapshot".to_owned(),
        instruction: "Press F6 in the game, then annotate the observed snapshot.".to_owned(),
        next_action: "Choose a candidate or leave the association unresolved.".to_owned(),
        source: "docs/testing/probe-sessions.md#1-inventory_layout".to_owned(),
        expected: vec!["An F6 snapshot with the expected id".to_owned()],
        required_markers: 1,
        observations: vec![ObservationSpec {
            selector: OBS_SELECTOR_ID.to_owned(),
            min_count: 1,
            expected_id,
        }],
        fields: vec![user_field()],
        screenshots: Vec::new(),
        cross_checks: Vec::new(),
        allow_not_covered: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnomalyMode {
    Clean,
    MarkerOrder,
    MarkerTimestamp,
    SnapshotSequence,
    SnapshotTimestamp,
}

#[derive(Debug, Clone)]
struct AnomalyCase {
    marker: MarkerObservation,
    snapshot: ObservationReference,
    expected_id: Option<toml::Value>,
}

fn anomaly_timestamp(second: u32, millis: u32) -> String {
    format!("2026-12-06T15:01:{second:02}.{millis:03}Z")
}

fn anomaly_record(seq: u64, t: String, id: Option<u64>) -> ObservationRecord {
    ObservationRecord {
        seq,
        line: usize::try_from(seq).unwrap_or(usize::MAX).saturating_add(1),
        t,
        id: id.map(|id| json!(id)),
        context: BTreeMap::new(),
    }
}

#[allow(clippy::too_many_lines)]
fn anomaly_case() -> impl Strategy<Value = AnomalyCase> {
    (
        prop::sample::select(&[
            AnomalyMode::Clean,
            AnomalyMode::MarkerOrder,
            AnomalyMode::MarkerTimestamp,
            AnomalyMode::SnapshotSequence,
            AnomalyMode::SnapshotTimestamp,
        ]),
        1u64..=20,
        0u64..=9,
        0u32..=40,
        0u32..=999,
        prop::collection::vec(prop::option::of(0u64..=5), 1..=3),
        expected_id_value(),
    )
        .prop_map(
            |(mode, base_seq, marker_number, base_second, millis, ids, expected_id)| {
                let count = u64::try_from(ids.len()).unwrap_or(1);
                let count_u32 = u32::try_from(ids.len()).unwrap_or(1);
                let marker_seq;
                let marker_t;
                let mut records = Vec::new();

                match mode {
                    AnomalyMode::Clean => {
                        marker_seq = base_seq;
                        marker_t = anomaly_timestamp(base_second, millis);
                        for (index, id) in ids.iter().enumerate() {
                            let offset = u64::try_from(index).unwrap_or(0);
                            records.push(anomaly_record(
                                base_seq + 1 + offset,
                                anomaly_timestamp(
                                    base_second + 1 + u32::try_from(index).unwrap_or(0),
                                    millis,
                                ),
                                *id,
                            ));
                        }
                    }
                    AnomalyMode::MarkerOrder => {
                        marker_seq = base_seq + 1 + count;
                        marker_t = anomaly_timestamp(base_second + 10 + count_u32, millis);
                        for (index, id) in ids.iter().enumerate() {
                            let offset = u64::try_from(index).unwrap_or(0);
                            records.push(anomaly_record(
                                base_seq + offset,
                                anomaly_timestamp(
                                    base_second + u32::try_from(index).unwrap_or(0),
                                    millis,
                                ),
                                *id,
                            ));
                        }
                    }
                    AnomalyMode::MarkerTimestamp => {
                        marker_seq = base_seq;
                        marker_t = anomaly_timestamp(base_second + 10, millis);
                        for (index, id) in ids.iter().enumerate() {
                            let offset = u64::try_from(index).unwrap_or(0);
                            records.push(anomaly_record(
                                base_seq + 1 + offset,
                                anomaly_timestamp(
                                    base_second + u32::try_from(index).unwrap_or(0),
                                    millis,
                                ),
                                *id,
                            ));
                        }
                    }
                    AnomalyMode::SnapshotSequence => {
                        marker_seq = base_seq;
                        marker_t = anomaly_timestamp(base_second, millis);
                        for (index, id) in ids.iter().enumerate() {
                            let offset = u64::try_from(index).unwrap_or(0);
                            records.push(anomaly_record(
                                base_seq + count - offset,
                                anomaly_timestamp(
                                    base_second + 1 + u32::try_from(index).unwrap_or(0),
                                    millis,
                                ),
                                *id,
                            ));
                        }
                    }
                    AnomalyMode::SnapshotTimestamp => {
                        marker_seq = base_seq;
                        marker_t = anomaly_timestamp(base_second, millis);
                        for (index, id) in ids.iter().enumerate() {
                            let offset = u64::try_from(index).unwrap_or(0);
                            let reverse =
                                count_u32.saturating_sub(u32::try_from(index).unwrap_or(0));
                            records.push(anomaly_record(
                                base_seq + 1 + offset,
                                anomaly_timestamp(base_second + 1 + reverse, millis),
                                *id,
                            ));
                        }
                    }
                }

                let marker = MarkerObservation {
                    seq: marker_seq,
                    line: usize::try_from(marker_seq)
                        .unwrap_or(usize::MAX)
                        .saturating_add(1),
                    t: marker_t,
                    probe: OBS_PROBE.to_owned(),
                    kind: "marker".to_owned(),
                    number: marker_number,
                };
                let snapshot = ObservationReference {
                    session_id: SESSION_ID.to_owned(),
                    selector: OBS_SELECTOR_ID.to_owned(),
                    probe: OBS_PROBE.to_owned(),
                    kind: "observation".to_owned(),
                    records,
                    marker: Some(marker.reference()),
                    layout_unverified: false,
                };

                AnomalyCase {
                    marker,
                    snapshot,
                    expected_id,
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(OBSERVATION_CASES))]

    /// **Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**
    ///
    /// The latest Marker and latest Probe_Snapshot resolve independently. An
    /// absent observation is `none observed` and never yields a synthesized
    /// number. Every plausible candidate id comes from a supplied record.
    #[test]
    fn latest_observations_are_independent_and_never_allocate_numbers(
        stream in observation_stream(),
        group in prop::sample::select(&[SelectorGroup::None, SelectorGroup::Field]),
        expected_id in expected_id_value(),
    ) {
        let records = &stream.records;
        let selector = observation_selector(group);
        let latest = latest_observations(records, Some(OBS_PROBE), &selector);

        let expected_marker = reference_find_marker(
            records,
            Some(OBS_PROBE),
            MarkerSelection::Latest,
        )
        .and_then(|index| reference_marker(&records[index], index + 1));

        match &latest.marker {
            ObservationAvailability::NoneObserved => {
                prop_assert!(expected_marker.is_none());
                prop_assert_eq!(latest.marker.status_text(), NONE_OBSERVED);
                prop_assert_eq!(
                    latest_marker_reference(records, Some(OBS_PROBE)),
                    None
                );
            }
            ObservationAvailability::Observed(marker) => {
                let expected = expected_marker
                    .as_ref()
                    .expect("an observed Marker must have a reference");
                prop_assert_eq!(&marker.reference(), expected);
                prop_assert_eq!(&marker.kind, "marker");
                prop_assert_eq!(&marker.probe, OBS_PROBE);
                prop_assert!(stream.marker_numbers.contains(&marker.number));
                let record = &records[expected.line - 1];
                prop_assert_eq!(marker.seq, record.seq);
                prop_assert_eq!(&marker.t, &record.t);
                let actual_marker = latest_marker(records, Some(OBS_PROBE));
                prop_assert_eq!(actual_marker.as_ref(), Some(marker));
            }
        }
        prop_assert_eq!(
            latest.marker.clone(),
            latest_marker_availability(records, Some(OBS_PROBE))
        );

        let expected_snapshot = reference_latest(records, &selector, MarkerSelection::Latest);
        prop_assert_eq!(latest_snapshot(records, &selector), expected_snapshot.clone());
        prop_assert_eq!(latest.snapshot.as_observed(), expected_snapshot.as_ref());
        prop_assert_eq!(
            latest.snapshot.clone(),
            latest_snapshot_availability(records, &selector)
        );

        match &expected_snapshot {
            None => {
                prop_assert_eq!(latest.snapshot.status_text(), NONE_OBSERVED);
                prop_assert_eq!(
                    latest_snapshot_reference(records, SESSION_ID, OBS_SELECTOR_ID, &selector),
                    None
                );
            }
            Some(group) => {
                prop_assert!(latest.snapshot.is_observed());
                for record in &group.records {
                    let id = record.id.as_ref().expect("generated snapshot id");
                    prop_assert!(
                        stream
                            .snapshot_ids
                            .iter()
                            .any(|candidate| id.as_u64() == Some(*candidate)),
                        "observed id {id} was not present in the generated stream"
                    );
                }
            }
        }

        let expected_candidates = match group {
            SelectorGroup::None => {
                reference_none_candidates(records, &selector, expected_id.as_ref())
            }
            SelectorGroup::Field => reference_groups(records, &selector, MarkerSelection::Latest)
                .into_iter()
                .filter(|group| !group.is_empty())
                .filter(|group| {
                    expected_id.as_ref().is_none_or(|expected| {
                        group
                            .records
                            .iter()
                            .filter_map(|record| record.id.as_ref())
                            .any(|id| reference_literal_matches(id, expected))
                    })
                })
                .collect(),
            SelectorGroup::MarkerInterval => unreachable!("only none and field are generated"),
        };
        let resolution = resolve_plausible_candidates(
            records,
            &selector,
            expected_id.as_ref(),
            MarkerSelection::Latest,
        );
        let expected_resolution = CandidateResolution::from_candidates(expected_candidates);
        prop_assert_eq!(&resolution, &expected_resolution);
        if resolution.is_none_observed() {
            prop_assert_eq!(resolution.status_text(), NONE_OBSERVED);
            prop_assert!(resolution.clone().into_unique().is_none());
        }
        for candidate in resolution.candidates() {
            for record in &candidate.records {
                if let Some(id) = &record.id {
                    prop_assert!(
                        stream
                            .snapshot_ids
                            .iter()
                            .any(|candidate_id| id.as_u64() == Some(*candidate_id)),
                        "candidate id {id} was not present in the generated stream"
                    );
                }
            }
        }
    }

    /// **Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**
    ///
    /// Absent labels are rejected while retaining their text. Multiple
    /// plausible targets stay ambiguous; only an explicit candidate index can
    /// choose one. An empty unique group is still an absent target.
    #[test]
    fn labels_keep_absent_and_ambiguous_targets_unresolved(
        stream in observation_stream(),
        expected_id in expected_id_value(),
        label in label_text(),
    ) {
        let records = &stream.records;
        let selector = observation_selector(SelectorGroup::None);
        let expected_candidates =
            reference_none_candidates(records, &selector, expected_id.as_ref());
        let expected_resolution =
            CandidateResolution::from_candidates(expected_candidates.clone());

        let candidates = plausible_candidates(
            records,
            &selector,
            expected_id.as_ref(),
            MarkerSelection::Latest,
        );
        prop_assert_eq!(candidates, expected_candidates);
        let resolution = resolve_plausible_candidates(
            records,
            &selector,
            expected_id.as_ref(),
            MarkerSelection::Latest,
        );
        prop_assert_eq!(&resolution, &expected_resolution);

        match &expected_resolution {
            CandidateResolution::NoneObserved => {
                let error = associate_label(&label, &resolution, SESSION_ID, OBS_SELECTOR_ID)
                    .expect_err("none observed must reject a label");
                prop_assert_eq!(error.retained_label(), label.as_str());
                prop_assert_eq!(
                    &error.failure,
                    &LabelAssociationFailure::NoneObserved
                );
                prop_assert_eq!(error.into_label(), label.clone());
                let error = associate_candidate_index(
                    &label,
                    &resolution,
                    0,
                    SESSION_ID,
                    OBS_SELECTOR_ID,
                )
                .expect_err("none observed has no candidate index");
                prop_assert_eq!(error.retained_label(), label.as_str());
                prop_assert_eq!(
                    &error.failure,
                    &LabelAssociationFailure::NoneObserved
                );
            }
            CandidateResolution::Unique(group) => {
                let association =
                    associate_label(&label, &resolution, SESSION_ID, OBS_SELECTOR_ID)
                        .expect("unique target must associate");
                prop_assert_eq!(association.label.as_str(), label.as_str());
                prop_assert_eq!(
                    association.reference,
                    group.reference(SESSION_ID, OBS_SELECTOR_ID)
                );
                let association = associate_candidate_index(
                    &label,
                    &resolution,
                    0,
                    SESSION_ID,
                    OBS_SELECTOR_ID,
                )
                .expect("explicit candidate index must associate");
                prop_assert_eq!(
                    association.reference,
                    group.reference(SESSION_ID, OBS_SELECTOR_ID)
                );
            }
            CandidateResolution::Ambiguous(groups) => {
                prop_assert!(groups.len() >= 2);
                let error = associate_label(&label, &resolution, SESSION_ID, OBS_SELECTOR_ID)
                    .expect_err("ambiguous targets must not be silently chosen");
                prop_assert_eq!(error.retained_label(), label.as_str());
                prop_assert_eq!(
                    &error.failure,
                    &LabelAssociationFailure::AmbiguousCandidates {
                        count: groups.len()
                    }
                );
                let references = groups
                    .iter()
                    .map(|group| group.reference(SESSION_ID, OBS_SELECTOR_ID))
                    .collect::<Vec<_>>();
                let unresolved = error.into_unresolved(references.clone());
                prop_assert_eq!(unresolved.label.as_str(), label.as_str());
                prop_assert_eq!(
                    &unresolved.reason,
                    &LabelAssociationFailure::AmbiguousCandidates {
                        count: groups.len()
                    }
                );
                prop_assert_eq!(unresolved.candidates, references);

                for (index, group) in groups.iter().enumerate() {
                    let association = associate_candidate_index(
                        &label,
                        &resolution,
                        index,
                        SESSION_ID,
                        OBS_SELECTOR_ID,
                    )
                    .expect("explicit caller choice must associate");
                    prop_assert_eq!(
                        association.reference,
                        group.reference(SESSION_ID, OBS_SELECTOR_ID)
                    );
                }
                let error = associate_candidate_index(
                    &label,
                    &resolution,
                    groups.len(),
                    SESSION_ID,
                    OBS_SELECTOR_ID,
                )
                .expect_err("an absent candidate index must be rejected");
                prop_assert_eq!(error.retained_label(), label.as_str());
                prop_assert_eq!(
                    &error.failure,
                    &LabelAssociationFailure::MissingTarget
                );
            }
        }

        let absent = associate_label_target(&label, None, SESSION_ID, OBS_SELECTOR_ID)
            .expect_err("an absent target must be rejected");
        prop_assert_eq!(absent.retained_label(), label.as_str());
        prop_assert_eq!(
            &absent.failure,
            &LabelAssociationFailure::MissingTarget
        );

        let empty_group = ResolvedGroup {
            records: Vec::new(),
            group_value: None,
            marker: None,
            probe: OBS_PROBE.to_owned(),
            kind: "observation".to_owned(),
            layout_unverified: false,
        };
        let empty_resolution = CandidateResolution::Unique(empty_group.clone());
        let error = associate_label(&label, &empty_resolution, SESSION_ID, OBS_SELECTOR_ID)
            .expect_err("an empty unique group must be rejected");
        prop_assert_eq!(error.retained_label(), label.as_str());
        prop_assert_eq!(
                    &error.failure,
                    &LabelAssociationFailure::MissingTarget
                );
        prop_assert!(
            CandidateResolution::from_candidates(vec![empty_group]).is_none_observed()
        );
    }

    /// **Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**
    ///
    /// Marker-interval candidates contain exactly the records after the
    /// selected Marker. When no Marker or matching record exists, the result
    /// is `none observed`; a candidate never borrows another interval.
    #[test]
    fn marker_interval_candidates_are_explicit_and_absent_when_empty(
        stream in observation_stream(),
        expected_id in expected_id_value(),
        label in label_text(),
    ) {
        let records = &stream.records;
        let selector = observation_selector(SelectorGroup::MarkerInterval);
        let expected_candidates =
            reference_interval_candidates(records, &selector, expected_id.as_ref());
        prop_assert!(expected_candidates.len() <= 1);

        let candidates = plausible_candidates(
            records,
            &selector,
            expected_id.as_ref(),
            MarkerSelection::Latest,
        );
        prop_assert_eq!(candidates, expected_candidates.clone());

        let resolution = resolve_plausible_candidates(
            records,
            &selector,
            expected_id.as_ref(),
            MarkerSelection::Latest,
        );
        prop_assert_eq!(
            &resolution,
            &CandidateResolution::from_candidates(expected_candidates.clone())
        );

        if let Some(group) = expected_candidates.first() {
            let marker = group.marker.as_ref().expect("interval Marker reference");
            let latest_marker = latest_marker_reference(records, Some(OBS_PROBE));
            prop_assert_eq!(Some(marker), latest_marker.as_ref());
            prop_assert!(
                group
                    .records
                    .iter()
                    .all(|record| record.seq > marker.seq),
                "an interval candidate must come after its Marker"
            );
            let association =
                associate_label(&label, &resolution, SESSION_ID, OBS_SELECTOR_ID)
                    .expect("unique interval candidate must associate");
            prop_assert_eq!(
                association.reference,
                group.reference(SESSION_ID, OBS_SELECTOR_ID)
            );
        } else {
            prop_assert!(resolution.is_none_observed());
            prop_assert_eq!(resolution.status_text(), NONE_OBSERVED);
            let error = associate_label(&label, &resolution, SESSION_ID, OBS_SELECTOR_ID)
                .expect_err("no interval candidate must reject the label");
            prop_assert_eq!(error.retained_label(), label.as_str());
            prop_assert_eq!(error.failure, LabelAssociationFailure::NoneObserved);
        }

        for sequence in marker_interval_sequences(records, &selector) {
            let marker = sequence.marker.as_ref().expect("sequence Marker reference");
            prop_assert!(
                sequence
                    .records
                    .iter()
                    .all(|record| record.seq > marker.seq),
                "a marker-interval sequence must stay after its Marker"
            );
        }
    }

    /// **Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**
    ///
    /// Marker order, timestamp, snapshot-order, and expected-id disagreements
    /// produce anomalies that retain both references and leave the original
    /// marker and snapshot values unchanged.
    #[test]
    fn anomalies_retain_both_references_and_original_records(
        case in anomaly_case(),
    ) {
        let marker_before = case.marker.clone();
        let snapshot_before = case.snapshot.clone();

        let mut expected_kinds = Vec::new();
        if case
            .snapshot
            .records
            .iter()
            .any(|record| case.marker.seq >= record.seq)
        {
            expected_kinds.push(ObservationAnomalyKind::MarkerSnapshotOrder);
        }
        let timestamp_break = case.snapshot.records.iter().any(|record| {
            match case.marker.t.cmp(&record.t) {
                std::cmp::Ordering::Greater => case.marker.seq < record.seq,
                std::cmp::Ordering::Less => case.marker.seq > record.seq,
                std::cmp::Ordering::Equal => false,
            }
        });
        if timestamp_break {
            expected_kinds.push(ObservationAnomalyKind::MarkerSnapshotTimestamp);
        }
        let snapshot_order_break = case.snapshot.records.windows(2).any(|pair| {
            let [previous, current] = pair else {
                return false;
            };
            previous.seq >= current.seq || previous.t > current.t
        });
        if snapshot_order_break {
            expected_kinds.push(ObservationAnomalyKind::SnapshotOrder);
        }

        let anomalies = marker_snapshot_anomalies(&case.marker, &case.snapshot);
        prop_assert_eq!(
            anomalies
                .iter()
                .map(|anomaly| anomaly.kind)
                .collect::<Vec<_>>(),
            expected_kinds
        );
        for anomaly in &anomalies {
            prop_assert!(anomaly.has_both_references());
            prop_assert_eq!(&anomaly.marker, &Some(case.marker.reference()));
            prop_assert_eq!(&anomaly.snapshot, &Some(case.snapshot.clone()));
            prop_assert!(!anomaly.description.is_empty());
        }

        let expected = ExpectedObservation {
            selector: OBS_SELECTOR_ID.to_owned(),
            min_count: 1,
            expected_id: case.expected_id.as_ref().and_then(toml_json_value),
        };
        let expected_id_kind = case.expected_id.as_ref().and_then(|_| {
            let literal = case.expected_id.as_ref()?;
            let mut first_observed = None;
            for record in &case.snapshot.records {
                let Some(observed) = &record.id else {
                    continue;
                };
                if first_observed.is_none() {
                    first_observed = Some(observed);
                }
                if reference_literal_matches(observed, literal) {
                    return None;
                }
            }
            Some(if first_observed.is_some() {
                ObservationAnomalyKind::ExpectedIdMismatch
            } else {
                ObservationAnomalyKind::ExpectedIdMissing
            })
        });
        let expected_anomaly = expected_id_anomaly(&expected, &case.snapshot);
        prop_assert_eq!(
            expected_anomaly.as_ref().map(|anomaly| anomaly.kind),
            expected_id_kind
        );
        if let Some(anomaly) = &expected_anomaly {
            prop_assert!(anomaly.has_both_references());
            prop_assert_eq!(&anomaly.marker, &Some(case.marker.reference()));
            prop_assert_eq!(&anomaly.snapshot, &Some(case.snapshot.clone()));
        }

        prop_assert_eq!(&case.marker, &marker_before);
        prop_assert_eq!(&case.snapshot, &snapshot_before);
    }

    /// **Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**
    ///
    /// Checklist expected values stay in the expectation model. They never
    /// synthesize a candidate or populate the step's user-observed UI field.
    #[test]
    fn expected_values_never_populate_user_ui_fields(
        stream in observation_stream(),
        expected_id in expected_id_value(),
        typed_label in label_text(),
    ) {
        let records = &stream.records;
        let selector = observation_selector(SelectorGroup::None);
        let step = observation_step(expected_id.clone());
        let step_before = step.clone();
        let selectors = BTreeMap::from([(OBS_SELECTOR_ID.to_owned(), selector.clone())]);

        let expectations = expected_observations(&step);
        prop_assert_eq!(expectations.len(), 1);
        prop_assert_eq!(&expectations[0].selector, OBS_SELECTOR_ID);
        prop_assert_eq!(expectations[0].min_count, 1);
        prop_assert_eq!(
            &expectations[0].expected_id,
            &expected_id.as_ref().and_then(toml_json_value)
        );

        let expected_candidates =
            reference_none_candidates(records, &selector, expected_id.as_ref());
        let expected_matching = reference_matching_records(records, &selector)
            .into_iter()
            .filter(|record| {
                expected_id.as_ref().is_none_or(|expected| {
                    record
                        .id
                        .as_ref()
                        .is_some_and(|id| reference_literal_matches(id, expected))
                })
            })
            .count();
        prop_assert_eq!(expected_candidates.len(), expected_matching);

        let candidates = plausible_for_step(
            records,
            &step,
            &selectors,
            MarkerSelection::Latest,
        );
        prop_assert_eq!(candidates.len(), 1);
        prop_assert_eq!(&candidates[0].step_id, &step.id);
        prop_assert!(candidates[0].selector_found);
        prop_assert_eq!(&candidates[0].selector_label, &selector.label);
        prop_assert_eq!(&candidates[0].expected, &expectations[0]);
        prop_assert_eq!(&candidates[0].candidates, &expected_candidates);
        prop_assert_eq!(
            candidates[0].resolution(),
            CandidateResolution::from_candidates(expected_candidates.clone())
        );
        prop_assert_eq!(
            candidates[0].references(SESSION_ID),
            expected_candidates
                .iter()
                .map(|group| group.reference(SESSION_ID, OBS_SELECTOR_ID))
                .collect::<Vec<_>>()
        );

        if expected_id.is_some() {
            prop_assert_eq!(candidates[0].candidates.len(), expected_matching);
        }
        for candidate in &candidates[0].candidates {
            for record in &candidate.records {
                if let Some(id) = &record.id {
                    prop_assert!(
                        stream
                            .snapshot_ids
                            .iter()
                            .any(|candidate_id| id.as_u64() == Some(*candidate_id)),
                        "an expected id synthesized a candidate that was not logged"
                    );
                }
            }
        }

        let resolution = candidates[0].resolution();
        match associate_label(&typed_label, &resolution, SESSION_ID, OBS_SELECTOR_ID) {
            Ok(association) => {
                prop_assert_eq!(association.label, typed_label);
                prop_assert_eq!(association.reference.session_id, SESSION_ID);
            }
            Err(error) => prop_assert_eq!(error.retained_label(), typed_label.as_str()),
        }

        let reference_json = serde_json::to_string(&candidates[0].references(SESSION_ID))
            .expect("references serialize");
        prop_assert!(!reference_json.contains(USER_FIELD_ID));
        prop_assert_eq!(&step, &step_before);
        prop_assert_eq!(&step.fields[0].source, &FieldSource::User);
        prop_assert!(step.fields[0].selector.is_none());
        prop_assert!(step.fields[0].metadata_pointer.is_none());
    }
}
