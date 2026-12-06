//! Tool version parsing and comparison used by the doctor's minimum-version rule.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// The tool whose version must match the game build; a mismatch is only a warning (Req 21.8).
pub const NMSPY_TOOL: &str = "nmspy";

/// A parsed tool version: the ordered numeric components of a version string.
///
/// Accepted forms include dotted numeric versions (`1.100.1`), Git for Windows
/// versions with a text segment (`2.53.0.windows.2`, the text segment is skipped),
/// and ISO dates (`2026-05-27`). Components are compared left to right, and missing
/// trailing components count as zero, so `1.0` equals `1.0.0`.
#[derive(Debug, Clone)]
pub struct Version {
    components: Vec<u64>,
}

/// Why a version string could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    /// The input was empty or only whitespace.
    Empty,
    /// The input contained no numeric component.
    NoNumericComponent(String),
    /// A numeric component does not fit in a `u64`.
    ComponentOverflow(String),
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty version string"),
            Self::NoNumericComponent(s) => write!(f, "no numeric component in version {s:?}"),
            Self::ComponentOverflow(s) => write!(f, "numeric component too large in version {s:?}"),
        }
    }
}

impl std::error::Error for VersionError {}

/// The doctor's classification of one tool check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The tool is present at or above the minimum version.
    Ok,
    /// A non-fatal problem (an `nmspy` version that differs from the game build).
    Warn,
    /// A required tool is missing or older than the minimum.
    Fail,
}

impl Version {
    /// Builds a version from its numeric components.
    ///
    /// # Panics
    ///
    /// Panics if `components` is empty; every version has at least one component.
    #[must_use]
    pub fn new(components: Vec<u64>) -> Self {
        assert!(
            !components.is_empty(),
            "a version needs at least one component"
        );
        Self { components }
    }

    /// The numeric components, in order, as written.
    #[must_use]
    pub fn components(&self) -> &[u64] {
        &self.components
    }

    /// Parses a version string such as `1.100.1`, `2.53.0.windows.2`, or `2026-05-27`.
    ///
    /// The input is split into segments at `.`, `-`, `_`, `+`, and whitespace.
    /// Segments made only of ASCII digits become components; any other segment
    /// (such as `windows`) is skipped.
    ///
    /// # Errors
    ///
    /// Returns [`VersionError::Empty`] for empty or whitespace-only input,
    /// [`VersionError::NoNumericComponent`] when no segment is numeric, and
    /// [`VersionError::ComponentOverflow`] when a numeric segment does not fit in a `u64`.
    pub fn parse(s: &str) -> Result<Self, VersionError> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(VersionError::Empty);
        }
        let mut components = Vec::new();
        for segment in
            trimmed.split(|c: char| matches!(c, '.' | '-' | '_' | '+') || c.is_whitespace())
        {
            if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let value = segment
                .parse::<u64>()
                .map_err(|_| VersionError::ComponentOverflow(trimmed.to_owned()))?;
            components.push(value);
        }
        if components.is_empty() {
            return Err(VersionError::NoNumericComponent(trimmed.to_owned()));
        }
        Ok(Self { components })
    }
}

impl FromStr for Version {
    type Err = VersionError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.components.len().max(other.components.len());
        (0..len)
            .map(|i| {
                let a = self.components.get(i).copied().unwrap_or(0);
                let b = other.components.get(i).copied().unwrap_or(0);
                a.cmp(&b)
            })
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

/// Classifies a tool check against its minimum version.
///
/// A missing tool (`found` is `None`) or one older than `min` is [`Status::Fail`];
/// otherwise [`Status::Ok`]. The exception is [`NMSPY_TOOL`]: when present, any
/// version that differs from `min` (the build-matched pin) is [`Status::Warn`],
/// never a failure (Req 21.8).
#[must_use]
pub fn classify(tool: &str, found: Option<&Version>, min: &Version) -> Status {
    match found {
        None => Status::Fail,
        Some(v) if tool == NMSPY_TOOL => {
            if v == min {
                Status::Ok
            } else {
                Status::Warn
            }
        }
        Some(v) if v < min => Status::Fail,
        Some(_) => Status::Ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|e| panic!("{s:?} must parse: {e}"))
    }

    #[test]
    fn parses_concrete_strings() {
        assert_eq!(v("1.100.1").components(), &[1, 100, 1]);
        assert_eq!(v("2.53.0.windows.2").components(), &[2, 53, 0, 2]);
        assert_eq!(v("2026-05-27").components(), &[2026, 5, 27]);
        assert_eq!(v("7.6.10").components(), &[7, 6, 10]);
        assert_eq!(v("0.22.2").components(), &[0, 22, 2]);
        assert_eq!(" 1.2 ".parse::<Version>(), Ok(v("1.2")));
    }

    #[test]
    fn compares_concrete_strings() {
        assert!(v("2.53.0.windows.2") < v("2.56.1"));
        assert!(v("7.6.10") > v("7.6.9"));
        assert!(v("0.22.2") < v("0.22.10"));
        assert!(v("2026-05-27") > v("2026-05-01"));
        assert_eq!(v("1.0"), v("1.0.0"));
        assert!(v("1.100.1") > v("1.99"));
    }

    #[test]
    fn rejects_unparsable_input() {
        assert_eq!(Version::parse(""), Err(VersionError::Empty));
        assert_eq!(Version::parse("   "), Err(VersionError::Empty));
        assert_eq!(
            Version::parse("windows"),
            Err(VersionError::NoNumericComponent("windows".to_owned()))
        );
        assert_eq!(
            Version::parse("..."),
            Err(VersionError::NoNumericComponent("...".to_owned()))
        );
        let overflow = "1.18446744073709551616";
        assert_eq!(
            Version::parse(overflow),
            Err(VersionError::ComponentOverflow(overflow.to_owned()))
        );
    }

    #[test]
    fn classifies_required_and_nmspy_tools() {
        let min = v("1.85.0");
        assert_eq!(classify("rustc", None, &min), Status::Fail);
        assert_eq!(classify("rustc", Some(&v("1.84.9")), &min), Status::Fail);
        assert_eq!(classify("rustc", Some(&v("1.85")), &min), Status::Ok);
        assert_eq!(classify("rustc", Some(&v("1.90.0")), &min), Status::Ok);

        let pin = v("0.7.4");
        assert_eq!(classify(NMSPY_TOOL, None, &pin), Status::Fail);
        assert_eq!(classify(NMSPY_TOOL, Some(&v("0.7.4")), &pin), Status::Ok);
        assert_eq!(classify(NMSPY_TOOL, Some(&v("0.7.3")), &pin), Status::Warn);
        assert_eq!(classify(NMSPY_TOOL, Some(&v("0.8.0")), &pin), Status::Warn);
    }
}
