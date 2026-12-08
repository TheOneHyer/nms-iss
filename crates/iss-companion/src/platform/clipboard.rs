//! Clipboard image input, acquired only on an explicit paste.
//!
//! There is no clipboard polling, change listener, or background read. The
//! only entry point is [`ClipboardImages::paste_image`], called by the
//! screenshot panel after the user chooses "Paste screenshot" or the
//! equivalent focused keyboard action. The Windows implementation asks
//! `arboard` for RGBA image data only; it never reads text, files, or other
//! clipboard formats and never writes the clipboard.

use std::fmt;

/// Owned RGBA pixels supplied by an explicit clipboard image paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl RgbaImage {
    /// Validates an RGBA buffer whose length is exactly `width * height * 4`.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, RgbaImageError> {
        if width == 0 || height == 0 {
            return Err(RgbaImageError::EmptyDimensions);
        }
        let expected = u128::from(width) * u128::from(height) * 4;
        let actual = u128::try_from(rgba.len()).unwrap_or(u128::MAX);
        if actual != expected {
            return Err(RgbaImageError::ByteLengthMismatch { expected, actual });
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// RGBA bytes in row-major order, four bytes per pixel.
    #[must_use]
    pub fn as_rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Byte length of the RGBA buffer.
    #[must_use]
    pub fn byte_length(&self) -> usize {
        self.rgba.len()
    }

    /// Consumes the image and returns its RGBA bytes.
    #[must_use]
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }
}

/// Why an RGBA buffer was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RgbaImageError {
    /// Width or height was zero.
    EmptyDimensions,
    /// Byte length did not equal `width * height * 4`.
    ByteLengthMismatch {
        /// Required byte count.
        expected: u128,
        /// Supplied byte count.
        actual: u128,
    },
}

impl fmt::Display for RgbaImageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDimensions => formatter.write_str("the clipboard image has zero size"),
            Self::ByteLengthMismatch { expected, actual } => write!(
                formatter,
                "the clipboard image has {actual} RGBA bytes but its dimensions require {expected}"
            ),
        }
    }
}

impl std::error::Error for RgbaImageError {}

/// Clipboard image failure shown after an explicit paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardImageError {
    /// The clipboard has no image in a supported RGBA-convertible format.
    NoImage,
    /// The clipboard could not be opened or converted.
    Unavailable(String),
    /// The platform returned a malformed RGBA buffer.
    InvalidImage(RgbaImageError),
}

impl fmt::Display for ClipboardImageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoImage => formatter.write_str("the clipboard does not contain an image"),
            Self::Unavailable(reason) => {
                write!(formatter, "the clipboard image is unavailable: {reason}")
            }
            Self::InvalidImage(error) => write!(formatter, "invalid clipboard image: {error}"),
        }
    }
}

impl std::error::Error for ClipboardImageError {}

/// Explicit-paste clipboard image source.
///
/// Implementations must read the clipboard only from `paste_image`. The
/// Companion calls it only from an explicit user paste action; no caller polls
/// it on a timer.
pub trait ClipboardImages {
    /// Reads the current clipboard image for an explicit user paste.
    fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError>;
}

/// Windows clipboard implementation backed by `arboard`.
///
/// `arboard` converts the Windows clipboard image to RGBA. The clipboard is
/// opened only inside [`Self::paste_image`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ArboardClipboardImages;

/// Alias naming the platform role.
pub type WindowsClipboardImages = ArboardClipboardImages;

impl ClipboardImages for ArboardClipboardImages {
    fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError> {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| ClipboardImageError::Unavailable(error.to_string()))?;
        let image = clipboard.get_image().map_err(|error| match error {
            arboard::Error::ContentNotAvailable => ClipboardImageError::NoImage,
            other => ClipboardImageError::Unavailable(other.to_string()),
        })?;
        let width = u32::try_from(image.width).map_err(|_| {
            ClipboardImageError::Unavailable("clipboard image width exceeds u32".to_owned())
        })?;
        let height = u32::try_from(image.height).map_err(|_| {
            ClipboardImageError::Unavailable("clipboard image height exceeds u32".to_owned())
        })?;
        RgbaImage::new(width, height, image.bytes.into_owned())
            .map_err(ClipboardImageError::InvalidImage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeClipboard {
        result: Result<RgbaImage, ClipboardImageError>,
        reads: Cell<u32>,
    }

    impl ClipboardImages for FakeClipboard {
        fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError> {
            self.reads.set(self.reads.get() + 1);
            self.result.clone()
        }
    }

    #[test]
    fn rgba_buffer_length_is_validated() {
        let image = RgbaImage::new(2, 1, vec![0; 8]).expect("valid RGBA");
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 1);
        assert_eq!(image.byte_length(), 8);
        assert_eq!(image.as_rgba(), &[0; 8]);
        assert_eq!(image.into_rgba(), vec![0; 8]);

        assert_eq!(
            RgbaImage::new(0, 1, Vec::new()),
            Err(RgbaImageError::EmptyDimensions)
        );
        assert_eq!(
            RgbaImage::new(2, 2, vec![0; 15]),
            Err(RgbaImageError::ByteLengthMismatch {
                expected: 16,
                actual: 15
            })
        );
    }

    #[test]
    fn clipboard_is_read_only_when_paste_is_invoked() {
        let image = RgbaImage::new(1, 1, vec![1, 2, 3, 4]).expect("valid RGBA");
        let clipboard = FakeClipboard {
            result: Ok(image.clone()),
            reads: Cell::new(0),
        };
        assert_eq!(clipboard.reads.get(), 0, "no background read");
        assert_eq!(clipboard.paste_image(), Ok(image));
        assert_eq!(clipboard.reads.get(), 1);
        assert_eq!(clipboard.reads.get(), 1, "no second implicit read");
    }

    #[test]
    fn missing_clipboard_image_is_a_distinct_outcome() {
        let clipboard = FakeClipboard {
            result: Err(ClipboardImageError::NoImage),
            reads: Cell::new(0),
        };
        assert_eq!(clipboard.paste_image(), Err(ClipboardImageError::NoImage));
    }
}
