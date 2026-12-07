//! Byte-signature patterns: parsing, rendering, matching, and match classification.
//!
//! A pattern is a sequence of concrete bytes and wildcards such as
//! `48 89 5C 24 ? 48 89 74 24 ?`. `?` and `??` both match any single byte, as in
//! the pyMHF/NMS.rs text form. Matching anchors on the longest concrete byte run
//! with `memchr::memmem`, then verifies the whole pattern at each anchor hit.

use std::fmt;

pub use crate::catalogs::Rule;
pub use crate::pe_image::{Resolution, resolve};

/// Maximum number of tokens a signature pattern may contain.
///
/// This keeps catalogs to signatures rather than binary excerpts (Requirement 4.5).
pub const MAX_TOKENS: usize = 512;

/// Why a signature pattern string was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    /// The input contains no tokens.
    Empty,
    /// Every token is a wildcard, so there is no concrete byte to anchor on.
    AllWildcards,
    /// A token is not two hex digits, `?`, or `??`.
    InvalidToken {
        /// The offending token, exactly as written.
        token: String,
    },
    /// The pattern has more than [`MAX_TOKENS`] tokens.
    TooManyTokens {
        /// The number of tokens in the rejected pattern.
        count: usize,
    },
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("signature pattern is empty"),
            Self::AllWildcards => f.write_str("signature pattern has no concrete byte"),
            Self::InvalidToken { token } => write!(
                f,
                "invalid signature token {token:?}: expected two hex digits, `?` or `??`"
            ),
            Self::TooManyTokens { count } => write!(
                f,
                "signature pattern has {count} tokens, at most {MAX_TOKENS} are allowed"
            ),
        }
    }
}

impl std::error::Error for PatternError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Token {
    Byte(u8),
    Wildcard,
}

impl Token {
    fn parse(text: &str) -> Option<Self> {
        if text == "?" || text == "??" {
            return Some(Self::Wildcard);
        }
        if text.len() == 2 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return u8::from_str_radix(text, 16).ok().map(Self::Byte);
        }
        None
    }

    fn concrete(self) -> Option<u8> {
        match self {
            Self::Byte(b) => Some(b),
            Self::Wildcard => None,
        }
    }
}

/// A parsed byte signature.
///
/// `?` and `??` are equivalent wildcards. Equality is over the parsed tokens, so
/// `Pattern::parse("48 ?") == Pattern::parse("48 ??")`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Pattern {
    tokens: Vec<Token>,
}

impl Pattern {
    /// Parses a pattern from the pyMHF/NMS.rs text form.
    ///
    /// Tokens are separated by any ASCII whitespace (space, tab, line feed,
    /// vertical tab, form feed, carriage return); runs of whitespace are
    /// equivalent to one separator. A token is two hex digits, `?`, or `??`.
    /// The pattern must contain at least one token and one concrete byte and at
    /// most [`MAX_TOKENS`] tokens.
    pub fn parse(text: &str) -> Result<Self, PatternError> {
        let raw: Vec<&str> = text
            .split(is_token_separator)
            .filter(|token| !token.is_empty())
            .collect();
        if raw.is_empty() {
            return Err(PatternError::Empty);
        }
        if raw.len() > MAX_TOKENS {
            return Err(PatternError::TooManyTokens { count: raw.len() });
        }

        let mut tokens = Vec::with_capacity(raw.len());
        for token in raw {
            match Token::parse(token) {
                Some(token) => tokens.push(token),
                None => {
                    return Err(PatternError::InvalidToken {
                        token: token.to_owned(),
                    });
                }
            }
        }

        if !tokens.iter().any(|token| token.concrete().is_some()) {
            return Err(PatternError::AllWildcards);
        }
        Ok(Self { tokens })
    }

    /// Byte range of the longest run of concrete tokens.
    ///
    /// Parsing guarantees at least one concrete byte, so the range is non-empty.
    /// Ties go to the first run.
    fn anchor_range(&self) -> std::ops::Range<usize> {
        let mut best = 0..0;
        let mut i = 0;
        while i < self.tokens.len() {
            if self.tokens[i].concrete().is_none() {
                i += 1;
                continue;
            }
            let start = i;
            while i < self.tokens.len() && self.tokens[i].concrete().is_some() {
                i += 1;
            }
            if i - start > best.len() {
                best = start..i;
            }
        }
        best
    }

    /// Checks the full pattern against `hay` at `start`.
    fn matches_at(&self, hay: &[u8], start: usize) -> bool {
        self.tokens.iter().enumerate().all(|(i, token)| {
            token
                .concrete()
                .is_none_or(|byte| hay.get(start + i) == Some(&byte))
        })
    }
}

impl fmt::Display for Pattern {
    /// Renders single-space-separated `XX` uppercase bytes and `??` wildcards.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, token) in self.tokens.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            match token {
                Token::Byte(byte) => write!(f, "{byte:02X}")?,
                Token::Wildcard => f.write_str("??")?,
            }
        }
        Ok(())
    }
}

/// ASCII whitespace separates pattern tokens.
///
/// `str::split_ascii_whitespace` omits vertical tab, so the full ASCII
/// whitespace set is listed explicitly.
fn is_token_separator(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r')
}

/// Returns every offset in `hay` where `pattern` matches, in ascending order.
///
/// The longest concrete run is searched with `memchr::memmem`; each anchor hit
/// is verified against the whole pattern. Overlapping occurrences are included,
/// so the result equals a naive full scan.
#[must_use]
pub fn find_all(pattern: &Pattern, hay: &[u8]) -> Vec<usize> {
    let anchor_range = pattern.anchor_range();
    let anchor_offset = anchor_range.start;
    let anchor: Vec<u8> = pattern.tokens[anchor_range]
        .iter()
        .filter_map(|token| token.concrete())
        .collect();
    let finder = memchr::memmem::Finder::new(&anchor);

    let mut hits = Vec::new();
    let mut from = 0;
    while from < hay.len() {
        let Some(found) = finder.find(&hay[from..]) else {
            break;
        };
        let anchor_at = from + found;
        let start = anchor_at.checked_sub(anchor_offset);
        if let Some(start) = start {
            let fits = start
                .checked_add(pattern.tokens.len())
                .is_some_and(|end| end <= hay.len());
            if fits && pattern.matches_at(hay, start) {
                hits.push(start);
            }
        }
        // Advance one byte so overlapping anchor occurrences are not skipped.
        from = anchor_at + 1;
    }
    hits
}

/// How many times a signature matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchStatus {
    /// No match.
    Missing,
    /// Exactly one match.
    Unique,
    /// More than one match; holds the match count.
    Ambiguous(usize),
}

/// Classifies a match count: `0 → missing`, `1 → unique`, `n>1 → ambiguous(n)`.
#[must_use]
pub const fn classify(count: usize) -> MatchStatus {
    match count {
        0 => MatchStatus::Missing,
        1 => MatchStatus::Unique,
        n => MatchStatus::Ambiguous(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bytes_and_wildcards() {
        let pattern = Pattern::parse("48 8b ? ?? 05").expect("valid pattern");
        assert_eq!(pattern.tokens.len(), 5);
        assert_eq!(
            pattern.tokens,
            vec![
                Token::Byte(0x48),
                Token::Byte(0x8B),
                Token::Wildcard,
                Token::Wildcard,
                Token::Byte(0x05),
            ]
        );
    }

    #[test]
    fn rejects_empty_pattern() {
        assert_eq!(Pattern::parse(""), Err(PatternError::Empty));
        assert_eq!(
            Pattern::parse(" \t\r\n\u{0B}\u{0C}"),
            Err(PatternError::Empty)
        );
    }

    #[test]
    fn rejects_all_wildcard_pattern() {
        assert_eq!(Pattern::parse("?"), Err(PatternError::AllWildcards));
        assert_eq!(Pattern::parse("?? ? ??"), Err(PatternError::AllWildcards));
    }

    #[test]
    fn rejects_invalid_token_and_names_it() {
        for (text, bad) in [
            ("48 8", "8"),
            ("48 489", "489"),
            ("48 GG", "GG"),
            ("48 4G", "4G"),
            ("48 ???", "???"),
            ("48 48??", "48??"),
            ("48 -1", "-1"),
            ("48 0x48", "0x48"),
        ] {
            assert_eq!(
                Pattern::parse(text),
                Err(PatternError::InvalidToken {
                    token: bad.to_owned()
                })
            );
        }
        let err = Pattern::parse("48 GG").expect_err("invalid token");
        assert!(err.to_string().contains("\"GG\""));
    }

    #[test]
    fn rejects_more_than_512_tokens() {
        let text = vec!["48"; MAX_TOKENS + 1].join(" ");
        assert_eq!(
            Pattern::parse(&text),
            Err(PatternError::TooManyTokens {
                count: MAX_TOKENS + 1
            })
        );

        let at_limit = vec!["48"; MAX_TOKENS].join(" ");
        assert!(Pattern::parse(&at_limit).is_ok());
    }

    #[test]
    fn accepts_every_ascii_whitespace_separator() {
        let pattern = Pattern::parse("48\t89\n5C\r\n?\u{0B}??\u{0C}05 90").expect("valid pattern");
        assert_eq!(pattern.to_string(), "48 89 5C ?? ?? 05 90");
    }

    #[test]
    fn accepts_nmsrs_continuation_whitespace() {
        // NMS.rs writes long patterns with `\` line continuations, which leave
        // runs of spaces in the resulting string.
        let continued = Pattern::parse(
            "48 89 5C 24 ? 48 89 74 24 ? 55 41 56 41 57 48 8B EC 48 81 EC ? ? ? ?  \
             48 8B DA 4C 8B F9 49 8B D1 49 8B C8",
        )
        .expect("valid pattern");
        let flat = Pattern::parse(
            "48 89 5C 24 ? 48 89 74 24 ? 55 41 56 41 57 48 8B EC 48 81 EC ? ? ? ? \
             48 8B DA 4C 8B F9 49 8B D1 49 8B C8",
        )
        .expect("valid pattern");
        assert_eq!(continued, flat);
        assert_eq!(
            continued.to_string(),
            "48 89 5C 24 ?? 48 89 74 24 ?? 55 41 56 41 57 48 8B EC 48 81 EC ?? ?? ?? ?? \
             48 8B DA 4C 8B F9 49 8B D1 49 8B C8"
        );
    }

    #[test]
    fn display_round_trips_through_parse() {
        for text in ["00", "48 89 5C 24 ? 48 89 74 24 ?", "? AA", "AA ? ??"] {
            let pattern = Pattern::parse(text).expect("valid pattern");
            let rendered = pattern.to_string();
            assert_eq!(
                Pattern::parse(&rendered).expect("rendered pattern"),
                pattern
            );
        }
        assert_eq!(
            Pattern::parse("48 8b ? ?? 05")
                .expect("valid pattern")
                .to_string(),
            "48 8B ?? ?? 05"
        );
    }

    #[test]
    fn find_all_matches_single_hit() {
        let pattern = Pattern::parse("48 8B ? 05").expect("valid pattern");
        let hay = [0xAA, 0x48, 0x8B, 0xFF, 0x05, 0xBB];
        assert_eq!(find_all(&pattern, &hay), vec![1]);
        assert_eq!(find_all(&pattern, &[]), Vec::<usize>::new());
    }

    #[test]
    fn find_all_verifies_whole_pattern_at_anchor_hits() {
        // The anchor is `5C 24`; the first anchor hit has the wrong first byte.
        let pattern = Pattern::parse("48 ? 5C 24").expect("valid pattern");
        let hay = [0x49, 0x00, 0x5C, 0x24, 0x48, 0x00, 0x5C, 0x24];
        assert_eq!(find_all(&pattern, &hay), vec![4]);
    }

    #[test]
    fn find_all_includes_overlapping_hits_in_order() {
        let pattern = Pattern::parse("AA AA").expect("valid pattern");
        let hay = [0xAA, 0xAA, 0xAA, 0xAA, 0xAA];
        assert_eq!(find_all(&pattern, &hay), vec![0, 1, 2, 3]);
    }

    #[test]
    fn find_all_handles_leading_and_trailing_wildcards() {
        let leading = Pattern::parse("? AA").expect("valid pattern");
        assert_eq!(find_all(&leading, &[0x11, 0xAA, 0xAA]), vec![0, 1]);

        let trailing = Pattern::parse("AA ??").expect("valid pattern");
        assert_eq!(find_all(&trailing, &[0xAA]), Vec::<usize>::new());
        assert_eq!(find_all(&trailing, &[0xAA, 0xBB]), vec![0]);
    }

    #[test]
    fn classify_maps_counts() {
        assert_eq!(classify(0), MatchStatus::Missing);
        assert_eq!(classify(1), MatchStatus::Unique);
        assert_eq!(classify(2), MatchStatus::Ambiguous(2));
        assert_eq!(classify(17), MatchStatus::Ambiguous(17));
    }
}
