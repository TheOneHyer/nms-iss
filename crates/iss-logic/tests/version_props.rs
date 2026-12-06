// Feature: project-foundation, Property 7: Version comparison is a total order driving the doctor's fail rule
//! **Property 7: Version comparison is a total order driving the doctor's fail rule**
//!
//! **Validates: Requirements 1.7, 21.8**

use std::cmp::Ordering;

use iss_logic::version::{NMSPY_TOOL, Status, Version, classify};
use proptest::prelude::*;

/// Required tools other than `nmspy`, whose rule is a plain minimum.
const REQUIRED_TOOLS: &[&str] = &[
    "rustc",
    "cargo",
    "rustup",
    "git",
    "gh",
    "python",
    "pwsh",
    "cargo-deny",
    "msvc",
];

/// Reference ordering: compare left to right, missing trailing components count as zero.
fn model_cmp(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    (0..len)
        .map(|i| {
            let x = a.get(i).copied().unwrap_or(0);
            let y = b.get(i).copied().unwrap_or(0);
            x.cmp(&y)
        })
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Small components so equal and trailing-zero cases come up often.
fn components() -> impl Strategy<Value = Vec<u64>> {
    prop::collection::vec(prop_oneof![3 => 0u64..4, 1 => 0u64..200], 1..5)
}

/// A version string and the components it must parse to.
fn version_string() -> impl Strategy<Value = (String, Vec<u64>)> {
    prop_oneof![
        // Dotted numeric, e.g. `1.100.1`.
        components().prop_map(|c| {
            let s = c.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
            (s, c)
        }),
        // Git for Windows, e.g. `2.53.0.windows.2`; the text segment is skipped.
        (0u64..4, 0u64..80, 0u64..3, 0u64..4)
            .prop_map(|(a, b, c, d)| { (format!("{a}.{b}.{c}.windows.{d}"), vec![a, b, c, d]) }),
        // ISO date, e.g. `2026-05-27`.
        (2020u64..2030, 1u64..=12, 1u64..=28)
            .prop_map(|(y, m, d)| { (format!("{y:04}-{m:02}-{d:02}"), vec![y, m, d]) }),
    ]
}

/// A version built either directly from components or by parsing its string form,
/// paired with the components the model compares.
fn version() -> impl Strategy<Value = (Version, Vec<u64>)> {
    prop_oneof![
        components().prop_map(|c| (Version::new(c.clone()), c)),
        version_string().prop_map(|(s, c)| {
            let v = Version::parse(&s).unwrap_or_else(|e| panic!("{s:?} must parse: {e}"));
            (v, c)
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Parsing a string form yields a version equal to the structured value.
    #[test]
    fn parsed_string_equals_structured((s, c) in version_string()) {
        let parsed: Version = s.parse().unwrap_or_else(|e| panic!("{s:?} must parse: {e}"));
        prop_assert_eq!(parsed.cmp(&Version::new(c.clone())), Ordering::Equal, "{:?} vs {:?}", s, c);
    }

    /// Comparison agrees with the reference ordering and with `==`.
    #[test]
    fn comparison_matches_model((a, ca) in version(), (b, cb) in version()) {
        let expected = model_cmp(&ca, &cb);
        prop_assert_eq!(a.cmp(&b), expected);
        prop_assert_eq!(a.partial_cmp(&b), Some(expected));
        prop_assert_eq!(a == b, expected == Ordering::Equal);
    }

    /// Total-order laws: reflexive, antisymmetric, transitive, total.
    #[test]
    fn comparison_is_a_total_order((a, _) in version(), (b, _) in version(), (c, _) in version()) {
        // Reflexive (compared against a copy so the check is not trivially `x == x`).
        let same = a.clone();
        prop_assert_eq!(a.cmp(&same), Ordering::Equal);
        prop_assert!(a == same);
        // Total, and consistent in both directions.
        prop_assert_eq!(a.cmp(&b), b.cmp(&a).reverse());
        prop_assert!(a <= b || b <= a);
        // Antisymmetric.
        if a <= b && b <= a {
            prop_assert!(a == b);
        }
        // Transitive.
        if a <= b && b <= c {
            prop_assert!(a <= c, "{:?} <= {:?} <= {:?}", a, b, c);
        }
        if a < b && b < c {
            prop_assert!(a < c, "{:?} < {:?} < {:?}", a, b, c);
        }
    }

    /// For a required tool: `Fail` iff missing or found < min, otherwise `Ok`.
    #[test]
    fn required_tool_fails_iff_missing_or_too_old(
        tool in prop::sample::select(REQUIRED_TOOLS),
        found in prop::option::weighted(0.85, version()),
        (min, cmin) in version(),
    ) {
        let status = classify(tool, found.as_ref().map(|(v, _)| v), &min);
        let expected = match &found {
            None => Status::Fail,
            Some((_, cf)) if model_cmp(cf, &cmin) == Ordering::Less => Status::Fail,
            Some(_) => Status::Ok,
        };
        prop_assert_eq!(status, expected, "tool {} found {:?} min {:?}", tool, found, min);
    }

    /// For `nmspy`: a present version that differs from the pin is `Warn`, never `Fail`;
    /// an exact match is `Ok`; a missing `nmspy` is a missing required tool (`Fail`).
    #[test]
    fn nmspy_mismatch_is_only_a_warning(
        found in prop::option::weighted(0.85, version()),
        (min, cmin) in version(),
    ) {
        let status = classify(NMSPY_TOOL, found.as_ref().map(|(v, _)| v), &min);
        let expected = match &found {
            None => Status::Fail,
            Some((_, cf)) if model_cmp(cf, &cmin) == Ordering::Equal => Status::Ok,
            Some(_) => Status::Warn,
        };
        prop_assert_eq!(status, expected, "nmspy found {:?} min {:?}", found, min);
    }
}
