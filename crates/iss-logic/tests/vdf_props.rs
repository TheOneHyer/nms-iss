// Feature: project-foundation, Property 1: VDF parser is robust against arbitrary input
//! **Property 1: VDF parser is robust against arbitrary input**
//!
//! **Validates: Requirements 20.3**

use iss_logic::vdf::{library_paths, parse};
use proptest::prelude::*;

/// One library entry of a generated `libraryfolders.vdf`.
#[derive(Debug, Clone)]
struct Library {
    /// Decoded path, as `library_paths` must return it.
    path: String,
    label: String,
    contentid: u64,
    totalsize: u64,
    apps: Vec<(u32, u64)>,
}

/// Escapes a decoded string for a quoted `KeyValues` token.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// A Windows-style library path with spaces, apostrophes, and backslashes.
fn library_path() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(r"D:\Steam".to_owned()),
        Just(r"C:\SteamLibrary".to_owned()),
        Just(r"E:\Games\No Man's Sky".to_owned()),
        "[A-Z]:\\\\[A-Za-z0-9 '._()-]{0,12}(\\\\[A-Za-z0-9 '._()-]{1,12}){0,3}",
        "[A-Za-z0-9 '\\\\:/é-]{0,24}",
    ]
}

fn library() -> impl Strategy<Value = Library> {
    (
        library_path(),
        "[A-Za-z0-9 ']{0,10}",
        any::<u64>(),
        any::<u64>(),
        prop::collection::vec((any::<u32>(), any::<u64>()), 0..5),
    )
        .prop_map(|(path, label, contentid, totalsize, apps)| Library {
            path,
            label,
            contentid,
            totalsize,
            apps,
        })
}

/// Whitespace between tokens, sometimes with `//` comment lines.
fn separator() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => "[ \t\r\n]{1,4}",
        1 => "[ \t]{0,2}\n[ \t]{0,3}//[A-Za-z0-9 '\"{}\\\\]{0,20}\n[ \t]{0,3}",
    ]
}

/// Appends `token` (already escaped) as a quoted `KeyValues` string.
fn push_quoted(out: &mut String, token: &str) {
    out.push('"');
    out.push_str(token);
    out.push('"');
}

/// Renders a document, taking token separators from `seps` in rotation.
fn render(libs: &[Library], seps: &[String]) -> String {
    let mut i = 0usize;
    let mut sep = || {
        let s = seps[i % seps.len()].clone();
        i += 1;
        s
    };
    let mut out = String::new();
    out.push_str(&sep());
    out.push_str("\"libraryfolders\"");
    out.push_str(&sep());
    out.push('{');
    for (n, lib) in libs.iter().enumerate() {
        out.push_str(&sep());
        push_quoted(&mut out, &n.to_string());
        out.push_str(&sep());
        out.push('{');
        let fields = [
            ("path", escape(&lib.path)),
            ("label", escape(&lib.label)),
            ("contentid", lib.contentid.to_string()),
            ("totalsize", lib.totalsize.to_string()),
        ];
        for (key, value) in fields {
            out.push_str(&sep());
            push_quoted(&mut out, key);
            out.push_str(&sep());
            push_quoted(&mut out, &value);
        }
        out.push_str(&sep());
        out.push_str("\"apps\"");
        out.push_str(&sep());
        out.push('{');
        for (appid, size) in &lib.apps {
            out.push_str(&sep());
            push_quoted(&mut out, &appid.to_string());
            out.push_str(&sep());
            push_quoted(&mut out, &size.to_string());
        }
        out.push_str(&sep());
        out.push('}');
        out.push_str(&sep());
        out.push('}');
    }
    out.push_str(&sep());
    out.push('}');
    out.push_str(&sep());
    out
}

fn document() -> impl Strategy<Value = (Vec<Library>, String)> {
    (
        prop::collection::vec(library(), 0..6),
        prop::collection::vec(separator(), 1..32),
    )
        .prop_map(|(libs, seps)| {
            let text = render(&libs, &seps);
            (libs, text)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Arbitrary bytes never panic; the result may be `Ok` or `Err`.
    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        if let Ok(node) = parse(&bytes) {
            let _ = library_paths(&node);
        }
    }

    /// Truncated or byte-flipped well-formed documents never panic.
    #[test]
    fn damaged_documents_never_panic(
        (_, text) in document(),
        cut in any::<prop::sample::Index>(),
        flip in any::<prop::sample::Index>(),
        byte in any::<u8>(),
    ) {
        let bytes = text.into_bytes();
        let truncated = &bytes[..cut.index(bytes.len() + 1)];
        if let Ok(node) = parse(truncated) {
            let _ = library_paths(&node);
        }
        let mut flipped = bytes.clone();
        if !flipped.is_empty() {
            let at = flip.index(flipped.len());
            flipped[at] = byte;
        }
        if let Ok(node) = parse(&flipped) {
            let _ = library_paths(&node);
        }
    }

    /// Well-formed documents parse and return every decoded `"path"` in order.
    #[test]
    fn well_formed_documents_return_every_path((libs, text) in document()) {
        let node = parse(text.as_bytes());
        prop_assert!(node.is_ok(), "parse failed: {node:?}\n{text}");
        let paths = library_paths(&node.unwrap());
        let expected: Vec<String> = libs.iter().map(|l| l.path.clone()).collect();
        prop_assert_eq!(paths, expected, "document:\n{}", text);
    }
}

#[test]
fn decodes_escaped_backslashes_and_apostrophes() {
    let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Steam\"\n\t\t\"apps\"\n\t\t{\n\t\t}\n\t}\n\t// second library\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"E:\\\\Games\\\\No Man's Sky\"\n\t}\n}\n";
    let node = parse(text.as_bytes()).expect("well-formed document");
    assert_eq!(
        library_paths(&node),
        vec![r"D:\Steam".to_owned(), r"E:\Games\No Man's Sky".to_owned()]
    );
}
