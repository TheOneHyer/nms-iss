// Feature: diagnosis-probes, Property 8: Catalog TOML round trip
//! Property test for `Signature_Catalog` and `Ownership_Catalog` TOML round trips.

use iss_logic::catalogs::{
    OwnershipCatalog, OwnershipEntry, OwnershipKind, Rule, SCHEMA_VERSION, SignatureCatalog,
    SignatureEntry, parse_ownership_catalog, parse_signature_catalog, to_toml_ownership_catalog,
    to_toml_signature_catalog,
};
use proptest::prelude::*;

/// A nonempty catalog identifier.
fn signature_id() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.-]{0,24}"
}

/// An NMS.rs owner or signature name.
fn ownership_name() -> impl Strategy<Value = String> {
    "[A-Za-z][A-Za-z0-9_ .-]{0,24}"
}

/// A game function or data name.
fn function_name() -> impl Strategy<Value = String> {
    "[A-Za-z_][A-Za-z0-9_:]{0,48}"
}

/// A `DQ-NN` diagnosis question identifier.
fn question_id() -> impl Strategy<Value = String> {
    (0u8..100).prop_map(|number| format!("DQ-{number:02}"))
}

/// Source text is free-form in the model, so generate one-line text that also
/// covers empty optional fields.
fn text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 _.()/:+@=-]{0,80}"
}

/// A source path with an optional pinned revision.
fn source() -> impl Strategy<Value = String> {
    prop_oneof![
        1 => Just(String::new()),
        4 => (
            "[A-Za-z0-9_./-]{1,64}",
            prop::option::of("[0-9a-f]{40}"),
        )
            .prop_map(|(path, commit)| match commit {
                Some(commit) => format!("{path} @ {commit}"),
                None => path,
            }),
    ]
}

/// The source build is either a build number or the model's `Unknown` value.
fn source_build() -> impl Strategy<Value = String> {
    prop_oneof![
        1 => Just("Unknown".to_owned()),
        4 => (1u32..=999_999).prop_map(|build| build.to_string()),
    ]
}

/// A valid `YYYY-MM-DD` date. Day 28 or earlier is valid in every month.
fn date() -> impl Strategy<Value = String> {
    (2020u16..=2030, 1u8..=12, 1u8..=28)
        .prop_map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
}

/// One concrete byte or wildcard token.
fn pattern_token() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => any::<u8>().prop_flat_map(|byte| prop_oneof![
            Just(format!("{byte:02X}")),
            Just(format!("{byte:02x}")),
        ]),
        1 => Just("?".to_owned()),
        1 => Just("??".to_owned()),
    ]
}

/// A nonempty, parseable pattern with at least one concrete byte.
fn pattern() -> impl Strategy<Value = String> {
    (
        prop::collection::vec(pattern_token(), 0..32),
        any::<u8>(),
        any::<prop::sample::Index>(),
    )
        .prop_map(|(mut tokens, concrete, index)| {
            let at = index.index(tokens.len() + 1);
            tokens.insert(at, format!("{concrete:02X}"));
            tokens.join(" ")
        })
}

/// A valid direct or RIP-relative resolution rule.
fn rule() -> impl Strategy<Value = Rule> {
    prop_oneof![
        any::<u32>().prop_map(|offset| Rule::Direct {
            offset: u64::from(offset),
        }),
        (any::<u32>(), any::<u32>()).prop_map(|(operand, next)| Rule::Rip {
            operand: u64::from(operand),
            next: u64::from(next),
        }),
    ]
}

/// A positive byte length.
fn positive_len() -> impl Strategy<Value = u64> {
    (1u32..=u32::MAX).prop_map(u64::from)
}

fn signature_entry_body() -> impl Strategy<Value = SignatureEntry> {
    (
        function_name(),
        pattern(),
        rule(),
        positive_len(),
        prop::collection::vec(question_id(), 0..=4),
        any::<bool>(),
        source(),
        source_build(),
        date(),
    )
        .prop_map(
            |(
                function,
                pattern,
                rule,
                detour_len,
                questions,
                nmspy_internal,
                source,
                source_build,
                date,
            )| {
                SignatureEntry {
                    id: String::new(),
                    function,
                    pattern,
                    rule,
                    detour_len,
                    questions,
                    nmspy_internal,
                    source,
                    source_build,
                    date,
                }
            },
        )
}

/// A signature catalog whose entry ids are distinct by construction.
fn signature_catalog() -> impl Strategy<Value = SignatureCatalog> {
    prop::collection::hash_set(signature_id(), 0..=8).prop_flat_map(|ids| {
        let ids: Vec<String> = ids.into_iter().collect();
        let count = ids.len();
        prop::collection::vec(signature_entry_body(), count).prop_map(move |bodies| {
            let entries = ids
                .iter()
                .cloned()
                .zip(bodies)
                .map(|(id, mut entry)| {
                    entry.id = id;
                    entry
                })
                .collect();
            SignatureCatalog {
                schema: SCHEMA_VERSION,
                entries,
            }
        })
    })
}

/// Hooks always have a pattern. Patches may be runtime caves with no
/// signature, or may have a real signature like a code patch.
fn ownership_kind_and_pattern() -> impl Strategy<Value = (OwnershipKind, String)> {
    prop_oneof![
        pattern().prop_map(|pattern| (OwnershipKind::Hook, pattern)),
        prop_oneof![Just(String::new()), pattern()]
            .prop_map(|pattern| (OwnershipKind::Patch, pattern)),
    ]
}

fn ownership_entry_body() -> impl Strategy<Value = OwnershipEntry> {
    (
        function_name(),
        ownership_kind_and_pattern(),
        rule(),
        positive_len(),
        source(),
        text(),
    )
        .prop_map(
            |(function, (kind, pattern), rule, len, source, note)| OwnershipEntry {
                owner: String::new(),
                name: String::new(),
                function,
                kind,
                pattern,
                rule,
                len,
                source,
                note,
            },
        )
}

/// An ownership catalog whose `(owner, name)` composite ids are distinct by
/// construction.
fn ownership_catalog() -> impl Strategy<Value = OwnershipCatalog> {
    prop::collection::hash_set((ownership_name(), ownership_name()), 0..=8).prop_flat_map(|ids| {
        let ids: Vec<(String, String)> = ids.into_iter().collect();
        let count = ids.len();
        prop::collection::vec(ownership_entry_body(), count).prop_map(move |bodies| {
            let entries = ids
                .iter()
                .cloned()
                .zip(bodies)
                .map(|((owner, name), mut entry)| {
                    entry.owner = owner;
                    entry.name = name;
                    entry
                })
                .collect();
            OwnershipCatalog {
                schema: SCHEMA_VERSION,
                nmsrs_commit: "9ebeada9bb78a0d370714909fef8481f113e3e80".to_owned(),
                entries,
            }
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 4.1, 4.2**
    ///
    /// Serializing either valid generated catalog to TOML and parsing the
    /// result recovers exactly the generated catalog.
    #[test]
    fn catalogs_toml_round_trip(
        signatures in signature_catalog(),
        ownership in ownership_catalog(),
    ) {
        let signature_toml =
            to_toml_signature_catalog(&signatures).expect("generated signature catalog serializes");
        prop_assert_eq!(parse_signature_catalog(&signature_toml), Ok(signatures));

        let ownership_toml =
            to_toml_ownership_catalog(&ownership).expect("generated ownership catalog serializes");
        prop_assert_eq!(parse_ownership_catalog(&ownership_toml), Ok(ownership));
    }
}
