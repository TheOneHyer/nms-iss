//! Windows app theme, high-contrast state, and system colors.
//!
//! The adapter is read-only. It reads the per-user `AppsUseLightTheme` value,
//! asks `SystemParametersInfoW` for high contrast, and reads the standard
//! `GetSysColor` roles. It does not change a Windows setting, enumerate
//! processes, inspect a window, or capture pixels.
//!
//! Tests use [`TestThemeSource`]. The pure conversion helpers for the
//! registry DWORD, high-contrast flags, and COLORREF values can be tested
//! without touching the real registry, display, or system settings.

use std::fmt;

use iss_logic::workbench_theme::Rgb;

/// Windows app light/dark mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SystemTheme {
    /// Light app mode (`AppsUseLightTheme` nonzero).
    #[default]
    Light,
    /// Dark app mode (`AppsUseLightTheme` zero).
    Dark,
}

impl SystemTheme {
    /// Stable label for settings and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// True for dark app mode.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}

impl fmt::Display for SystemTheme {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Alias used by callers that describe the value as an app mode.
pub type AppMode = SystemTheme;

/// Standard Windows system color roles used by high-contrast rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemColor {
    /// Window background.
    Window,
    /// Window text.
    WindowText,
    /// Window frame.
    WindowFrame,
    /// Button/control face.
    ButtonFace,
    /// Button/control text.
    ButtonText,
    /// Selected item background.
    Highlight,
    /// Selected item text.
    HighlightText,
    /// Disabled or secondary text.
    GrayText,
    /// Hyperlink/hot text.
    HotLight,
}

impl SystemColor {
    /// Every role collected by this adapter, in stable order.
    pub const ALL: [Self; 9] = [
        Self::Window,
        Self::WindowText,
        Self::WindowFrame,
        Self::ButtonFace,
        Self::ButtonText,
        Self::Highlight,
        Self::HighlightText,
        Self::GrayText,
        Self::HotLight,
    ];

    /// Stable role label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::WindowText => "window-text",
            Self::WindowFrame => "window-frame",
            Self::ButtonFace => "button-face",
            Self::ButtonText => "button-text",
            Self::Highlight => "highlight",
            Self::HighlightText => "highlight-text",
            Self::GrayText => "gray-text",
            Self::HotLight => "hot-light",
        }
    }
}

/// Windows system colors converted from COLORREF to sRGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SystemColors {
    /// Window background.
    pub window: Rgb,
    /// Window text.
    pub window_text: Rgb,
    /// Window frame.
    pub window_frame: Rgb,
    /// Button/control face.
    pub button_face: Rgb,
    /// Button/control text.
    pub button_text: Rgb,
    /// Selected item background.
    pub highlight: Rgb,
    /// Selected item text.
    pub highlight_text: Rgb,
    /// Disabled or secondary text.
    pub gray_text: Rgb,
    /// Hyperlink/hot text.
    pub hot_light: Rgb,
}

impl SystemColors {
    /// Creates a complete system-color snapshot.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        window: Rgb,
        window_text: Rgb,
        window_frame: Rgb,
        button_face: Rgb,
        button_text: Rgb,
        highlight: Rgb,
        highlight_text: Rgb,
        gray_text: Rgb,
        hot_light: Rgb,
    ) -> Self {
        Self {
            window,
            window_text,
            window_frame,
            button_face,
            button_text,
            highlight,
            highlight_text,
            gray_text,
            hot_light,
        }
    }

    /// Returns one role from this snapshot.
    #[must_use]
    pub const fn color(self, role: SystemColor) -> Rgb {
        match role {
            SystemColor::Window => self.window,
            SystemColor::WindowText => self.window_text,
            SystemColor::WindowFrame => self.window_frame,
            SystemColor::ButtonFace => self.button_face,
            SystemColor::ButtonText => self.button_text,
            SystemColor::Highlight => self.highlight,
            SystemColor::HighlightText => self.highlight_text,
            SystemColor::GrayText => self.gray_text,
            SystemColor::HotLight => self.hot_light,
        }
    }

    /// Reads every supported role from `GetSysColor`.
    #[cfg(windows)]
    #[must_use]
    pub fn from_windows() -> Self {
        use windows_sys::Win32::Graphics::Gdi::{
            COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
            COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWFRAME, COLOR_WINDOWTEXT, GetSysColor,
        };

        // SAFETY: GetSysColor is a read-only query for a standard color index
        // and has no pointer parameters.
        let read = |index| unsafe { color_from_colorref(GetSysColor(index)) };
        Self {
            window: read(COLOR_WINDOW),
            window_text: read(COLOR_WINDOWTEXT),
            window_frame: read(COLOR_WINDOWFRAME),
            button_face: read(COLOR_BTNFACE),
            button_text: read(COLOR_BTNTEXT),
            highlight: read(COLOR_HIGHLIGHT),
            highlight_text: read(COLOR_HIGHLIGHTTEXT),
            gray_text: read(COLOR_GRAYTEXT),
            hot_light: read(COLOR_HOTLIGHT),
        }
    }
}

impl Default for SystemColors {
    fn default() -> Self {
        Self {
            window: Rgb::new(255, 255, 255),
            window_text: Rgb::new(0, 0, 0),
            window_frame: Rgb::new(0, 0, 0),
            button_face: Rgb::new(240, 240, 240),
            button_text: Rgb::new(0, 0, 0),
            highlight: Rgb::new(0, 120, 215),
            highlight_text: Rgb::new(255, 255, 255),
            gray_text: Rgb::new(109, 109, 109),
            hot_light: Rgb::new(0, 102, 204),
        }
    }
}

/// One consistent snapshot of the Windows theme inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ThemeSnapshot {
    /// Windows app light/dark mode.
    pub theme: SystemTheme,
    /// True when Windows high contrast is active.
    pub high_contrast: bool,
    /// Current standard system colors.
    pub colors: SystemColors,
}

impl ThemeSnapshot {
    /// Creates a snapshot.
    #[must_use]
    pub const fn new(theme: SystemTheme, high_contrast: bool, colors: SystemColors) -> Self {
        Self {
            theme,
            high_contrast,
            colors,
        }
    }

    /// Returns the app theme.
    #[must_use]
    pub const fn app_theme(self) -> SystemTheme {
        self.theme
    }

    /// Alias for [`Self::app_theme`].
    #[must_use]
    pub const fn mode(self) -> SystemTheme {
        self.theme
    }

    /// Returns the system color snapshot.
    #[must_use]
    pub const fn system_colors(self) -> SystemColors {
        self.colors
    }

    /// True when the app mode is dark.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        self.theme.is_dark()
    }

    /// True when Windows high contrast is active.
    #[must_use]
    pub const fn is_high_contrast(self) -> bool {
        self.high_contrast
    }
}

/// Alias for the complete platform theme value.
pub type PlatformTheme = ThemeSnapshot;

/// Injected source of Windows theme values.
pub trait ThemeSource: Send + Sync {
    /// Reads one internally consistent theme snapshot.
    fn snapshot(&self) -> ThemeSnapshot;

    /// Returns the app light/dark mode.
    fn app_theme(&self) -> SystemTheme {
        self.snapshot().theme
    }

    /// Returns the high-contrast state.
    fn high_contrast(&self) -> bool {
        self.snapshot().high_contrast
    }

    /// Returns the system colors.
    fn system_colors(&self) -> SystemColors {
        self.snapshot().colors
    }
}

impl<F> ThemeSource for F
where
    F: Fn() -> ThemeSnapshot + Send + Sync,
{
    fn snapshot(&self) -> ThemeSnapshot {
        self()
    }
}

/// Windows registry, high-contrast, and system-color implementation.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsThemeSource;

#[cfg(windows)]
impl WindowsThemeSource {
    /// Creates the Windows source. No registry or system value is read until
    /// a trait method is called.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
impl ThemeSource for WindowsThemeSource {
    fn snapshot(&self) -> ThemeSnapshot {
        ThemeSnapshot {
            theme: windows_app_theme(),
            high_contrast: windows_high_contrast(),
            colors: SystemColors::from_windows(),
        }
    }
}

/// In-memory theme source for tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TestThemeSource {
    snapshot: ThemeSnapshot,
}

impl TestThemeSource {
    /// Creates a test source with default system colors and no high contrast.
    #[must_use]
    pub fn new(theme: SystemTheme) -> Self {
        Self {
            snapshot: ThemeSnapshot {
                theme,
                high_contrast: false,
                colors: SystemColors::default(),
            },
        }
    }

    /// Creates a test source from a complete snapshot.
    #[must_use]
    pub const fn from_snapshot(snapshot: ThemeSnapshot) -> Self {
        Self { snapshot }
    }

    /// Sets the high-contrast value.
    #[must_use]
    pub const fn with_high_contrast(mut self, high_contrast: bool) -> Self {
        self.snapshot.high_contrast = high_contrast;
        self
    }

    /// Sets the system colors.
    #[must_use]
    pub const fn with_colors(mut self, colors: SystemColors) -> Self {
        self.snapshot.colors = colors;
        self
    }

    /// Sets the app theme.
    #[must_use]
    pub const fn with_theme(mut self, theme: SystemTheme) -> Self {
        self.snapshot.theme = theme;
        self
    }
}

impl ThemeSource for TestThemeSource {
    fn snapshot(&self) -> ThemeSnapshot {
        self.snapshot
    }
}

/// Alias for callers that prefer the shorter test-double name.
pub type TestTheme = TestThemeSource;
/// Alias for callers that prefer the platform-specific name.
pub type WindowsTheme = WindowsThemeSource;

/// Maps the `AppsUseLightTheme` DWORD to an app theme.
///
/// A missing value uses Windows' light default. A present zero is dark; any
/// other value is light.
#[must_use]
pub const fn app_theme_from_registry_value(value: Option<u32>) -> SystemTheme {
    match value {
        Some(0) => SystemTheme::Dark,
        Some(_) | None => SystemTheme::Light,
    }
}

/// Maps `HIGHCONTRASTW.dwFlags` to the high-contrast state.
#[must_use]
pub const fn high_contrast_from_flags(flags: u32) -> bool {
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;
    flags & HCF_HIGHCONTRASTON != 0
}

/// Converts a Windows COLORREF (`0x00bbggrr`) to sRGB.
#[must_use]
pub fn color_from_colorref(colorref: u32) -> Rgb {
    Rgb::new(
        channel(colorref),
        channel(colorref >> 8),
        channel(colorref >> 16),
    )
}

fn channel(value: u32) -> u8 {
    u8::try_from(value & 0xFF).unwrap_or(u8::MAX)
}

#[cfg(windows)]
fn windows_app_theme() -> SystemTheme {
    use std::ptr;

    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

    const SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    const VALUE: &str = "AppsUseLightTheme";

    let subkey = wide_null(SUBKEY);
    let value = wide_null(VALUE);
    let mut data = 0_u32;
    let Ok(mut size) = u32::try_from(std::mem::size_of_val(&data)) else {
        return SystemTheme::Light;
    };

    // SAFETY: both wide strings are live NUL-terminated buffers, the data
    // pointer and size describe a writable u32, and the DWORD type restriction
    // lets RegGetValueW reject a non-DWORD value. The key is read only.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut size,
        )
    };
    if result == 0 && size == 4 {
        app_theme_from_registry_value(Some(data))
    } else {
        app_theme_from_registry_value(None)
    }
}

#[cfg(windows)]
fn windows_high_contrast() -> bool {
    use std::ptr;

    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

    #[repr(C)]
    struct HighContrast {
        cb_size: u32,
        flags: u32,
        default_scheme: *mut u16,
    }

    let mut value = HighContrast {
        cb_size: match u32::try_from(std::mem::size_of::<HighContrast>()) {
            Ok(size) => size,
            Err(_) => return false,
        },
        flags: 0,
        default_scheme: ptr::null_mut(),
    };
    let size = value.cb_size;
    // SAFETY: `value` is a writable HIGHCONTRASTW-compatible structure with
    // the required cbSize and remains live for this synchronous query.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, size, (&raw mut value).cast(), 0) };
    ok != 0 && high_contrast_from_flags(value.flags)
}

#[cfg(windows)]
fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_theme_conversion_handles_light_dark_and_missing_values() {
        assert_eq!(app_theme_from_registry_value(Some(0)), SystemTheme::Dark);
        assert_eq!(app_theme_from_registry_value(Some(1)), SystemTheme::Light);
        assert_eq!(app_theme_from_registry_value(Some(2)), SystemTheme::Light);
        assert_eq!(app_theme_from_registry_value(None), SystemTheme::Light);
        assert!(SystemTheme::Dark.is_dark());
        assert!(!SystemTheme::Light.is_dark());
    }

    #[test]
    fn high_contrast_uses_the_documented_flag_bit() {
        assert!(!high_contrast_from_flags(0));
        assert!(high_contrast_from_flags(1));
        assert!(high_contrast_from_flags(0x8000_0001));
        assert!(!high_contrast_from_flags(0x8000_0000));
    }

    #[test]
    fn colorref_converts_bgr_order_to_srgb() {
        assert_eq!(color_from_colorref(0x0000_0000), Rgb::new(0, 0, 0));
        assert_eq!(color_from_colorref(0x00FF_FFFF), Rgb::new(255, 255, 255));
        assert_eq!(color_from_colorref(0x0033_66CC), Rgb::new(0xCC, 0x66, 0x33));
        assert_eq!(color_from_colorref(0x00FF_0000), Rgb::new(0, 0, 255));
        assert_eq!(color_from_colorref(0x0000_FF00), Rgb::new(0, 255, 0));
        assert_eq!(color_from_colorref(0x0000_00FF), Rgb::new(255, 0, 0));
    }

    #[test]
    fn test_source_exposes_theme_high_contrast_and_system_colors() {
        let colors = SystemColors {
            window: Rgb::new(1, 2, 3),
            window_text: Rgb::new(4, 5, 6),
            window_frame: Rgb::new(7, 8, 9),
            button_face: Rgb::new(10, 11, 12),
            button_text: Rgb::new(13, 14, 15),
            highlight: Rgb::new(16, 17, 18),
            highlight_text: Rgb::new(19, 20, 21),
            gray_text: Rgb::new(22, 23, 24),
            hot_light: Rgb::new(25, 26, 27),
        };
        let source = TestThemeSource::new(SystemTheme::Dark)
            .with_high_contrast(true)
            .with_colors(colors);
        let snapshot = source.snapshot();
        assert_eq!(snapshot.theme, SystemTheme::Dark);
        assert!(snapshot.high_contrast);
        assert!(snapshot.is_dark());
        assert!(snapshot.is_high_contrast());
        assert_eq!(snapshot.app_theme(), SystemTheme::Dark);
        assert_eq!(snapshot.mode(), SystemTheme::Dark);
        assert_eq!(snapshot.system_colors(), colors);
        assert_eq!(source.app_theme(), SystemTheme::Dark);
        assert!(source.high_contrast());
        assert_eq!(source.system_colors(), colors);
        assert_eq!(colors.color(SystemColor::WindowText), Rgb::new(4, 5, 6));
        assert_eq!(SystemColor::ALL.len(), 9);
    }

    #[test]
    fn closure_source_is_injectable_and_consistent() {
        let snapshot = ThemeSnapshot::new(SystemTheme::Dark, true, SystemColors::default());
        let source = || snapshot;
        assert_eq!(source.snapshot(), snapshot);
        assert_eq!(source.app_theme(), SystemTheme::Dark);
        assert!(source.high_contrast());
    }
}
