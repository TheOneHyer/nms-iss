// Feature: project-foundation, Property 4: Path-guard classifier flags every protected path and only those
//! **Property 4: Path-guard classifier flags every protected path and only those**
//!
//! **Validates: Requirements 18.2**

use iss_logic::path_guard::{Decision, classify};
use proptest::prelude::*;

#[derive(Debug, serde::Deserialize)]
struct VectorFile {
    vectors: Vec<TestVector>,
}

#[derive(Debug, serde::Deserialize)]
struct TestVector {
    name: String,
    path: String,
    roots: Vec<String>,
    #[serde(default)]
    name_patterns: Vec<String>,
    expected: String,
}

/// A case-variation and separator/quote decoration applied to a generated path.
#[derive(Debug, Clone, Copy)]
enum Quotes {
    None,
    Double,
    Single,
}

/// A path-safe segment that can never be `.` or `..`.
fn path_segment() -> impl Strategy<Value = String> {
    "[a-z0-9][a-z0-9 _-]{0,10}"
}

/// A generated protected root and its component segments.
fn root_path() -> impl Strategy<Value = String> {
    (
        prop::sample::select(&["C:", "D:", "E:"]),
        prop::collection::vec(path_segment(), 1..4),
    )
        .prop_map(|(drive, segments)| format!("{drive}\\{}", segments.join("\\")))
}

/// A relative path appended below a generated root.
fn relative_path() -> impl Strategy<Value = String> {
    prop::collection::vec(path_segment(), 0..4).prop_map(|segments| segments.join("\\"))
}

/// A non-empty relative path used when a generated case must stay outside.
fn outside_leaf() -> impl Strategy<Value = String> {
    prop::collection::vec(path_segment(), 1..4).prop_map(|segments| segments.join("\\"))
}

/// A path that resolves below `root`, including dot-segment variants.
fn under_root_case() -> impl Strategy<Value = (String, String)> {
    (
        root_path(),
        relative_path(),
        prop::sample::select(&["plain", "dot", "dotdot-inside", "dotdot-root"]),
    )
        .prop_map(|(root, relative, shape)| {
            let raw = match shape {
                "plain" if relative.is_empty() => root.clone(),
                "plain" => format!("{root}\\{relative}"),
                "dot" if relative.is_empty() => format!("{root}\\child\\."),
                "dot" => format!("{root}\\.\\{relative}"),
                "dotdot-inside" => format!("{root}\\scratch\\..\\{relative}"),
                "dotdot-root" => format!("{root}\\scratch\\.."),
                _ => unreachable!("unknown generated shape"),
            };
            (raw, root)
        })
}

/// A path that does not resolve below `root`, including look-alike prefixes,
/// a different drive, and `..` segments that escape the root.
fn outside_root_case() -> impl Strategy<Value = (String, String)> {
    (
        root_path(),
        outside_leaf(),
        prop::sample::select(&[
            "different-drive",
            "lookalike-prefix",
            "escape-one",
            "escape-two",
        ]),
    )
        // Both escape shapes resolve to the root's parent followed by `leaf`.
        // Reject the rare case where `leaf` climbs straight back into the root.
        .prop_filter(
            "escaping leaf must not resolve below the root",
            |(root, leaf, shape)| match *shape {
                "escape-one" | "escape-two" => root.rsplit('\\').next() != leaf.split('\\').next(),
                _ => true,
            },
        )
        .prop_map(|(root, leaf, shape)| {
            let raw = match shape {
                "different-drive" => format!("Z:\\outside\\{leaf}"),
                "lookalike-prefix" => format!("{root}X\\{leaf}"),
                "escape-one" => format!("{root}\\..\\{leaf}"),
                "escape-two" => format!("{root}\\scratch\\..\\..\\{leaf}"),
                _ => unreachable!("unknown generated shape"),
            };
            (raw, root)
        })
}

/// Randomizes ASCII case, slash direction, surrounding quotes, and a trailing
/// separator. The trailing separator is placed inside any surrounding quotes.
fn apply_variants(raw: String) -> impl Strategy<Value = String> {
    let char_count = raw.chars().count();
    (
        prop::collection::vec(any::<bool>(), char_count),
        prop::collection::vec(any::<bool>(), char_count),
        prop::sample::select(&[Quotes::None, Quotes::Double, Quotes::Single]),
        any::<bool>(),
        prop::sample::select(&['\\', '/']),
    )
        .prop_map(
            move |(case_mask, slash_mask, quotes, trailing, trailing_sep)| {
                let cased: String = raw
                    .chars()
                    .zip(case_mask.into_iter().chain(std::iter::repeat(false)))
                    .map(|(c, upper)| if upper { c.to_ascii_uppercase() } else { c })
                    .collect();
                let slashed: String = cased
                    .chars()
                    .zip(slash_mask.into_iter().chain(std::iter::repeat(false)))
                    .map(|(c, forward)| if c == '\\' && forward { '/' } else { c })
                    .collect();
                let mut body = slashed;
                if trailing {
                    body.push(trailing_sep);
                }
                match quotes {
                    Quotes::None => body,
                    Quotes::Double => format!("\"{body}\""),
                    Quotes::Single => format!("'{body}'"),
                }
            },
        )
}

fn under_root_with_variants() -> impl Strategy<Value = (String, String)> {
    under_root_case().prop_flat_map(|(raw, root)| (apply_variants(raw), Just(root)))
}

fn outside_root_with_variants() -> impl Strategy<Value = (String, String)> {
    outside_root_case().prop_flat_map(|(raw, root)| (apply_variants(raw), Just(root)))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Every generated path that resolves under its generated root asks,
    /// regardless of case, slash direction, quotes, trailing separators, or
    /// dot-segment decoration.
    #[test]
    fn protected_paths_always_ask((path, root) in under_root_with_variants()) {
        let roots = [root.as_str()];
        prop_assert_eq!(classify(&path, &roots, &[]), Decision::Ask);
    }

    /// Every generated path outside the root allows, including look-alike
    /// prefixes and paths whose `..` segments escape the root.
    #[test]
    fn outside_paths_always_allow((path, root) in outside_root_with_variants()) {
        let roots = [root.as_str()];
        prop_assert_eq!(classify(&path, &roots, &[]), Decision::Allow);
    }
}

/// Every shared vector must match the Rust classifier. The PowerShell guard
/// suite (task 12.4) consumes the same file so the two implementations agree.
#[test]
fn every_shared_vector_matches_expected_decision() {
    let file: VectorFile =
        serde_json::from_str(include_str!("../../../tools/guard/test-vectors.json"))
            .expect("shared path-guard vectors are valid JSON");
    assert!(!file.vectors.is_empty(), "shared vector file is empty");

    for vector in &file.vectors {
        let expected = match vector.expected.as_str() {
            "ask" => Decision::Ask,
            "allow" => Decision::Allow,
            other => panic!(
                "vector {:?} has invalid expected value {other:?}",
                vector.name
            ),
        };
        let roots: Vec<&str> = vector.roots.iter().map(String::as_str).collect();
        let name_patterns: Vec<&str> = vector.name_patterns.iter().map(String::as_str).collect();
        assert_eq!(
            classify(&vector.path, &roots, &name_patterns),
            expected,
            "vector {:?}: path={:?} roots={:?} name_patterns={:?}",
            vector.name,
            vector.path,
            vector.roots,
            vector.name_patterns
        );
    }
}
