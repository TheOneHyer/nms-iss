//! Detection of forbidden build artifacts (any `winhttp.dll`, compared case-insensitively).

/// The file name no build may produce, in canonical lower case.
pub const FORBIDDEN_NAME: &str = "winhttp.dll";

/// Returns every name in `names` that equals `winhttp.dll`, compared case-insensitively.
///
/// Inputs are bare file names, not paths. The match is exact apart from ASCII case:
/// `winhttp.dll.bak` or ` winhttp.dll` do not match. Matches are returned in input
/// order with their original spelling. An empty result means no forbidden artifact.
#[must_use]
pub fn find_forbidden(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter(|name| name.eq_ignore_ascii_case(FORBIDDEN_NAME))
        .map(|name| (*name).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::find_forbidden;

    #[test]
    fn matches_any_case_and_keeps_spelling() {
        let found = find_forbidden(&[
            "iss_dll.dll",
            "WinHttp.DLL",
            "winhttp.dll.bak",
            "winhttp.dll",
        ]);
        assert_eq!(
            found,
            vec!["WinHttp.DLL".to_owned(), "winhttp.dll".to_owned()]
        );
    }

    #[test]
    fn empty_input_is_clean() {
        assert_eq!(find_forbidden(&[]), Vec::<String>::new());
    }
}
