// Feature: probe-session-companion, Property 4: Session classification and identity are exact
//! Property tests for exact `Session_Metadata`/`Session_Header`/directory identity
//! comparison and the design's session classification table.

use iss_logic::companion_checklist::DefinitionId;
use iss_logic::companion_run::{
    RunRecord, SessionEvidence, SessionHeaderEvidence, SessionIntegrityState,
    SessionMetadataEvidence,
};
use iss_logic::companion_session::{
    ChecklistDefinitionSummary, HeaderFieldMismatch, HeaderStatus, IdentityMismatch,
    IdentitySource, LocationError, LocationStatus, MetadataFieldError, MetadataStatus,
    SESSION_METADATA_SCHEMA, SessionCandidate, SessionEntryState, SessionHeader, SessionMetadata,
    classify_session, compare_identity,
};
use proptest::prelude::*;
use serde_json::{Map, Value, json};

const KNOWN_PROBES: [&str; 6] = [
    "inventory_layout",
    "reach_watch",
    "take_trace",
    "picker_scroll",
    "item_names",
    "entry_points",
];

fn session_id() -> impl Strategy<Value = String> {
    "[a-z0-9][a-z0-9_.-]{0,20}"
}

fn short_text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 _.:/+-]{0,24}"
}

fn version_text() -> impl Strategy<Value = String> {
    "[0-9A-Za-z.+-]{0,16}"
}

fn timestamp() -> impl Strategy<Value = String> {
    (
        2020u32..2035,
        1u32..=12,
        1u32..=28,
        0u32..24,
        0u32..60,
        0u32..60,
    )
        .prop_map(|(year, month, day, hour, minute, second)| {
            format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
        })
}

fn probe_name() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => prop::sample::select(&KNOWN_PROBES).prop_map(str::to_owned),
        1 => "[a-z][a-z0-9_]{0,12}",
    ]
}

fn probe_list() -> impl Strategy<Value = Vec<String>> {
    prop_oneof![
        4 => prop::collection::btree_set(probe_name(), 0..=4)
            .prop_map(|names| names.into_iter().collect()),
        1 => Just(vec!["inventory_layout".to_owned(), "take_trace".to_owned()]),
        1 => Just(vec![
            "take_trace".to_owned(),
            "reach_watch".to_owned(),
            "entry_points".to_owned(),
        ]),
        1 => Just(vec!["future_probe".to_owned()]),
    ]
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        any::<String>().prop_map(Value::String),
    ];

    leaf.prop_recursive(2, 16, 4, |inner| {
        let array = prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array);
        let object = prop::collection::btree_map("[a-z][a-z0-9_]{0,8}", inner, 0..4)
            .prop_map(|entries| Value::Object(entries.into_iter().collect()));
        prop_oneof![array, object]
    })
}

fn eligibility_table() -> impl Strategy<Value = Map<String, Value>> {
    prop::collection::btree_map("[a-z_][a-z0-9_.]{0,16}", json_value(), 0..4)
        .prop_map(|entries| entries.into_iter().collect())
}

fn unknown_fields() -> impl Strategy<Value = Map<String, Value>> {
    prop::collection::btree_map("[a-z][a-z0-9_]{0,8}", json_value(), 0..4).prop_map(|entries| {
        entries
            .into_iter()
            .map(|(key, value)| (format!("future_{key}"), value))
            .collect()
    })
}

fn valid_metadata() -> impl Strategy<Value = SessionMetadata> {
    (
        session_id(),
        prop::option::of(timestamp()),
        short_text(),
        version_text(),
        version_text(),
        any::<bool>(),
        probe_list(),
        prop::option::of(short_text()),
        prop::option::of(eligibility_table()),
        unknown_fields(),
    )
        .prop_map(
            |(
                session_id,
                started_at,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                probes,
                backup_dir,
                eligibility,
                unknown,
            )| SessionMetadata {
                schema: SESSION_METADATA_SCHEMA,
                session_id,
                started_at,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                probes,
                backup_dir,
                eligibility,
                unknown,
            },
        )
}

fn field_error(field: &str, message: &str) -> MetadataFieldError {
    MetadataFieldError::new(field, message)
}

#[derive(Debug, Clone, Copy)]
enum MalformedKind {
    MissingRequired,
    WrongTypes,
    UnsupportedSchema,
    InvalidProbes,
    BadOptionals,
    Multiple,
}

const MALFORMED_KINDS: [MalformedKind; 6] = [
    MalformedKind::MissingRequired,
    MalformedKind::WrongTypes,
    MalformedKind::UnsupportedSchema,
    MalformedKind::InvalidProbes,
    MalformedKind::BadOptionals,
    MalformedKind::Multiple,
];

impl MalformedKind {
    fn apply(self, metadata: SessionMetadata) -> MetadataSpec {
        let mut value = serde_json::to_value(metadata).expect("generated metadata serializes");
        let expected_errors = {
            let object = value.as_object_mut().expect("metadata is an object");
            match self {
                Self::MissingRequired => {
                    object.remove("session_id");
                    object.remove("build_mismatch");
                    vec![
                        field_error("session_id", "is required"),
                        field_error("build_mismatch", "is required"),
                    ]
                }
                Self::WrongTypes => {
                    object.insert("session_id".to_owned(), json!(7));
                    object.insert("game_build".to_owned(), json!(false));
                    object.insert("probes".to_owned(), json!("take_trace"));
                    vec![
                        field_error("session_id", "must be a string, found a number"),
                        field_error("game_build", "must be a string, found a boolean"),
                        field_error("probes", "must be an array of strings, found a string"),
                    ]
                }
                Self::UnsupportedSchema => {
                    object.insert("schema".to_owned(), json!(2));
                    vec![field_error("schema", "unsupported schema 2; expected 1")]
                }
                Self::InvalidProbes => {
                    object.insert("probes".to_owned(), json!(["take_trace", 9]));
                    vec![field_error(
                        "probes",
                        "entry 1 must be a string, found a number",
                    )]
                }
                Self::BadOptionals => {
                    object.insert("backup_dir".to_owned(), json!(7));
                    object.insert("eligibility".to_owned(), json!([]));
                    vec![
                        field_error("backup_dir", "must be a string or null, found a number"),
                        field_error("eligibility", "must be an object, found an array"),
                    ]
                }
                Self::Multiple => {
                    object.insert("schema".to_owned(), json!("1"));
                    object.remove("nmspy");
                    object.insert("pymhf".to_owned(), Value::Null);
                    vec![
                        field_error("schema", "must be an integer, found a string"),
                        field_error("nmspy", "is required"),
                        field_error("pymhf", "must be a string, found null"),
                    ]
                }
            }
        };

        MetadataSpec::Malformed {
            text: value.to_string(),
            expected_errors,
        }
    }
}

#[derive(Debug, Clone)]
enum MetadataSpec {
    Missing,
    Malformed {
        text: String,
        expected_errors: Vec<MetadataFieldError>,
    },
    Valid(SessionMetadata),
}

impl MetadataSpec {
    fn valid(&self) -> Option<&SessionMetadata> {
        match self {
            Self::Valid(metadata) => Some(metadata),
            Self::Missing | Self::Malformed { .. } => None,
        }
    }

    fn status(&self) -> MetadataStatus {
        match self {
            Self::Missing => MetadataStatus::Missing,
            Self::Malformed { text, .. } => MetadataStatus::parse(text),
            Self::Valid(metadata) => {
                let text = serde_json::to_string(metadata).expect("metadata serializes");
                MetadataStatus::parse(&text)
            }
        }
    }

    fn expected_errors(&self) -> Vec<MetadataFieldError> {
        match self {
            Self::Missing => MetadataStatus::Missing.errors(),
            Self::Malformed {
                expected_errors, ..
            } => expected_errors.clone(),
            Self::Valid(_) => Vec::new(),
        }
    }
}

fn metadata_spec() -> impl Strategy<Value = MetadataSpec> {
    prop_oneof![
        1 => Just(MetadataSpec::Missing),
        3 => (valid_metadata(), prop::sample::select(&MALFORMED_KINDS))
            .prop_map(|(metadata, kind)| kind.apply(metadata)),
        8 => valid_metadata().prop_map(MetadataSpec::Valid),
    ]
}

#[derive(Debug, Clone, Copy)]
enum HeaderMutation {
    None,
    SessionId,
    GameBuild,
    Nmspy,
    Pymhf,
    BuildMismatch,
    Probes,
    StartedAt,
    Several,
}

const HEADER_MUTATIONS: [HeaderMutation; 9] = [
    HeaderMutation::None,
    HeaderMutation::SessionId,
    HeaderMutation::GameBuild,
    HeaderMutation::Nmspy,
    HeaderMutation::Pymhf,
    HeaderMutation::BuildMismatch,
    HeaderMutation::Probes,
    HeaderMutation::StartedAt,
    HeaderMutation::Several,
];

fn other(value: &str) -> String {
    format!("{value}-other")
}

impl HeaderMutation {
    fn apply(self, metadata: &SessionMetadata) -> SessionHeader {
        let mut header = SessionHeader {
            schema: SESSION_METADATA_SCHEMA,
            session_id: metadata.session_id.clone(),
            game_build: metadata.game_build.clone(),
            nmspy: metadata.nmspy.clone(),
            pymhf: metadata.pymhf.clone(),
            build_mismatch: metadata.build_mismatch,
            probes: metadata.probes.clone(),
            started_at: metadata
                .started_at
                .clone()
                .unwrap_or_else(|| "2026-01-01T00:00:00Z".to_owned()),
        };

        match self {
            Self::None => {}
            Self::SessionId => header.session_id = other(&metadata.session_id),
            Self::GameBuild => header.game_build = other(&metadata.game_build),
            Self::Nmspy => header.nmspy = other(&metadata.nmspy),
            Self::Pymhf => header.pymhf = other(&metadata.pymhf),
            Self::BuildMismatch => header.build_mismatch = !metadata.build_mismatch,
            Self::Probes => header.probes.push("header_only_probe".to_owned()),
            Self::StartedAt => header.started_at = other(&header.started_at),
            Self::Several => {
                header.session_id = other(&header.session_id);
                header.game_build = other(&header.game_build);
                header.nmspy = other(&header.nmspy);
                header.pymhf = other(&header.pymhf);
                header.build_mismatch = !header.build_mismatch;
                header.probes.push("header_only_probe".to_owned());
                header.started_at = other(&header.started_at);
            }
        }

        header
    }
}

fn generic_header() -> impl Strategy<Value = SessionHeader> {
    (
        session_id(),
        short_text(),
        version_text(),
        version_text(),
        any::<bool>(),
        probe_list(),
        timestamp(),
    )
        .prop_map(
            |(session_id, game_build, nmspy, pymhf, build_mismatch, probes, started_at)| {
                SessionHeader {
                    schema: SESSION_METADATA_SCHEMA,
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

fn header_error() -> impl Strategy<Value = String> {
    "[a-z ]{1,30}"
}

fn header_status(metadata: Option<SessionMetadata>) -> BoxedStrategy<HeaderStatus> {
    match metadata {
        Some(metadata) => {
            let valid = {
                let metadata = metadata.clone();
                prop::sample::select(&HEADER_MUTATIONS)
                    .prop_map(move |mutation| HeaderStatus::Valid(mutation.apply(&metadata)))
                    .boxed()
            };
            prop_oneof![
                2 => Just(HeaderStatus::Missing),
                2 => header_error().prop_map(HeaderStatus::Invalid),
                10 => valid,
            ]
            .boxed()
        }
        None => prop_oneof![
            2 => Just(HeaderStatus::Missing),
            2 => header_error().prop_map(HeaderStatus::Invalid),
            4 => generic_header().prop_map(HeaderStatus::Valid),
        ]
        .boxed(),
    }
}

fn log_and_header(
    metadata: Option<SessionMetadata>,
) -> impl Strategy<Value = (bool, HeaderStatus)> {
    prop::bool::weighted(0.8).prop_flat_map(move |log_present| {
        let header = if log_present {
            header_status(metadata.clone())
        } else {
            Just(HeaderStatus::Missing).boxed()
        };
        (Just(log_present), header)
    })
}

fn directory_name(metadata: Option<&SessionMetadata>) -> BoxedStrategy<String> {
    match metadata {
        Some(metadata) => {
            let exact = metadata.session_id.clone();
            let changed = other(&metadata.session_id);
            prop_oneof![
                6 => Just(exact),
                2 => Just(changed),
                1 => session_id(),
            ]
            .boxed()
        }
        None => session_id().boxed(),
    }
}

fn definition_name() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{0,16}"
}

fn definitions_for(
    loaded: &[String],
) -> impl Strategy<Value = Vec<ChecklistDefinitionSummary>> + use<> {
    let mut pool = KNOWN_PROBES
        .iter()
        .map(|probe| (*probe).to_owned())
        .collect::<Vec<_>>();
    pool.extend(loaded.iter().cloned());
    pool.push("future_probe".to_owned());
    pool.sort();
    pool.dedup();

    let one_per_probe = loaded
        .iter()
        .enumerate()
        .map(|(index, probe)| {
            ChecklistDefinitionSummary::new(format!("probe-{index}"), vec![probe.clone()])
        })
        .collect::<Vec<_>>();
    let all_loaded = if loaded.is_empty() {
        Vec::new()
    } else {
        vec![ChecklistDefinitionSummary::new(
            "all-loaded",
            loaded.to_vec(),
        )]
    };
    let mixed = {
        let mut definitions = Vec::new();
        if let Some(first) = loaded.first() {
            definitions.push(ChecklistDefinitionSummary::new(
                "first-only",
                vec![first.clone()],
            ));
        }
        definitions.push(ChecklistDefinitionSummary::new(
            "unrelated",
            vec!["future_probe".to_owned()],
        ));
        definitions
    };
    let random = prop::collection::vec(
        (
            definition_name(),
            prop::collection::vec(prop::sample::select(pool), 0..=3),
        )
            .prop_map(|(name, probes)| ChecklistDefinitionSummary::new(name, probes)),
        0..=4,
    );

    prop_oneof![
        1 => Just(Vec::new()),
        2 => Just(one_per_probe),
        2 => Just(all_loaded),
        2 => Just(mixed),
        3 => random,
    ]
}

fn location_status() -> impl Strategy<Value = LocationStatus> {
    prop_oneof![
        8 => Just(LocationStatus::Valid),
        1 => ("C:/outside/[a-z0-9-]{1,20}", "[a-z ]{1,30}")
            .prop_map(|(path, reason)| LocationStatus::invalid(path, reason)),
    ]
}

#[derive(Debug, Clone)]
struct Scenario {
    metadata: MetadataSpec,
    directory_name: String,
    header: HeaderStatus,
    log_present: bool,
    location: LocationStatus,
    definitions: Vec<ChecklistDefinitionSummary>,
}

fn scenario() -> impl Strategy<Value = Scenario> {
    metadata_spec().prop_flat_map(|metadata| {
        let valid = metadata.valid().cloned();
        let loaded_for_definitions = valid
            .as_ref()
            .map_or_else(Vec::new, |metadata| metadata.probes.clone());
        (
            directory_name(valid.as_ref()),
            log_and_header(valid),
            location_status(),
            definitions_for(&loaded_for_definitions),
        )
            .prop_map(
                move |(directory_name, (log_present, header), location, definitions)| Scenario {
                    metadata: metadata.clone(),
                    directory_name,
                    header,
                    log_present,
                    location,
                    definitions,
                },
            )
    })
}

fn expected_identity_mismatches(
    directory: &str,
    metadata: Option<&str>,
    header: Option<&str>,
) -> Vec<IdentityMismatch> {
    let mut mismatches = Vec::new();
    if let Some(metadata) = metadata {
        if metadata != directory {
            mismatches.push(IdentityMismatch {
                left: IdentitySource::DirectoryName,
                left_value: directory.to_owned(),
                right: IdentitySource::Metadata,
                right_value: metadata.to_owned(),
            });
        }
        if let Some(header) = header {
            if metadata != header {
                mismatches.push(IdentityMismatch {
                    left: IdentitySource::Metadata,
                    left_value: metadata.to_owned(),
                    right: IdentitySource::Header,
                    right_value: header.to_owned(),
                });
            }
            if header != directory {
                mismatches.push(IdentityMismatch {
                    left: IdentitySource::DirectoryName,
                    left_value: directory.to_owned(),
                    right: IdentitySource::Header,
                    right_value: header.to_owned(),
                });
            }
        }
    }
    mismatches
}

fn expected_header_mismatches(
    metadata: &SessionMetadata,
    header: &SessionHeader,
) -> Vec<HeaderFieldMismatch> {
    let mut mismatches = Vec::new();
    let mut compare = |field: &str, metadata_value: &str, header_value: &str| {
        if metadata_value != header_value {
            mismatches.push(HeaderFieldMismatch {
                field: field.to_owned(),
                metadata_value: metadata_value.to_owned(),
                header_value: header_value.to_owned(),
            });
        }
    };

    compare("session_id", &metadata.session_id, &header.session_id);
    compare("game_build", &metadata.game_build, &header.game_build);
    compare("nmspy", &metadata.nmspy, &header.nmspy);
    compare("pymhf", &metadata.pymhf, &header.pymhf);
    if metadata.build_mismatch != header.build_mismatch {
        mismatches.push(HeaderFieldMismatch {
            field: "build_mismatch".to_owned(),
            metadata_value: metadata.build_mismatch.to_string(),
            header_value: header.build_mismatch.to_string(),
        });
    }
    if metadata.probes != header.probes {
        mismatches.push(HeaderFieldMismatch {
            field: "probes".to_owned(),
            metadata_value: format!("{:?}", metadata.probes),
            header_value: format!("{:?}", header.probes),
        });
    }
    if let Some(started_at) = metadata.started_at.as_deref()
        && started_at != header.started_at
    {
        mismatches.push(HeaderFieldMismatch {
            field: "started_at".to_owned(),
            metadata_value: started_at.to_owned(),
            header_value: header.started_at.clone(),
        });
    }

    mismatches
}

fn expected_compatible(
    loaded: &[String],
    definitions: &[ChecklistDefinitionSummary],
) -> Vec<ChecklistDefinitionSummary> {
    definitions
        .iter()
        .filter(|definition| {
            definition
                .probes
                .iter()
                .any(|probe| loaded.iter().any(|candidate| candidate == probe))
        })
        .cloned()
        .collect()
}

fn expected_supported(loaded: &[String], compatible: &[ChecklistDefinitionSummary]) -> Vec<String> {
    loaded
        .iter()
        .filter(|probe| {
            compatible.iter().any(|definition| {
                definition
                    .probes
                    .iter()
                    .any(|candidate| candidate == *probe)
            })
        })
        .cloned()
        .collect()
}

fn expected_unsupported(loaded: &[String], supported: &[String]) -> Vec<String> {
    loaded
        .iter()
        .filter(|probe| !supported.contains(probe))
        .cloned()
        .collect()
}

fn expected_state(
    location: &LocationStatus,
    metadata: Option<&SessionMetadata>,
    directory_name: &str,
    header_status: &HeaderStatus,
    header_mismatches: &[HeaderFieldMismatch],
    compatible: &[ChecklistDefinitionSummary],
    log_present: bool,
) -> SessionEntryState {
    if matches!(location, LocationStatus::Invalid { .. }) {
        return SessionEntryState::InvalidLocation;
    }
    let Some(metadata) = metadata else {
        return SessionEntryState::MalformedMetadata;
    };
    if metadata.session_id != directory_name {
        return SessionEntryState::IdentityMismatch;
    }
    if !header_mismatches.is_empty()
        || matches!(header_status, HeaderStatus::Invalid(_))
        || (matches!(header_status, HeaderStatus::Missing) && log_present)
    {
        return SessionEntryState::HeaderMismatch;
    }
    if compatible.is_empty() {
        return SessionEntryState::UnsupportedProbe;
    }
    if !log_present {
        return SessionEntryState::WaitingForLog;
    }
    SessionEntryState::Ready
}

fn expected_metadata_evidence(metadata: &SessionMetadata) -> SessionMetadataEvidence {
    SessionMetadataEvidence {
        schema: metadata.schema,
        session_id: metadata.session_id.clone(),
        game_build: metadata.game_build.clone(),
        nmspy: metadata.nmspy.clone(),
        pymhf: metadata.pymhf.clone(),
        build_mismatch: metadata.build_mismatch,
        started_at: metadata.started_at.clone(),
        probes: metadata.probes.clone(),
        backup_dir: metadata.backup_dir.clone(),
        unknown: metadata.unknown.clone(),
    }
}

fn expected_header_evidence(header: &SessionHeader) -> SessionHeaderEvidence {
    SessionHeaderEvidence {
        schema: header.schema,
        session_id: header.session_id.clone(),
        game_build: header.game_build.clone(),
        nmspy: header.nmspy.clone(),
        pymhf: header.pymhf.clone(),
        build_mismatch: header.build_mismatch,
        probes: header.probes.clone(),
        started_at: header.started_at.clone(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 2.1, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9, 15.1, 15.2**
    #[test]
    fn session_classification_and_identity_are_exact(scenario in scenario()) {
        let metadata_status = scenario.metadata.status();
        let metadata = metadata_status.metadata().cloned();
        let header = scenario.header.header().cloned();

        let expected_errors = scenario.metadata.expected_errors();
        prop_assert_eq!(metadata_status.errors(), expected_errors.clone());
        if let Some(expected) = scenario.metadata.valid() {
            prop_assert_eq!(metadata.as_ref(), Some(expected));
        } else {
            prop_assert!(metadata.is_none());
        }

        let candidate = SessionCandidate {
            directory_name: scenario.directory_name.clone(),
            metadata: metadata_status,
            header: scenario.header.clone(),
            log_present: scenario.log_present,
            location: scenario.location.clone(),
            definitions: scenario.definitions.clone(),
        };
        let entry = classify_session(&candidate);

        // Metadata errors and values are source data: valid metadata is retained
        // exactly, while missing/malformed metadata reports every offending field.
        prop_assert_eq!(&entry.metadata_errors, &expected_errors);
        prop_assert_eq!(&entry.metadata, &metadata);

        // Every observed identity value is retained and compare_identity is exact.
        let identity = compare_identity(
            &scenario.directory_name,
            metadata.as_ref().map(|value| value.session_id.as_str()),
            header.as_ref().map(|value| value.session_id.as_str()),
        );
        prop_assert_eq!(&entry.identity, &identity);
        prop_assert_eq!(entry.identity.directory.as_str(), scenario.directory_name.as_str());
        prop_assert_eq!(
            entry.identity.metadata.as_deref(),
            metadata.as_ref().map(|value| value.session_id.as_str())
        );
        prop_assert_eq!(
            entry.identity.header.as_deref(),
            header.as_ref().map(|value| value.session_id.as_str())
        );
        let expected_mismatches = expected_identity_mismatches(
            &scenario.directory_name,
            metadata.as_ref().map(|value| value.session_id.as_str()),
            header.as_ref().map(|value| value.session_id.as_str()),
        );
        prop_assert_eq!(identity.mismatches(), expected_mismatches.clone());
        prop_assert_eq!(entry.identity.mismatches(), expected_mismatches);
        prop_assert_eq!(
            identity.metadata_matches_directory(),
            matches!(metadata.as_ref(), Some(value) if value.session_id == scenario.directory_name)
        );
        prop_assert_eq!(
            identity.metadata_matches_header(),
            matches!((&metadata, &header), (Some(metadata), Some(header)) if metadata.session_id == header.session_id)
        );
        prop_assert_eq!(
            identity.all_match(),
            matches!((&metadata, &header), (Some(metadata), Some(header))
                if metadata.session_id == scenario.directory_name
                    && header.session_id == scenario.directory_name)
        );

        // Header preservation and exact metadata/header field comparisons.
        prop_assert_eq!(&entry.header, &header);
        let expected_header_error = match &scenario.header {
            HeaderStatus::Invalid(error) => Some(error.clone()),
            HeaderStatus::Missing | HeaderStatus::Valid(_) => None,
        };
        prop_assert_eq!(&entry.header_error, &expected_header_error);
        let expected_header_mismatches = match (&metadata, &header) {
            (Some(metadata), Some(header)) => expected_header_mismatches(metadata, header),
            _ => Vec::new(),
        };
        prop_assert_eq!(&entry.header_mismatches, &expected_header_mismatches);

        // Probe support is derived only from the loaded probes and definitions.
        let loaded = metadata
            .as_ref()
            .map_or_else(Vec::new, |metadata| metadata.probes.clone());
        let compatible = expected_compatible(&loaded, &scenario.definitions);
        let supported = expected_supported(&loaded, &compatible);
        let unsupported = expected_unsupported(&loaded, &supported);
        prop_assert_eq!(&entry.loaded_probes, &loaded);
        prop_assert_eq!(&entry.compatible_checklists, &compatible);
        prop_assert_eq!(&entry.supported_probes, &supported);
        prop_assert_eq!(&entry.unsupported_probes, &unsupported);
        prop_assert_eq!(entry.session_id(), metadata.as_ref().map(|value| value.session_id.as_str()));
        prop_assert_eq!(
            entry.start_time(),
            metadata
                .as_ref()
                .and_then(SessionMetadata::started_at)
                .or_else(|| header.as_ref().map(|value| value.started_at.as_str()))
        );
        prop_assert_eq!(
            entry.backup_dir(),
            metadata
                .as_ref()
                .and_then(|metadata| metadata.backup_dir.as_deref())
        );

        let expected_location_error = match &scenario.location {
            LocationStatus::Valid => None,
            LocationStatus::Invalid { path, reason } => Some(LocationError {
                path: path.clone(),
                reason: reason.clone(),
            }),
        };
        prop_assert_eq!(&entry.location_error, &expected_location_error);

        let state = expected_state(
            &scenario.location,
            metadata.as_ref(),
            &scenario.directory_name,
            &scenario.header,
            &expected_header_mismatches,
            &compatible,
            scenario.log_present,
        );
        prop_assert_eq!(entry.state, state);
        prop_assert_eq!(SessionEntryState::parse(entry.state.as_str()), Some(state));
        prop_assert_eq!(entry.state.allows_new_run(), state == SessionEntryState::Ready);
        prop_assert_eq!(
            entry.state.allows_preparation(),
            matches!(state, SessionEntryState::Ready | SessionEntryState::WaitingForLog)
        );
        prop_assert_eq!(
            entry.state.allows_integrity_gap_run(),
            state == SessionEntryState::HeaderMismatch
        );
        prop_assert_eq!(
            entry.state.is_read_only(),
            matches!(
                state,
                SessionEntryState::IdentityMismatch
                    | SessionEntryState::MalformedMetadata
                    | SessionEntryState::UnsupportedProbe
                    | SessionEntryState::InvalidLocation
            )
        );

        // Metadata/header values retain source provenance in Run_Record evidence,
        // including unknown metadata fields and a mismatched header's own values.
        if let (Some(metadata), Some(header)) = (&metadata, &header) {
            let expected_evidence = SessionEvidence {
                metadata: expected_metadata_evidence(metadata),
                header: expected_header_evidence(header),
                integrity: SessionIntegrityState::waiting(),
            };
            let evidence = SessionEvidence::new(
                metadata,
                header,
                SessionIntegrityState::waiting(),
            );
            prop_assert_eq!(&evidence, &expected_evidence);
            prop_assert_eq!(&evidence.metadata.unknown, &metadata.unknown);

            let mut record = RunRecord::new(
                "run-1",
                &metadata.session_id,
                DefinitionId {
                    name: "source-probe".to_owned(),
                    version: 1,
                    schema: 1,
                    sha256: "0".repeat(64),
                },
                "source_probe",
                "0.1.0",
                "2026-12-06T15:00:00Z",
            );
            record.session_evidence = evidence.clone();
            let encoded = record.to_json().expect("run record serializes");
            let decoded = RunRecord::parse(&encoded).expect("run record parses");
            prop_assert_eq!(&decoded.session_evidence, &expected_evidence);
        }
    }
}
