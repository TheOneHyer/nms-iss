// Feature: project-foundation, Property 6: Backup-name generation never collides with an existing backup
//! **Property 6: Backup-name generation never collides with an existing backup**
//!
//! **Validates: Requirements 15.5**

use std::collections::HashSet;

use iss_logic::backup_name::next_backup_name;
use proptest::prelude::*;

/// A timestamp in the `NMS-yyyyMMdd-HHmmss` shape the backup script uses.
fn timestamp_base() -> impl Strategy<Value = String> {
    (
        2020u32..2100,
        1u32..=12,
        1u32..=28,
        0u32..24,
        0u32..60,
        0u32..60,
    )
        .prop_map(|(year, month, day, hour, minute, second)| {
            format!("NMS-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
        })
}

/// An existing set that always contains `base` (a same-second run) plus some
/// taken `-2`, `-3`, … variants and unrelated names.
fn existing_names(base: String) -> impl Strategy<Value = HashSet<String>> {
    let suffix_base = base.clone();
    let suffixes = prop::collection::vec(2u32..40, 0..16);
    let unrelated = prop::collection::vec("[a-z0-9-]{1,24}", 0..8);

    (suffixes, unrelated).prop_map(move |(suffixes, unrelated)| {
        let mut names: HashSet<String> = suffixes
            .into_iter()
            .map(|n| format!("{suffix_base}-{n}"))
            .collect();
        names.insert(base.clone());
        names.extend(unrelated);
        names
    })
}

/// A timestamp paired with an existing-name set that already uses it.
fn case() -> impl Strategy<Value = (String, HashSet<String>)> {
    timestamp_base().prop_flat_map(|base| {
        let existing = existing_names(base.clone());
        (Just(base), existing)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The generated name is rooted at the timestamp base and never collides
    /// with an existing backup.
    #[test]
    fn result_starts_with_base_and_is_not_taken((base, existing) in case()) {
        let name = next_backup_name(&base, &existing);
        prop_assert!(name.starts_with(&base), "{name:?} does not start with {base:?}");
        prop_assert!(!existing.contains(&name), "{name:?} is already in {existing:?}");
    }
}
