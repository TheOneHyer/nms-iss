//! Overlap detection between candidate signature ranges and NMS.rs-owned ranges.
//!
//! A candidate conflicts with an owned entry when their resolved half-open byte
//! ranges intersect or when their function names are equal after trimming and
//! case-folding. Name comparison also runs when either signature did not
//! resolve, so an unresolved entry cannot hide a function-level conflict.

use std::ops::Range;

/// One candidate or ownership entry, with its resolved byte range when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRange {
    /// Catalog identifier for this entry.
    pub id: String,
    /// Game function name used by the name-overlap rule.
    pub function: String,
    /// Resolved half-open byte range, or `None` when the signature did not resolve.
    pub range: Option<Range<u64>>,
}

/// Why [`find_overlaps`] reports a candidate and owned entry as overlapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlapReason {
    /// The resolved half-open byte ranges intersect.
    Range,
    /// The trimmed, case-folded function names are equal.
    Name,
}

impl OverlapReason {
    /// The scan-report spelling of this reason.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Range => "range",
            Self::Name => "name",
        }
    }
}

/// Short name for [`OverlapReason`].
pub type Reason = OverlapReason;

/// One overlap finding, naming the candidate and owned catalog entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
    /// The candidate catalog id.
    pub candidate: String,
    /// The owned catalog id.
    pub owned: String,
    /// Which rule produced this finding.
    pub reason: OverlapReason,
}

impl Overlap {
    /// Builds a finding from the candidate and owned catalog ids.
    #[must_use]
    pub fn new(
        candidate: impl Into<String>,
        owned: impl Into<String>,
        reason: OverlapReason,
    ) -> Self {
        Self {
            candidate: candidate.into(),
            owned: owned.into(),
            reason,
        }
    }

    /// The candidate catalog id.
    #[must_use]
    pub fn candidate_id(&self) -> &str {
        &self.candidate
    }

    /// The owned catalog id.
    #[must_use]
    pub fn owned_id(&self) -> &str {
        &self.owned
    }
}

/// Reports every candidate/owned pair whose byte ranges intersect or names match.
///
/// Results follow candidate order, then owned-entry order. Each pair appears at
/// most once: when both rules match, the finding carries
/// [`OverlapReason::Range`]. Two half-open ranges intersect exactly when
/// `a.start < b.end && b.start < a.end`, so touching ranges such as `[0, 16)`
/// and `[16, 32)` do not overlap.
#[must_use]
pub fn find_overlaps(candidates: &[ResolvedRange], owned: &[ResolvedRange]) -> Vec<Overlap> {
    let mut overlaps = Vec::new();
    for candidate in candidates {
        for owned_entry in owned {
            let reason = if ranges_intersect(candidate.range.as_ref(), owned_entry.range.as_ref()) {
                Some(OverlapReason::Range)
            } else if function_names_match(&candidate.function, &owned_entry.function) {
                Some(OverlapReason::Name)
            } else {
                None
            };

            if let Some(reason) = reason {
                overlaps.push(Overlap::new(
                    candidate.id.clone(),
                    owned_entry.id.clone(),
                    reason,
                ));
            }
        }
    }
    overlaps
}

/// The half-open interval intersection predicate from the design.
fn ranges_intersect(a: Option<&Range<u64>>, b: Option<&Range<u64>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.start < b.end && b.start < a.end,
        _ => false,
    }
}

/// Function names compare equal after trimming and Unicode case-folding.
fn function_names_match(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::{Overlap, OverlapReason, ResolvedRange, find_overlaps};

    fn entry(id: &str, function: &str, range: Option<std::ops::Range<u64>>) -> ResolvedRange {
        ResolvedRange {
            id: id.to_owned(),
            function: function.to_owned(),
            range,
        }
    }

    #[test]
    fn touching_ranges_do_not_overlap() {
        let candidates = [entry("sig.a", "FunctionA", Some(0x1000..0x1010))];
        let owned = [entry("owner.a/patch", "FunctionB", Some(0x1010..0x1020))];

        assert_eq!(find_overlaps(&candidates, &owned), Vec::new());
    }

    #[test]
    fn contained_range_overlaps_with_range_reason() {
        let candidates = [entry("sig.a", "FunctionA", Some(0x1000..0x1020))];
        let owned = [entry("owner.a/patch", "FunctionB", Some(0x1008..0x1010))];

        assert_eq!(
            find_overlaps(&candidates, &owned),
            vec![Overlap::new("sig.a", "owner.a/patch", OverlapReason::Range)]
        );
    }

    #[test]
    fn name_only_overlap_uses_unresolved_entries() {
        let candidates = [entry("sig.a", "cGcInventoryStore::Add", None)];
        let owned = [entry(
            "QuickTransferAll/ADD",
            "cGcInventoryStore::Add",
            None,
        )];

        assert_eq!(
            find_overlaps(&candidates, &owned),
            vec![Overlap::new(
                "sig.a",
                "QuickTransferAll/ADD",
                OverlapReason::Name
            )]
        );
    }

    #[test]
    fn name_comparison_ignores_case_and_surrounding_whitespace() {
        let candidates = [entry(
            "sig.a",
            "  cGcInventoryStore::Add\t",
            Some(0x1000..0x1010),
        )];
        let owned = [entry(
            "QuickTransferAll/ADD",
            "CGcInventoryStore::add",
            Some(0x2000..0x2010),
        )];

        assert_eq!(
            find_overlaps(&candidates, &owned),
            vec![Overlap::new(
                "sig.a",
                "QuickTransferAll/ADD",
                OverlapReason::Name
            )]
        );
    }

    #[test]
    fn one_unresolved_entry_can_still_match_by_name() {
        let candidates = [entry("sig.a", "SharedName", Some(0x1000..0x1010))];
        let owned = [entry("owner.a/hook", " sharedname ", None)];

        assert_eq!(
            find_overlaps(&candidates, &owned),
            vec![Overlap::new("sig.a", "owner.a/hook", OverlapReason::Name)]
        );
    }

    #[test]
    fn range_reason_takes_precedence_when_both_rules_match() {
        let candidates = [entry("sig.a", "SameName", Some(0x1000..0x1010))];
        let owned = [entry("owner.a/hook", " samename ", Some(0x1008..0x1018))];

        assert_eq!(
            find_overlaps(&candidates, &owned),
            vec![Overlap::new("sig.a", "owner.a/hook", OverlapReason::Range)]
        );
    }
}
