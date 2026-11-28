// Feature: project-foundation, Property 5: The winhttp artifact scanner fails exactly when a winhttp.dll is present
//! **Property 5: The winhttp artifact scanner fails exactly when a winhttp.dll is present**
//!
//! **Validates: Requirements 10.2, 10.3**

use iss_logic::artifact_scan::find_forbidden;
use proptest::prelude::*;

const FORBIDDEN: &str = "winhttp.dll";

/// Names that look like `winhttp.dll` but must never match.
const NEAR_MISSES: &[&str] = &[
    "winhttp.dll.bak",
    "xwinhttp.dll",
    "winhttp.dl",
    "winhttp_dll",
    "winhttp.dll ",
    " winhttp.dll",
    "winhttp",
    "winhttp.exe",
    "winhttp.dlll",
    "win_http.dll",
    "winhttp.dll.old",
    "awinhttp.dll",
    "winhttpdll",
];

/// Applies a per-character case mask to an ASCII string.
fn apply_case(s: &str, upper: &[bool]) -> String {
    s.chars()
        .zip(upper.iter().copied().chain(std::iter::repeat(false)))
        .map(|(c, up)| if up { c.to_ascii_uppercase() } else { c })
        .collect()
}

/// `winhttp.dll` in random case.
fn forbidden_name() -> impl Strategy<Value = String> {
    prop::collection::vec(any::<bool>(), FORBIDDEN.len())
        .prop_map(|mask| apply_case(FORBIDDEN, &mask))
}

/// A near-miss in random case.
fn near_miss_name() -> impl Strategy<Value = String> {
    (
        prop::sample::select(NEAR_MISSES),
        prop::collection::vec(any::<bool>(), 16),
    )
        .prop_map(|(base, mask)| apply_case(base, &mask))
}

/// An ordinary build-artifact file name.
fn ordinary_name() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9_-]{1,16}\\.(dll|exe|pdb|rlib|rmeta|d|lib|exp|asi)",
        "[a-zA-Z0-9_.-]{1,24}",
        Just("iss_dll.dll".to_owned()),
    ]
}

/// A set of file names that never contains `winhttp.dll`.
fn clean_names() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop_oneof![3 => ordinary_name(), 1 => near_miss_name()],
        0..24,
    )
}

/// A set of file names with or without `winhttp.dll` entries in random case.
fn mixed_names() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop_oneof![6 => ordinary_name(), 3 => near_miss_name(), 1 => forbidden_name()],
        0..24,
    )
}

fn is_forbidden(name: &str) -> bool {
    name.eq_ignore_ascii_case(FORBIDDEN)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Fails (non-empty result) iff some name is `winhttp.dll` case-insensitively,
    /// and every reported name is one of the offending input names.
    #[test]
    fn reports_exactly_the_winhttp_artifacts(names in mixed_names()) {
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let found = find_forbidden(&refs);
        let expected: Vec<&str> = refs.iter().copied().filter(|n| is_forbidden(n)).collect();

        prop_assert_eq!(found.is_empty(), expected.is_empty());
        for name in &found {
            prop_assert!(is_forbidden(name), "reported a non-matching name: {name:?}");
            prop_assert!(refs.contains(&name.as_str()), "reported a name not in the input: {name:?}");
        }
        for name in &expected {
            prop_assert!(found.iter().any(|f| f == name), "missed offending name: {name:?}");
        }
    }

    /// A set with a `winhttp.dll` inserted at a random position always fails and names it.
    #[test]
    fn inserted_winhttp_is_always_found(
        mut names in clean_names(),
        bad in forbidden_name(),
        pos in any::<prop::sample::Index>(),
    ) {
        let at = pos.index(names.len() + 1);
        names.insert(at, bad.clone());
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let found = find_forbidden(&refs);
        prop_assert!(found.contains(&bad), "missed {bad:?} in {names:?}");
    }

    /// Sets made only of ordinary names and near-misses never fail.
    #[test]
    fn near_misses_never_match(names in clean_names()) {
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        prop_assert!(refs.iter().all(|n| !is_forbidden(n)));
        prop_assert!(find_forbidden(&refs).is_empty(), "false positive in {names:?}");
    }
}
