//! Generation of save-backup directory names that never collide with an existing backup.

use std::collections::HashSet;

/// Returns `base` if it is unused, otherwise the first free `base-2`, `base-3`, …
///
/// `base` is the timestamped `NMS-yyyyMMdd-HHmmss` name. The numeric suffix keeps
/// a same-second backup from overwriting an existing one (Requirement 15.5).
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn next_backup_name(base: &str, existing: &HashSet<String>) -> String {
    if !existing.contains(base) {
        return base.to_string();
    }

    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn existing(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn unused_base_is_returned_unchanged() {
        let set = existing(&["NMS-20260101-120000-2", "unrelated"]);
        assert_eq!(
            next_backup_name("NMS-20260101-120000", &set),
            "NMS-20260101-120000"
        );
    }

    #[test]
    fn empty_existing_set_returns_base() {
        assert_eq!(
            next_backup_name("NMS-20260101-120000", &HashSet::new()),
            "NMS-20260101-120000"
        );
    }

    #[test]
    fn taken_base_gets_suffix_two() {
        let set = existing(&["NMS-20260101-120000"]);
        assert_eq!(
            next_backup_name("NMS-20260101-120000", &set),
            "NMS-20260101-120000-2"
        );
    }

    #[test]
    fn first_free_suffix_wins() {
        let set = existing(&[
            "NMS-20260101-120000",
            "NMS-20260101-120000-2",
            "NMS-20260101-120000-3",
        ]);
        assert_eq!(
            next_backup_name("NMS-20260101-120000", &set),
            "NMS-20260101-120000-4"
        );
    }

    #[test]
    fn gaps_in_suffixes_are_reused() {
        // `-2` is free, so `-3` being taken does not matter.
        let set = existing(&["NMS-20260101-120000", "NMS-20260101-120000-3"]);
        assert_eq!(
            next_backup_name("NMS-20260101-120000", &set),
            "NMS-20260101-120000-2"
        );
    }

    #[test]
    fn look_alike_prefixes_do_not_block_base() {
        let set = existing(&[
            "NMS-20260101-120000-old",
            "NMS-20260101-1200002",
            "XNMS-20260101-120000",
        ]);
        assert_eq!(
            next_backup_name("NMS-20260101-120000", &set),
            "NMS-20260101-120000"
        );
    }
}
