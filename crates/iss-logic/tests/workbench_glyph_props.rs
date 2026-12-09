// Feature: probe-workbench, Property 12: Glyph escaping and ASCII identity
//! Property 12: Glyph escaping and ASCII identity.
//!
//! **Validates: Requirements 16.10, 19.1**
//!
//! Generated Unicode scalar values include empty strings, controls, ASCII,
//! non-ASCII BMP characters, and non-BMP characters. Generated coverage
//! predicates accept all, none, ASCII, BMP, explicit allow/reject lists, or a
//! code-point modulus. Each scalar is checked independently, the complete
//! escaped string is compared with an independent rendering, and independent
//! strings verify concatenation. All rendering calls are wrapped so a panic
//! fails the property. Printable ASCII is also rendered with full coverage to
//! verify the required identity behavior.

use iss_logic::workbench_theme::escape_undrawable;
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;

#[derive(Debug, Clone)]
enum Coverage {
    All,
    None,
    Ascii,
    Bmp,
    Allow(Vec<char>),
    Reject(Vec<char>),
    CodePointModulo { modulus: u32, remainder: u32 },
}

impl Coverage {
    fn allows(&self, character: char) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Ascii => character.is_ascii(),
            Self::Bmp => u32::from(character) <= 0xFFFF,
            Self::Allow(allowed) => allowed.contains(&character),
            Self::Reject(rejected) => !rejected.contains(&character),
            Self::CodePointModulo { modulus, remainder } => {
                u32::from(character) % modulus == *remainder
            }
        }
    }
}

fn unicode_scalar() -> impl Strategy<Value = char> {
    prop_oneof![
        8 => any::<char>(),
        1 => prop::sample::select(vec![
            '\u{0}',
            '\u{7F}',
            '[',
            ']',
            'A',
            '\u{80}',
            '\u{7FF}',
            '\u{800}',
            '\u{D7FF}',
            '\u{E000}',
            '\u{FFFF}',
            '\u{10000}',
            '\u{1F600}',
            '\u{10FFFF}',
        ]),
    ]
}

fn unicode_text() -> impl Strategy<Value = String> {
    prop::collection::vec(unicode_scalar(), 0..48)
        .prop_map(|characters| characters.into_iter().collect())
}

fn printable_ascii_text() -> impl Strategy<Value = String> {
    prop::collection::vec(0x20u8..=0x7E, 0..64)
        .prop_map(|bytes| bytes.into_iter().map(char::from).collect())
}

fn listed_characters() -> impl Strategy<Value = Vec<char>> {
    prop::collection::vec(unicode_scalar(), 0..16)
}

fn coverage() -> impl Strategy<Value = Coverage> {
    prop_oneof![
        1 => Just(Coverage::All),
        1 => Just(Coverage::None),
        2 => Just(Coverage::Ascii),
        2 => Just(Coverage::Bmp),
        2 => listed_characters().prop_map(Coverage::Allow),
        2 => listed_characters().prop_map(Coverage::Reject),
        2 => (2u32..16).prop_flat_map(|modulus| {
            (Just(modulus), 0..modulus).prop_map(|(modulus, remainder)| {
                Coverage::CodePointModulo { modulus, remainder }
            })
        }),
    ]
}

fn render_without_panic(text: &str, coverage: &Coverage) -> Result<String, TestCaseError> {
    std::panic::catch_unwind(|| escape_undrawable(text, |character| coverage.allows(character)))
        .map_err(|_| TestCaseError::fail(format!("escape_undrawable({text:?}) panicked")))
}

fn expected_token(character: char) -> String {
    format!("[U+{:04X}]", u32::from(character))
}

fn expected_rendering(text: &str, coverage: &Coverage) -> String {
    let mut rendered = String::new();
    for character in text.chars() {
        if coverage.allows(character) {
            rendered.push(character);
        } else {
            rendered.push_str(&expected_token(character));
        }
    }
    rendered
}

fn assert_upper_hex_token(character: char) -> Result<(), TestCaseError> {
    let token = expected_token(character);
    let hex = token
        .strip_prefix("[U+")
        .and_then(|value| value.strip_suffix(']'))
        .ok_or_else(|| TestCaseError::fail(format!("malformed token {token:?}")))?;
    prop_assert!(
        hex.len() >= 4,
        "{} must have at least four hex digits",
        token
    );
    prop_assert!(
        hex.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte)),
        "{} must use uppercase hexadecimal",
        token
    );
    prop_assert_eq!(hex, format!("{:04X}", u32::from(character)));
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 16.10, 19.1**
    #[test]
    fn glyph_escaping_preserves_covered_scalars_and_escapes_rejected_scalars(
        text in unicode_text(),
        suffix in unicode_text(),
        coverage in coverage(),
        ascii_text in printable_ascii_text(),
    ) {
        let rendered = render_without_panic(&text, &coverage)?;
        prop_assert_eq!(&rendered, &expected_rendering(&text, &coverage));

        // Each accepted scalar is copied unchanged and each rejected scalar
        // becomes exactly one uppercase-hex token, including non-BMP values.
        for character in text.chars() {
            let single = character.to_string();
            let single_rendered = render_without_panic(&single, &coverage)?;
            if coverage.allows(character) {
                prop_assert_eq!(&single_rendered, &single);
            } else {
                prop_assert_eq!(&single_rendered, &expected_token(character));
                assert_upper_hex_token(character)?;
            }
        }

        // Escaping is a per-scalar transformation, so splitting and joining
        // the input cannot change the result.
        let combined = format!("{text}{suffix}");
        let combined_rendered = render_without_panic(&combined, &coverage)?;
        let suffix_rendered = render_without_panic(&suffix, &coverage)?;
        let concatenated = format!("{rendered}{suffix_rendered}");
        prop_assert_eq!(combined_rendered, concatenated);

        // Printable ASCII has complete coverage and is therefore untouched.
        let ascii_identity = std::panic::catch_unwind(|| escape_undrawable(&ascii_text, |_| true))
            .map_err(|_| TestCaseError::fail("ASCII identity rendering panicked"))?;
        prop_assert_eq!(&ascii_identity, &ascii_text);

        let all_printable: String = (0x20u8..=0x7E).map(char::from).collect();
        prop_assert_eq!(escape_undrawable(&all_printable, |_| true), all_printable);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_bmp_scalars_use_the_complete_uppercase_code_point() {
        let text = "A\u{1F600}\u{10FFFF}";
        let rendered = escape_undrawable(text, |character| character.is_ascii());
        assert_eq!(rendered, "A[U+1F600][U+10FFFF]");
        for character in ['\u{1F600}', '\u{10FFFF}'] {
            assert_upper_hex_token(character).expect("uppercase token");
        }
    }
}
