// Feature: diagnosis-probes, Property 12: Overlap equals interval intersection or name equality
//! Property tests for candidate/NMS.rs-owned overlap detection.

use std::ops::Range;

use iss_logic::overlap::{Overlap, OverlapReason, ResolvedRange, find_overlaps};
use proptest::prelude::*;

/// A function name from a small pool, often decorated with whitespace or a
/// different case so name-equality cases occur regularly.
fn function_name() -> impl Strategy<Value = String> {
    let pooled = (
        prop::sample::select(&[
            "cGcInventoryStore::Add",
            "cGcInventoryStore::Remove",
            "cGcInventoryStore::Take",
            "cGcInventoryContainer::Update",
            "SharedFunction",
            "alpha",
            "Beta",
        ]),
        prop::sample::select(&["as-is", "upper", "lower"]),
        "[ \t]{0,2}",
        "[ \t]{0,2}",
    )
        .prop_map(|(name, style, lead, trail)| {
            let core = match style {
                "upper" => name.to_uppercase(),
                "lower" => name.to_lowercase(),
                _ => name.to_owned(),
            };
            format!("{lead}{core}{trail}")
        });

    prop_oneof![
        6 => pooled,
        1 => "[A-Za-z0-9_: ]{0,24}",
        1 => Just(String::new()),
    ]
}

/// Resolved half-open byte ranges, small enough that independent entries often
/// intersect, plus wide arbitrary values.
fn optional_range() -> impl Strategy<Value = Option<Range<u64>>> {
    let range = prop_oneof![
        4 => (0u64..512, 1u64..64).prop_map(|(start, len)| start..start + len),
        1 => (any::<u64>(), 1u64..1024)
            .prop_map(|(start, len)| start..start.saturating_add(len)),
    ];
    prop_oneof![
        1 => Just(None),
        3 => range.prop_map(Some),
    ]
}

/// A generated entry list with stable, distinct catalog ids.
fn entries(prefix: &'static str) -> impl Strategy<Value = Vec<ResolvedRange>> {
    prop::collection::vec((function_name(), optional_range()), 0..8).prop_map(move |generated| {
        generated
            .into_iter()
            .enumerate()
            .map(|(index, (function, range))| ResolvedRange {
                id: format!("{prefix}.{index}"),
                function,
                range,
            })
            .collect()
    })
}

/// The naive reference from the design: one finding per pair, in candidate
/// then owned order, using the half-open interval formula and trimmed,
/// case-folded name equality; range wins when both rules match.
fn naive_find_overlaps(candidates: &[ResolvedRange], owned: &[ResolvedRange]) -> Vec<Overlap> {
    let mut findings = Vec::new();
    for candidate in candidates {
        for owned_entry in owned {
            let range_hit = match (&candidate.range, &owned_entry.range) {
                (Some(a), Some(b)) => a.start < b.end && b.start < a.end,
                _ => false,
            };
            let name_hit = candidate.function.trim().to_lowercase()
                == owned_entry.function.trim().to_lowercase();

            let reason = if range_hit {
                Some(OverlapReason::Range)
            } else if name_hit {
                Some(OverlapReason::Name)
            } else {
                None
            };

            if let Some(reason) = reason {
                findings.push(Overlap::new(
                    candidate.id.clone(),
                    owned_entry.id.clone(),
                    reason,
                ));
            }
        }
    }
    findings
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 5.8, 5.9**
    #[test]
    fn overlap_equals_interval_intersection_or_name_equality(
        candidates in entries("cand"),
        owned in entries("owned"),
    ) {
        let expected = naive_find_overlaps(&candidates, &owned);
        prop_assert_eq!(find_overlaps(&candidates, &owned), expected);
    }
}
