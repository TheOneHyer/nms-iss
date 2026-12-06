//! Classification of file-system paths against the protected game, save, and backup roots.

/// The guardrail decision for a candidate path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Ask the user before allowing the operation.
    Ask,
    /// Allow the operation without prompting.
    Allow,
}

/// Classifies `path` against protected roots and path-segment name patterns.
///
/// `path` and every entry in `roots` are normalized before comparison:
/// matching surrounding quotes are stripped, `\` and `/` are unified, ASCII
/// case is ignored, `.` and `..` segments are collapsed, and trailing
/// separators are removed. The result is [`Decision::Ask`] when the path equals
/// a root or sits below one on a path-segment boundary, or when any of its
/// segments equals a name pattern. Look-alike prefixes such as `HelloGamesX`
/// or `No Man's Sky Backup` do not match.
#[must_use]
pub fn classify(path: &str, roots: &[&str], name_patterns: &[&str]) -> Decision {
    let path = normalize(path);

    if roots.iter().any(|root| is_under(&path, &normalize(root))) {
        return Decision::Ask;
    }

    if name_patterns.iter().any(|pattern| {
        let pattern = normalize(pattern);
        !pattern.is_empty() && path.split('/').any(|segment| segment == pattern.as_str())
    }) {
        return Decision::Ask;
    }

    Decision::Allow
}

/// Returns true when `path` is `root` itself or below it on a segment boundary.
fn is_under(path: &str, root: &str) -> bool {
    if root.is_empty() {
        return false;
    }
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Normalizes a path for comparison.
///
/// Strips matching surrounding quotes (possibly nested), unifies separators,
/// lowercases ASCII, collapses `.` and `..` segments, and drops empty and
/// trailing segments. A `..` at a drive root is ignored, matching Windows
/// resolution (`C:\..` stays on `C:`).
fn normalize(value: &str) -> String {
    let mut text = value;
    while has_matching_quotes(text) {
        text = &text[1..text.len() - 1];
    }

    let lowered = text.to_ascii_lowercase().replace('\\', "/");
    let mut segments: Vec<&str> = Vec::new();
    for segment in lowered.split('/') {
        match segment {
            "" | "." => {}
            ".." => match segments.last() {
                None | Some(&"..") => segments.push(".."),
                Some(last) if is_drive(last) => {}
                Some(_) => {
                    segments.pop();
                }
            },
            _ => segments.push(segment),
        }
    }
    segments.join("/")
}

/// Returns true when `text` starts and ends with the same quote character.
fn has_matching_quotes(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
}

/// Returns true for a Windows drive prefix such as `c:`.
fn is_drive(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

#[cfg(test)]
mod tests {
    use super::{Decision, classify, normalize};

    #[test]
    fn normalizes_quotes_separators_case_and_dot_segments() {
        assert_eq!(
            normalize("\"D:/Steam/common/No Man's Sky/Binaries/./x/../\""),
            "d:/steam/common/no man's sky/binaries"
        );
    }

    #[test]
    fn dot_dot_stops_at_drive_root() {
        assert_eq!(normalize("C:\\..\\game"), "c:/game");
    }

    #[test]
    fn matching_requires_segment_boundaries() {
        let roots = ["D:\\Games\\NMS"];
        assert_eq!(
            classify("D:\\Games\\NMS2\\file", &roots, &[]),
            Decision::Allow
        );
        assert_eq!(classify("D:\\Games\\NMS\\file", &roots, &[]), Decision::Ask);
    }

    #[test]
    fn name_patterns_match_whole_segments_only() {
        assert_eq!(
            classify("E:\\relocated\\HelloGamesX\\file", &[], &["HelloGames"]),
            Decision::Allow
        );
        assert_eq!(
            classify("E:\\relocated\\HelloGames\\NMS", &[], &["HelloGames"]),
            Decision::Ask
        );
    }
}
