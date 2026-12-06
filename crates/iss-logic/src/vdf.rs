//! A tolerant reader for Valve `KeyValues` text such as Steam's `libraryfolders.vdf`.
//!
//! The parser is iterative (an explicit stack, no recursion) and caps nesting at
//! [`MAX_DEPTH`], so no input can overflow the stack or make it panic.

use std::fmt;

/// Deepest block nesting [`parse`] accepts. Real `libraryfolders.vdf` files nest 3 deep.
pub const MAX_DEPTH: usize = 256;

/// A parsed `KeyValues` node.
///
/// Objects keep their children in document order and may contain the same key
/// more than once, as Valve's format allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// A quoted string value, with escapes already decoded.
    Value(String),
    /// A braced block of `(key, child)` pairs in document order.
    Object(Vec<(String, Node)>),
}

/// Why a `KeyValues` document could not be parsed.
///
/// Every variant carries the byte offset in the input where the problem was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VdfError {
    /// The input ended inside a string, a block, or before a value.
    UnexpectedEof {
        /// Byte offset of the end of input.
        offset: usize,
    },
    /// A byte that cannot start or continue a token at this position.
    UnexpectedByte {
        /// Byte offset of the offending byte.
        offset: usize,
        /// The offending byte.
        byte: u8,
    },
    /// A closing brace with no matching opening brace.
    UnbalancedBrace {
        /// Byte offset of the closing brace.
        offset: usize,
    },
    /// A key or value that is not valid UTF-8.
    InvalidUtf8 {
        /// Byte offset of the start of the string.
        offset: usize,
    },
    /// An opening brace that would nest deeper than [`MAX_DEPTH`].
    TooDeep {
        /// Byte offset of the opening brace.
        offset: usize,
    },
}

impl fmt::Display for VdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof { offset } => write!(f, "unexpected end of input at byte {offset}"),
            Self::UnexpectedByte { offset, byte } => {
                write!(f, "unexpected byte 0x{byte:02x} at byte {offset}")
            }
            Self::UnbalancedBrace { offset } => write!(f, "unbalanced '}}' at byte {offset}"),
            Self::InvalidUtf8 { offset } => write!(f, "invalid UTF-8 in string at byte {offset}"),
            Self::TooDeep { offset } => {
                write!(f, "blocks nested deeper than {MAX_DEPTH} at byte {offset}")
            }
        }
    }
}

impl std::error::Error for VdfError {}

/// Byte cursor over the input.
struct Cursor<'a> {
    input: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn eof(&self) -> VdfError {
        VdfError::UnexpectedEof {
            offset: self.input.len(),
        }
    }

    /// Skips whitespace and `//` line comments.
    fn skip_trivia(&mut self) -> Result<(), VdfError> {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if b == b'/' {
                if self.input.get(self.pos + 1) != Some(&b'/') {
                    return Err(VdfError::UnexpectedByte {
                        offset: self.pos,
                        byte: b,
                    });
                }
                while let Some(c) = self.peek() {
                    self.pos += 1;
                    if c == b'\n' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Reads a quoted string starting at the opening `"` under the cursor.
    fn quoted(&mut self) -> Result<String, VdfError> {
        let start = self.pos;
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            let b = self.peek().ok_or_else(|| self.eof())?;
            self.pos += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let e = self.peek().ok_or_else(|| self.eof())?;
                    self.pos += 1;
                    match e {
                        b'\\' => out.push(b'\\'),
                        b'"' => out.push(b'"'),
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        other => {
                            out.push(b'\\');
                            out.push(other);
                        }
                    }
                }
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| VdfError::InvalidUtf8 { offset: start })
    }
}

/// Parses a `KeyValues` document into an implicit root [`Node::Object`].
///
/// Supports quoted `"key" "value"` pairs, nested `{ }` blocks, `//` line
/// comments, and a leading UTF-8 byte-order mark. Inside strings, `\\`, `\"`,
/// `\n`, and `\t` are decoded; any other escape such as `\x` is kept verbatim
/// (backslash and character) so unusual paths survive unchanged. Unquoted
/// tokens and `[$CONDITION]` tags are rejected.
///
/// # Errors
///
/// Returns a [`VdfError`] when the input is truncated, malformed, nested deeper
/// than [`MAX_DEPTH`], or not UTF-8. Never panics.
pub fn parse(input: &[u8]) -> Result<Node, VdfError> {
    let mut cur = Cursor { input, pos: 0 };
    if input.starts_with(&[0xEF, 0xBB, 0xBF]) {
        cur.pos = 3;
    }
    // Open blocks: (key, children). Index 0 is the implicit root.
    let mut stack: Vec<(String, Vec<(String, Node)>)> = vec![(String::new(), Vec::new())];
    loop {
        cur.skip_trivia()?;
        let Some(b) = cur.peek() else {
            if stack.len() > 1 {
                return Err(cur.eof());
            }
            break;
        };
        match b {
            b'}' => {
                if stack.len() == 1 {
                    return Err(VdfError::UnbalancedBrace { offset: cur.pos });
                }
                cur.pos += 1;
                if let Some((key, children)) = stack.pop()
                    && let Some((_, parent)) = stack.last_mut()
                {
                    parent.push((key, Node::Object(children)));
                }
            }
            b'"' => {
                let key = cur.quoted()?;
                cur.skip_trivia()?;
                match cur.peek() {
                    None => return Err(cur.eof()),
                    Some(b'"') => {
                        let value = cur.quoted()?;
                        if let Some((_, children)) = stack.last_mut() {
                            children.push((key, Node::Value(value)));
                        }
                    }
                    Some(b'{') => {
                        if stack.len() > MAX_DEPTH {
                            return Err(VdfError::TooDeep { offset: cur.pos });
                        }
                        cur.pos += 1;
                        stack.push((key, Vec::new()));
                    }
                    Some(byte) => {
                        return Err(VdfError::UnexpectedByte {
                            offset: cur.pos,
                            byte,
                        });
                    }
                }
            }
            byte => {
                return Err(VdfError::UnexpectedByte {
                    offset: cur.pos,
                    byte,
                });
            }
        }
    }
    let root = stack.pop().map_or_default(|(_, children)| children);
    Ok(Node::Object(root))
}

/// Returns every `"path"` value under `libraryfolders` / `<n>` in document order.
///
/// Keys match ASCII case-insensitively, as Steam does. `<n>` must be all digits.
/// Pre-2021 files, which store the path directly as `"<n>" "<path>"`, yield
/// nothing; Steam has rewritten them in the current format since then.
#[must_use]
pub fn library_paths(node: &Node) -> Vec<String> {
    let mut paths = Vec::new();
    let Node::Object(root) = node else {
        return paths;
    };
    for (key, folders) in root {
        let Node::Object(folders) = folders else {
            continue;
        };
        if !key.eq_ignore_ascii_case("libraryfolders") {
            continue;
        }
        for (n, library) in folders {
            let Node::Object(fields) = library else {
                continue;
            };
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            for (field, value) in fields {
                if let Node::Value(path) = value
                    && field.eq_ignore_ascii_case("path")
                {
                    paths.push(path.clone());
                }
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like the real `D:\Steam\steamapps\libraryfolders.vdf`: tabs, CRLF, `apps` blocks.
    const FIXTURE: &str = "\"libraryfolders\"\r\n{\r\n\t\"0\"\r\n\t{\r\n\t\t\"path\"\t\t\"D:\\\\Steam\"\r\n\t\t\"label\"\t\t\"\"\r\n\t\t\"contentid\"\t\t\"1234567890123456789\"\r\n\t\t\"totalsize\"\t\t\"0\"\r\n\t\t\"update_clean_bytes_tally\"\t\t\"0\"\r\n\t\t\"time_last_update_verified\"\t\t\"0\"\r\n\t\t\"apps\"\r\n\t\t{\r\n\t\t\t\"228980\"\t\t\"123456\"\r\n\t\t\t\"275850\"\t\t\"15000000000\"\r\n\t\t}\r\n\t}\r\n\t\"1\"\r\n\t{\r\n\t\t\"path\"\t\t\"C:\\\\SteamLibrary\"\r\n\t\t\"label\"\t\t\"\"\r\n\t\t\"contentid\"\t\t\"987654321\"\r\n\t\t\"totalsize\"\t\t\"500000000000\"\r\n\t\t\"apps\"\r\n\t\t{\r\n\t\t\t\"1172470\"\t\t\"80000000000\"\r\n\t\t}\r\n\t}\r\n}\r\n";

    #[test]
    fn real_shaped_fixture_returns_both_libraries() {
        let node = parse(FIXTURE.as_bytes()).expect("fixture parses");
        assert_eq!(
            library_paths(&node),
            vec![r"D:\Steam".to_owned(), r"C:\SteamLibrary".to_owned()]
        );
    }

    #[test]
    fn decodes_escapes_and_keeps_unknown_ones() {
        let node = parse(br#""k" "a\\b\"c\nd\te\qf""#).expect("parses");
        assert_eq!(
            node,
            Node::Object(vec![("k".into(), Node::Value("a\\b\"c\nd\te\\qf".into()))])
        );
    }

    #[test]
    fn skips_bom_and_comments() {
        let node = parse(b"\xEF\xBB\xBF// c\n\"k\" // x\n \"v\"").expect("parses");
        assert_eq!(
            node,
            Node::Object(vec![("k".into(), Node::Value("v".into()))])
        );
    }

    #[test]
    fn reports_errors_with_offsets() {
        assert_eq!(parse(b"}"), Err(VdfError::UnbalancedBrace { offset: 0 }));
        assert_eq!(
            parse(b"\"k\" {"),
            Err(VdfError::UnexpectedEof { offset: 5 })
        );
        assert_eq!(parse(b"\"k"), Err(VdfError::UnexpectedEof { offset: 2 }));
        assert_eq!(
            parse(b"k"),
            Err(VdfError::UnexpectedByte {
                offset: 0,
                byte: b'k'
            })
        );
        assert_eq!(
            parse(b"\"k\" }"),
            Err(VdfError::UnexpectedByte {
                offset: 4,
                byte: b'}'
            })
        );
        assert_eq!(
            parse(b"\"\xFF\" \"v\""),
            Err(VdfError::InvalidUtf8 { offset: 0 })
        );
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_crash() {
        let ok = "\"k\" {".repeat(MAX_DEPTH) + &"}".repeat(MAX_DEPTH);
        assert!(parse(ok.as_bytes()).is_ok());
        let deep = "\"k\" {".repeat(100_000);
        assert!(matches!(
            parse(deep.as_bytes()),
            Err(VdfError::TooDeep { .. })
        ));
    }
}
