//! Property tests for signature pattern parsing.

// Feature: diagnosis-probes, Property 9: Pattern parse round trip and rejection

use iss_logic::signature::{MAX_TOKENS, MatchStatus, Pattern, PatternError, classify, find_all};
use proptest::prelude::*;

const ASCII_SEPARATORS: &[char] = &[' ', '\t', '\n', '\u{0B}', '\u{0C}', '\r'];

/// One or more ASCII whitespace characters, as used between pattern tokens.
fn separator() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(ASCII_SEPARATORS), 1..=3)
        .prop_map(|chars| chars.into_iter().collect())
}

/// A concrete byte token in either hex case.
fn byte_token() -> impl Strategy<Value = String> {
    any::<u8>().prop_flat_map(|byte| {
        prop_oneof![Just(format!("{byte:02X}")), Just(format!("{byte:02x}")),]
    })
}

fn valid_token() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => byte_token(),
        1 => Just("?".to_owned()),
        1 => Just("??".to_owned()),
    ]
}

/// A non-empty token sequence of at most [`MAX_TOKENS`] with a concrete byte
/// inserted at a generated position, so generation needs no rejection.
fn valid_tokens() -> impl Strategy<Value = Vec<String>> {
    (
        prop::collection::vec(valid_token(), 0..MAX_TOKENS),
        byte_token(),
        any::<prop::sample::Index>(),
    )
        .prop_map(|(mut tokens, concrete, index)| {
            let at = index.index(tokens.len() + 1);
            tokens.insert(at, concrete);
            tokens
        })
}

/// Valid pattern text with generated ASCII whitespace around every token.
fn valid_pattern_text() -> impl Strategy<Value = String> {
    valid_tokens().prop_flat_map(|tokens| {
        let separator_count = tokens.len() + 1;
        (
            Just(tokens),
            prop::collection::vec(separator(), separator_count..=separator_count),
        )
            .prop_map(|(tokens, separators)| {
                let mut text = String::new();
                for (token, separator) in tokens.iter().zip(&separators) {
                    text.push_str(separator);
                    text.push_str(token);
                }
                text.push_str(&separators[tokens.len()]);
                text
            })
    })
}

fn empty_pattern_text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(ASCII_SEPARATORS), 0..8)
        .prop_map(|chars| chars.into_iter().collect())
}

fn all_wildcard_text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![Just("?".to_owned()), Just("??".to_owned())],
        1..=MAX_TOKENS,
    )
    .prop_map(|tokens| tokens.join(" "))
}

fn is_token_separator(c: char) -> bool {
    ASCII_SEPARATORS.contains(&c)
}

fn is_valid_token(text: &str) -> bool {
    text == "?"
        || text == "??"
        || (text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Arbitrary non-whitespace text that is not one of the three valid token forms.
fn arbitrary_invalid_token() -> impl Strategy<Value = String> {
    prop::collection::vec(any::<char>(), 1..=8)
        .prop_filter("token must not contain pattern whitespace", |chars| {
            !chars.iter().copied().any(is_token_separator)
        })
        .prop_map(|chars| chars.into_iter().collect::<String>())
        .prop_filter("token must not be valid", |text| !is_valid_token(text))
}

fn invalid_token() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("GG".to_owned()),
        Just("0".to_owned()),
        Just("123".to_owned()),
        Just("???".to_owned()),
        Just("4G".to_owned()),
        Just("48??".to_owned()),
        Just("-1".to_owned()),
        Just("0x48".to_owned()),
        arbitrary_invalid_token(),
    ]
}

/// Valid tokens surrounding an invalid token, plus the expected offending text.
fn invalid_token_text() -> impl Strategy<Value = (String, String)> {
    (
        prop::collection::vec(valid_token(), 0..8),
        invalid_token(),
        prop::collection::vec(valid_token(), 0..8),
    )
        .prop_map(|(prefix, invalid, suffix)| {
            let mut tokens = prefix;
            tokens.push(invalid.clone());
            tokens.extend(suffix);
            (tokens.join(" "), invalid)
        })
}

fn too_many_tokens_text() -> impl Strategy<Value = (usize, String)> {
    ((MAX_TOKENS + 1)..=(MAX_TOKENS + 32)).prop_map(|count| {
        let text = vec!["48"; count].join(" ");
        (count, text)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 5.13**
    #[test]
    fn valid_patterns_round_trip(text in valid_pattern_text()) {
        let parsed = Pattern::parse(&text).expect("generated valid pattern must parse");
        let rendered = parsed.to_string();
        prop_assert_eq!(Pattern::parse(&rendered), Ok(parsed));
    }

    /// **Validates: Requirements 5.13**
    #[test]
    fn whitespace_only_patterns_are_rejected(text in empty_pattern_text()) {
        prop_assert_eq!(Pattern::parse(&text), Err(PatternError::Empty));
    }

    /// **Validates: Requirements 5.13**
    #[test]
    fn all_wildcard_patterns_are_rejected(text in all_wildcard_text()) {
        prop_assert_eq!(Pattern::parse(&text), Err(PatternError::AllWildcards));
    }

    /// **Validates: Requirements 5.13**
    #[test]
    fn invalid_tokens_are_rejected((text, invalid) in invalid_token_text()) {
        prop_assert_eq!(
            Pattern::parse(&text),
            Err(PatternError::InvalidToken { token: invalid })
        );
    }

    /// **Validates: Requirements 5.13**
    #[test]
    fn overlong_patterns_are_rejected((count, text) in too_many_tokens_text()) {
        prop_assert_eq!(
            Pattern::parse(&text),
            Err(PatternError::TooManyTokens { count })
        );
    }
}
// Feature: diagnosis-probes, Property 10: Matcher equals the naive reference

/// A generated token: `Some(byte)` for a concrete byte and `None` for a wildcard.
/// At least one concrete token is inserted so the pattern is valid.
fn matcher_tokens() -> impl Strategy<Value = Vec<Option<u8>>> {
    let token = prop_oneof![
        3 => any::<u8>().prop_map(Some),
        1 => Just(None),
    ];
    (
        prop::collection::vec(token, 0..=63),
        any::<u8>(),
        any::<prop::sample::Index>(),
    )
        .prop_map(|(mut tokens, concrete, index)| {
            let at = index.index(tokens.len() + 1);
            tokens.insert(at, Some(concrete));
            tokens
        })
}

fn pattern_text(tokens: &[Option<u8>]) -> String {
    tokens
        .iter()
        .map(|token| match token {
            Some(byte) => format!("{byte:02X}"),
            None => "??".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One concrete expansion of `tokens`: concrete positions stay fixed and
/// wildcard positions receive arbitrary bytes.
fn expansion(tokens: &[Option<u8>]) -> impl Strategy<Value = Vec<u8>> + use<> {
    let concrete = tokens.to_vec();
    prop::collection::vec(any::<u8>(), concrete.len()..=concrete.len()).prop_map(move |random| {
        concrete
            .iter()
            .zip(random)
            .map(|(token, byte)| token.unwrap_or(byte))
            .collect()
    })
}

/// A buffer with zero, one, or two planted expansions, separated and surrounded
/// by arbitrary bytes. Random buffers are also generated separately.
fn planted_haystack(
    tokens: &[Option<u8>],
    copies: usize,
) -> impl Strategy<Value = Vec<u8>> + use<> {
    let expansions = prop::collection::vec(expansion(tokens), copies..=copies);
    let separator_count = copies.saturating_sub(1);
    let separators = prop::collection::vec(
        prop::collection::vec(any::<u8>(), 0..=4),
        separator_count..=separator_count,
    );
    (
        prop::collection::vec(any::<u8>(), 0..=24),
        expansions,
        separators,
        prop::collection::vec(any::<u8>(), 0..=24),
    )
        .prop_map(|(prefix, expansions, separators, suffix)| {
            let mut hay = prefix;
            for (index, expansion) in expansions.into_iter().enumerate() {
                if index > 0 {
                    hay.extend_from_slice(&separators[index - 1]);
                }
                hay.extend(expansion);
            }
            hay.extend(suffix);
            hay
        })
}

fn matcher_case() -> impl Strategy<Value = (Vec<Option<u8>>, Vec<u8>)> {
    matcher_tokens().prop_flat_map(|tokens| {
        let random = prop::collection::vec(any::<u8>(), 0..=256).boxed();
        let planted_once = planted_haystack(&tokens, 1).boxed();
        let planted_twice = planted_haystack(&tokens, 2).boxed();
        (
            Just(tokens),
            prop_oneof![
                2 => random,
                3 => planted_once,
                1 => planted_twice,
            ],
        )
    })
}

/// Naive all-offsets scan: try every start where the whole pattern fits.
fn naive_find_all(tokens: &[Option<u8>], hay: &[u8]) -> Vec<usize> {
    if tokens.len() > hay.len() {
        return Vec::new();
    }
    (0..=hay.len() - tokens.len())
        .filter(|&start| {
            tokens
                .iter()
                .enumerate()
                .all(|(offset, token)| token.is_none_or(|byte| hay[start + offset] == byte))
        })
        .collect()
}

fn naive_classify(count: usize) -> MatchStatus {
    match count {
        0 => MatchStatus::Missing,
        1 => MatchStatus::Unique,
        n => MatchStatus::Ambiguous(n),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 5.3, 5.5, 5.6**
    #[test]
    fn matcher_equals_naive_reference((tokens, hay) in matcher_case()) {
        let text = pattern_text(&tokens);
        let pattern = Pattern::parse(&text).expect("generated pattern must be valid");

        let expected = naive_find_all(&tokens, &hay);
        let actual = find_all(&pattern, &hay);
        prop_assert_eq!(&actual, &expected);
        prop_assert_eq!(classify(actual.len()), naive_classify(expected.len()));
    }
}
// Feature: diagnosis-probes, Property 11: Planted signatures resolve to their computed target

use iss_logic::catalogs::Rule;
use iss_logic::pe_image::{ImageView, Resolution, resolve};

const SECTION_RVA: u32 = 0x1000;
const DATA_RVA: u32 = 0x3000;
const FILE_ALIGNMENT: u32 = 0x200;
const SECTION_ALIGNMENT: u32 = 0x1000;
const PE_OFFSET: usize = 0x40;
const TEXT_LEN: usize = 0x400;
const DATA_LEN: usize = 0x100;
const SIZE_OF_IMAGE: u32 = 0x5000;

const IMAGE_SCN_CNT_CODE: u32 = 0x0000_0020;
const IMAGE_SCN_CNT_INITIALIZED_DATA: u32 = 0x0000_0040;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;
const TEXT_CHARACTERISTICS: u32 = IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ;
const DATA_CHARACTERISTICS: u32 =
    IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_WRITE;

// The builders below mirror `iss_logic::pe::test_fixtures`. Integration tests
// compile the library without `cfg(test)`, so the `pub(crate)` fixture module
// is not reachable and the same PE32+ layout is reproduced here.
struct SectionSpec<'a> {
    name: [u8; 8],
    body: &'a [u8],
    rva: u32,
    virtual_size: u32,
    characteristics: u32,
}

impl<'a> SectionSpec<'a> {
    fn new(name: [u8; 8], body: &'a [u8], rva: u32, characteristics: u32) -> Self {
        Self {
            name,
            body,
            rva,
            virtual_size: u32_of(body.len()),
            characteristics,
        }
    }
}

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u64(buf: &mut [u8], at: usize, v: u64) {
    buf[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn u32_of(v: usize) -> u32 {
    u32::try_from(v).expect("fits in u32")
}

fn u16_of(v: usize) -> u16 {
    u16::try_from(v).expect("fits in u16")
}

fn align_up(value: u32, alignment: u32) -> u32 {
    value.div_ceil(alignment) * alignment
}

/// Builds a PE32+ image with `sections` laid out after the headers, exactly as
/// `iss_logic::pe::test_fixtures::build_pe64_image` does.
fn build_pe64_image(sections: &[SectionSpec<'_>], size_of_image: u32) -> Vec<u8> {
    let mut raw_ptrs = Vec::with_capacity(sections.len());
    let mut raw_sizes = Vec::with_capacity(sections.len());
    let mut next_raw = FILE_ALIGNMENT;
    let mut total_raw = 0u32;
    for section in sections {
        let raw_size = align_up(u32_of(section.body.len()), FILE_ALIGNMENT);
        raw_ptrs.push(next_raw);
        raw_sizes.push(raw_size);
        total_raw = total_raw.saturating_add(raw_size);
        next_raw = next_raw.saturating_add(raw_size);
    }
    let mut buf = vec![0u8; usize::try_from(next_raw).expect("fits in usize")];

    buf[0..2].copy_from_slice(b"MZ");
    put_u32(&mut buf, 0x3C, u32_of(PE_OFFSET));
    buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    put_u16(&mut buf, coff, 0x8664);
    put_u16(&mut buf, coff + 2, u16_of(sections.len()));
    put_u16(&mut buf, coff + 16, 240);
    put_u16(&mut buf, coff + 18, 0x2022);

    let opt = coff + 20;
    assert!(
        opt + 240 + 40 * sections.len() <= usize::try_from(FILE_ALIGNMENT).expect("fits in usize")
    );
    put_u16(&mut buf, opt, 0x20B);
    put_u32(&mut buf, opt + 8, total_raw);
    put_u32(
        &mut buf,
        opt + 20,
        sections.first().map_or(SECTION_RVA, |section| section.rva),
    );
    put_u64(&mut buf, opt + 24, 0x1_8000_0000);
    put_u32(&mut buf, opt + 32, SECTION_ALIGNMENT);
    put_u32(&mut buf, opt + 36, FILE_ALIGNMENT);
    put_u16(&mut buf, opt + 40, 6);
    put_u16(&mut buf, opt + 48, 6);
    put_u32(&mut buf, opt + 56, size_of_image);
    put_u32(&mut buf, opt + 60, FILE_ALIGNMENT);
    put_u16(&mut buf, opt + 68, 2);
    put_u16(&mut buf, opt + 70, 0x0160);
    put_u64(&mut buf, opt + 72, 0x10_0000);
    put_u64(&mut buf, opt + 80, 0x1000);
    put_u64(&mut buf, opt + 88, 0x10_0000);
    put_u64(&mut buf, opt + 96, 0x1000);
    put_u32(&mut buf, opt + 108, 16);

    for (index, section) in sections.iter().enumerate() {
        let sh = opt + 240 + 40 * index;
        buf[sh..sh + 8].copy_from_slice(&section.name);
        put_u32(&mut buf, sh + 8, section.virtual_size);
        put_u32(&mut buf, sh + 12, section.rva);
        put_u32(&mut buf, sh + 16, raw_sizes[index]);
        put_u32(&mut buf, sh + 20, raw_ptrs[index]);
        put_u32(&mut buf, sh + 36, section.characteristics);
    }

    for (index, section) in sections.iter().enumerate() {
        let start = usize::try_from(raw_ptrs[index]).expect("fits in usize");
        buf[start..start + section.body.len()].copy_from_slice(section.body);
    }
    buf
}

/// A byte value that does not occur in the synthetic PE headers.
///
/// Generated section bodies are scrubbed of this byte, so planting a pattern
/// that starts with it gives exactly one possible match location.
fn marker_byte() -> u8 {
    let text = [0u8; TEXT_LEN];
    let data = [0u8; DATA_LEN];
    let image = build_pe64_image(
        &[
            SectionSpec::new(*b".text\0\0\0", &text, SECTION_RVA, TEXT_CHARACTERISTICS),
            SectionSpec::new(*b".data\0\0\0", &data, DATA_RVA, DATA_CHARACTERISTICS),
        ],
        SIZE_OF_IMAGE,
    );
    let header = &image[..usize::try_from(FILE_ALIGNMENT).expect("fits in usize")];
    (0u8..=u8::MAX)
        .find(|byte| !header.contains(byte))
        .expect("the synthetic headers leave at least one byte value unused")
}

/// A computed target for a resolution rule.
#[derive(Debug, Clone, Copy)]
enum TargetRva {
    /// Inside `.text`, at `match_rva + delta`.
    AfterMatch(u32),
    /// Inside `.data`.
    Data(u32),
    /// One byte past `.text`'s virtual range.
    TextEnd,
    /// Inside `SizeOfImage` but in no section.
    Gap,
    /// One byte past `.data`'s virtual range.
    DataEnd,
    /// The `SizeOfImage` boundary, which is not mapped.
    ImageEnd,
    /// At or above `SizeOfImage`.
    AboveImage(u32),
}

impl TargetRva {
    fn rva(self, match_rva: u64) -> u64 {
        match self {
            Self::AfterMatch(delta) => match_rva + u64::from(delta),
            Self::Data(delta) => u64::from(DATA_RVA) + u64::from(delta),
            Self::TextEnd => u64::from(SECTION_RVA) + u64::try_from(TEXT_LEN).expect("fits in u64"),
            Self::Gap => 0x2000,
            Self::DataEnd => u64::from(DATA_RVA) + u64::try_from(DATA_LEN).expect("fits in u64"),
            Self::ImageEnd => u64::from(SIZE_OF_IMAGE),
            Self::AboveImage(extra) => u64::from(SIZE_OF_IMAGE) + u64::from(extra),
        }
    }
}

/// The resolution rule to exercise, with raw variants for arbitrary inputs.
#[derive(Debug, Clone, Copy)]
enum RulePlan {
    Direct {
        target: TargetRva,
    },
    DirectRaw {
        offset: u64,
    },
    Rip {
        operand_extra: u8,
        next: u8,
        target: TargetRva,
    },
    RipRaw {
        operand_extra: u8,
        next: u8,
        displacement: i32,
    },
}

#[derive(Debug, Clone)]
struct PlantedCase {
    text: Vec<u8>,
    data: Vec<u8>,
    /// Offset of the planted pattern within `.text`'s body.
    text_offset: usize,
    pattern_len: usize,
    wildcard: prop::sample::Index,
    /// Concrete bytes for pattern positions after the leading marker.
    tail: Vec<u8>,
    rule: RulePlan,
}

fn target_rva() -> impl Strategy<Value = TargetRva> {
    prop_oneof![
        5 => (0u32..0x80).prop_map(TargetRva::AfterMatch),
        3 => (0u32..0x100).prop_map(TargetRva::Data),
        1 => Just(TargetRva::TextEnd),
        1 => Just(TargetRva::Gap),
        1 => Just(TargetRva::DataEnd),
        1 => Just(TargetRva::ImageEnd),
        1 => (0u32..0x1000).prop_map(TargetRva::AboveImage),
    ]
}

fn rule_plan() -> impl Strategy<Value = RulePlan> {
    prop_oneof![
        4 => target_rva().prop_map(|target| RulePlan::Direct { target }),
        1 => any::<u64>().prop_map(|offset| RulePlan::DirectRaw { offset }),
        4 => (1u8..=8, 1u8..=16, target_rva()).prop_map(
            |(operand_extra, next, target)| RulePlan::Rip {
                operand_extra,
                next,
                target,
            },
        ),
        1 => (1u8..=8, 1u8..=16, any::<i32>()).prop_map(
            |(operand_extra, next, displacement)| RulePlan::RipRaw {
                operand_extra,
                next,
                displacement,
            },
        ),
    ]
}

fn planted_case() -> impl Strategy<Value = PlantedCase> {
    (
        prop::collection::vec(any::<u8>(), TEXT_LEN..=TEXT_LEN),
        prop::collection::vec(any::<u8>(), DATA_LEN..=DATA_LEN),
        0x20usize..=0x300,
        6usize..=16,
        any::<prop::sample::Index>(),
        prop::collection::vec(any::<u8>(), 15..=15),
        rule_plan(),
    )
        .prop_map(
            |(text, data, text_offset, pattern_len, wildcard, tail, rule)| PlantedCase {
                text,
                data,
                text_offset,
                pattern_len,
                wildcard,
                tail,
                rule,
            },
        )
}

fn expected_resolution(target: Option<u64>, image: &ImageView<'_>) -> Resolution {
    match target {
        Some(rva) if image.contains_rva(rva) => Resolution::Resolved(rva),
        _ => Resolution::InvalidTarget,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 5.4, 5.7**
    #[test]
    fn planted_signatures_resolve_to_computed_target(case in planted_case()) {
        let PlantedCase {
            text,
            data,
            text_offset,
            pattern_len,
            wildcard,
            tail,
            rule: rule_plan,
        } = case;

        let marker = marker_byte();
        let scrub = |byte: u8| if byte == marker { marker ^ 0xFF } else { byte };
        let mut text: Vec<u8> = text.into_iter().map(scrub).collect();
        let data: Vec<u8> = data.into_iter().map(scrub).collect();

        // The pattern starts with the marker, so every match starts there. The
        // rest of the pattern cannot introduce another marker.
        let wildcard_at = 1 + wildcard.index(pattern_len - 1);
        let mut tokens = Vec::with_capacity(pattern_len);
        let mut pattern_bytes = Vec::with_capacity(pattern_len);
        tokens.push(format!("{marker:02X}"));
        pattern_bytes.push(marker);
        for (index, byte) in tail[..pattern_len - 1].iter().copied().enumerate() {
            let byte = scrub(byte);
            if index + 1 == wildcard_at {
                tokens.push("??".to_owned());
            } else {
                tokens.push(format!("{byte:02X}"));
            }
            pattern_bytes.push(byte);
        }
        let pattern = Pattern::parse(&tokens.join(" ")).expect("generated pattern is valid");
        text[text_offset..text_offset + pattern_len].copy_from_slice(&pattern_bytes);

        let file_offset = usize::try_from(FILE_ALIGNMENT).expect("fits in usize") + text_offset;
        let match_rva =
            u64::from(SECTION_RVA) + u64::try_from(text_offset).expect("fits in u64");
        let (rule, planted_displacement) = match rule_plan {
            RulePlan::Direct { target } => {
                let target_rva = target.rva(match_rva);
                let offset = target_rva
                    .checked_sub(match_rva)
                    .expect("target is at or after the match");
                (Rule::Direct { offset }, None)
            }
            RulePlan::DirectRaw { offset } => (Rule::Direct { offset }, None),
            RulePlan::Rip {
                operand_extra,
                next,
                target,
            } => {
                let operand = pattern_len + usize::from(operand_extra);
                let next = u64::from(next);
                let target_rva = target.rva(match_rva);
                let base = match_rva + next;
                let displacement = i32::try_from(i128::from(target_rva) - i128::from(base))
                    .expect("target displacement fits i32");
                let displacement = i32::from_le_bytes(displacement.to_le_bytes().map(scrub));
                let at = text_offset + operand;
                text[at..at + 4].copy_from_slice(&displacement.to_le_bytes());
                (
                    Rule::Rip {
                        operand: u64::try_from(operand).expect("fits in u64"),
                        next,
                    },
                    Some(displacement),
                )
            }
            RulePlan::RipRaw {
                operand_extra,
                next,
                displacement,
            } => {
                let operand = pattern_len + usize::from(operand_extra);
                let next = u64::from(next);
                let displacement = i32::from_le_bytes(displacement.to_le_bytes().map(scrub));
                let at = text_offset + operand;
                text[at..at + 4].copy_from_slice(&displacement.to_le_bytes());
                (
                    Rule::Rip {
                        operand: u64::try_from(operand).expect("fits in u64"),
                        next,
                    },
                    Some(displacement),
                )
            }
        };

        let bytes = build_pe64_image(
            &[
                SectionSpec::new(*b".text\0\0\0", &text, SECTION_RVA, TEXT_CHARACTERISTICS),
                SectionSpec::new(*b".data\0\0\0", &data, DATA_RVA, DATA_CHARACTERISTICS),
            ],
            SIZE_OF_IMAGE,
        );
        let image = ImageView::parse(&bytes).expect("generated image is a valid PE32+");

        let marker_count = bytes
            .iter()
            .fold(0usize, |count, &byte| count + usize::from(byte == marker));
        prop_assert_eq!(marker_count, 1);
        prop_assert_eq!(
            image.rva_of(u64::try_from(file_offset).expect("fits in u64")),
            Some(match_rva)
        );

        let hits = find_all(&pattern, &bytes);
        prop_assert_eq!(hits.as_slice(), &[file_offset]);
        prop_assert_eq!(classify(hits.len()), MatchStatus::Unique);

        let expected = match rule {
            Rule::Direct { offset } => {
                expected_resolution(match_rva.checked_add(offset), &image)
            }
            Rule::Rip { next, .. } => {
                let displacement = planted_displacement.expect("rip displacement was planted");
                let target = u64::try_from(
                    i128::from(match_rva) + i128::from(next) + i128::from(displacement),
                )
                .ok();
                expected_resolution(target, &image)
            }
        };
        prop_assert_eq!(resolve(rule, match_rva, &image), expected);
    }
}
