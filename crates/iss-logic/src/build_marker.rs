//! Extraction of the Hello Games build number that precedes the `svn.hellogames.dev` marker,
//! and the rule that combines it with the PE version resource into one game build.

/// The ASCII marker that follows the build number inside `NMS.exe`.
pub const MARKER: &[u8] = b"svn.hellogames.dev";

/// How many bytes before the marker are searched for the build digits.
pub const LOOK_BACK: usize = 32;

/// Returns the Hello Games build number embedded in an `NMS.exe` image.
///
/// Matches NMS.rs `exe_build_id_from_bytes` (`rust/crates/nms-launcher/src/files.rs`):
///
/// - Find the first occurrence of [`MARKER`]. No marker means `None`.
/// - Take the window of at most [`LOOK_BACK`] bytes that ends right before the marker.
/// - Walk that window backwards. Skip non-digit bytes (the separator, for example the
///   `\0\0https://` in the real executable) until the first ASCII digit, then collect the
///   contiguous run of ASCII digits and stop at the next non-digit or at the window start.
/// - No digit in the window means `None`.
///
/// So any non-digit bytes may sit between the digit run and the marker, as long as the digit
/// run and separator fit in the 32-byte window.
#[must_use]
pub fn build_from_bytes(buf: &[u8]) -> Option<String> {
    let pos = buf.windows(MARKER.len()).position(|w| w == MARKER)?;
    let window = &buf[pos.saturating_sub(LOOK_BACK)..pos];

    // Index one past the last digit in the window.
    let end = window.iter().rposition(u8::is_ascii_digit)? + 1;
    let start = window[..end]
        .iter()
        .rposition(|b| !b.is_ascii_digit())
        .map_or(0, |i| i + 1);

    // The slice holds only ASCII digits, so this conversion is lossless.
    Some(window[start..end].iter().map(|&b| char::from(b)).collect())
}

/// Where a known game build value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildSource {
    /// The marker build and the PE version resource agree.
    MarkerAndResource,
    /// Only the marker build was found.
    Marker,
    /// Only the PE version resource was found.
    Resource,
}

impl BuildSource {
    /// The source label used in `doctor.json` and `local.toml`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MarkerAndResource => "marker+resource",
            Self::Marker => "marker",
            Self::Resource => "resource",
        }
    }
}

/// The decided game build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildResult {
    /// A build value and where it came from.
    Known {
        /// The build number, for example `186923`.
        value: String,
        /// Which inputs produced it.
        source: BuildSource,
    },
    /// Both inputs are absent, or they disagree.
    Unknown,
}

impl BuildResult {
    /// The build value, or `unknown`.
    #[must_use]
    pub fn value_str(&self) -> &str {
        match self {
            Self::Known { value, .. } => value,
            Self::Unknown => "unknown",
        }
    }

    /// The source label, or `unknown`.
    #[must_use]
    pub const fn source_str(&self) -> &'static str {
        match self {
            Self::Known { source, .. } => source.as_str(),
            Self::Unknown => "unknown",
        }
    }
}

/// Combines the marker build and the PE version-resource build into one game build.
///
/// Both present and equal gives `marker+resource`; only one present gives that source;
/// both absent, or present but different, gives [`BuildResult::Unknown`].
#[must_use]
pub fn decide_build(marker: Option<&str>, resource: Option<&str>) -> BuildResult {
    let known = |value: &str, source| BuildResult::Known {
        value: value.to_owned(),
        source,
    };
    match (marker, resource) {
        (Some(m), Some(r)) if m == r => known(m, BuildSource::MarkerAndResource),
        (Some(_), Some(_)) | (None, None) => BuildResult::Unknown,
        (Some(m), None) => known(m, BuildSource::Marker),
        (None, Some(r)) => known(r, BuildSource::Resource),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_build_across_real_separator() {
        let buf = b"junk186923\0\0https://svn.hellogames.dev/trunk";
        assert_eq!(build_from_bytes(buf).as_deref(), Some("186923"));
    }

    #[test]
    fn digits_outside_window_are_ignored() {
        let mut buf = b"123".to_vec();
        buf.extend_from_slice(&[b'x'; LOOK_BACK]);
        buf.extend_from_slice(MARKER);
        assert_eq!(build_from_bytes(&buf), None);
    }

    #[test]
    fn digit_run_cut_at_window_start() {
        let mut buf = b"99".to_vec();
        buf.extend_from_slice(&[b'7'; LOOK_BACK]);
        buf.extend_from_slice(MARKER);
        assert_eq!(build_from_bytes(&buf), Some("7".repeat(LOOK_BACK)));
    }

    #[test]
    fn decide_agree() {
        let r = decide_build(Some("186923"), Some("186923"));
        assert_eq!(
            r,
            BuildResult::Known {
                value: "186923".into(),
                source: BuildSource::MarkerAndResource
            }
        );
        assert_eq!(r.source_str(), "marker+resource");
        assert_eq!(r.value_str(), "186923");
    }

    #[test]
    fn decide_marker_only() {
        let r = decide_build(Some("186923"), None);
        assert_eq!(r.value_str(), "186923");
        assert_eq!(r.source_str(), "marker");
    }

    #[test]
    fn decide_resource_only() {
        let r = decide_build(None, Some("186923"));
        assert_eq!(r.value_str(), "186923");
        assert_eq!(r.source_str(), "resource");
    }

    #[test]
    fn decide_both_absent() {
        let r = decide_build(None, None);
        assert_eq!(r, BuildResult::Unknown);
        assert_eq!(r.value_str(), "unknown");
        assert_eq!(r.source_str(), "unknown");
    }

    #[test]
    fn decide_disagree() {
        assert_eq!(
            decide_build(Some("186923"), Some("186924")),
            BuildResult::Unknown
        );
    }
}
