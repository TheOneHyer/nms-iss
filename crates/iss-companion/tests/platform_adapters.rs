//! Integration coverage for task 15.1 platform adapters.
//!
//! Every source is synthetic. Temporary directory trees stand in for Steam
//! and the Windows fonts folder; in-memory resolvers stand in for
//! `SHGetKnownFolderPath`; and a fixed theme source stands in for the Windows
//! registry, high-contrast API, and system colors. No real user profile,
//! registry value, screenshot, Steam install, or font file is read.

use std::fs;
use std::path::PathBuf;

use iss_companion::platform::{
    AppMode, DirectoryLister, FileSystemFontProvider, FontOrigin, FontRole, FontSet, KnownFolder,
    ScreenshotFolderSource, SystemColor, SystemColors, SystemTheme, TestDirectoryLister,
    TestFontProvider, TestKnownFolderResolver, TestThemeSource, ThemeSource,
    app_theme_from_registry_value, color_from_colorref, discover_known_screenshot_folders,
    discover_steam_screenshot_folders, discover_steam_screenshot_folders_with,
    high_contrast_from_flags,
};
use iss_logic::companion_run::ScreenshotSourceKind;
use iss_logic::workbench_theme::Rgb;

fn make_dir(path: &std::path::Path) {
    fs::create_dir_all(path).expect("create synthetic directory");
}

#[test]
fn known_folder_resolver_drives_windows_and_captures_candidates() {
    let temp = tempfile::tempdir().expect("temp known folders");
    let screenshots = temp
        .path()
        .join("OneDrive")
        .join("Pictures")
        .join("Screenshots");
    let captures = temp.path().join("DVR").join("Captures");
    let videos = temp.path().join("Videos");
    let resolver = TestKnownFolderResolver::new()
        .with_folder(KnownFolder::Screenshots, &screenshots)
        .with_folder(KnownFolder::Captures, &captures)
        .with_folder(KnownFolder::Videos, &videos);

    let sources = discover_known_screenshot_folders(&resolver);
    assert_eq!(
        sources,
        vec![
            ScreenshotFolderSource::new(ScreenshotSourceKind::WindowsScreenshots, screenshots),
            ScreenshotFolderSource::new(ScreenshotSourceKind::Captures, captures),
        ]
    );
}

#[test]
fn captures_lookup_failure_uses_videos_captures() {
    let temp = tempfile::tempdir().expect("temp known folders");
    let videos = temp.path().join("Redirected Videos");
    let resolver = TestKnownFolderResolver::new()
        .with_unavailable(KnownFolder::Captures)
        .with_folder(KnownFolder::Videos, &videos);

    assert_eq!(
        discover_known_screenshot_folders(&resolver),
        vec![ScreenshotFolderSource::new(
            ScreenshotSourceKind::Captures,
            videos.join("Captures")
        )]
    );
}

#[test]
fn steam_discovery_reads_only_a_synthetic_account_tree() {
    let temp = tempfile::tempdir().expect("temp Steam tree");
    let steam = temp.path().join("Steam");
    let userdata = steam.join("userdata");
    let account_a = userdata.join("111");
    let account_b = userdata.join("222");
    let screenshots_a = account_a
        .join("760")
        .join("remote")
        .join("275850")
        .join("screenshots");
    let screenshots_b = account_b
        .join("760")
        .join("remote")
        .join("275850")
        .join("screenshots");
    make_dir(&screenshots_a);
    make_dir(&account_b); // No screenshots directory for this account.
    fs::write(userdata.join("unrelated-file"), b"not a directory").expect("synthetic file");

    assert_eq!(
        discover_steam_screenshot_folders(&steam).expect("synthetic Steam tree"),
        vec![screenshots_a.clone()]
    );

    let synthetic = TestDirectoryLister::new()
        .with_directory(&account_a)
        .with_directory(&account_b)
        .with_directory(&screenshots_a)
        .with_directory(&screenshots_b)
        .with_listing(&userdata, vec![account_b, account_a]);
    let mut expected = vec![screenshots_a, screenshots_b];
    expected.sort();
    assert_eq!(
        discover_steam_screenshot_folders_with(&steam, &synthetic).expect("synthetic lister"),
        expected
    );
}

#[test]
fn font_discovery_uses_temp_font_files_and_bundled_fallback() {
    let temp = tempfile::tempdir().expect("temp fonts");
    fs::write(temp.path().join("segoeui.ttf"), b"synthetic-ui").expect("UI fixture");
    fs::write(temp.path().join("consola.ttf"), b"synthetic-mono").expect("mono fixture");
    let provider = FileSystemFontProvider::new(temp.path());

    let fonts = iss_companion::platform::discover_fonts(&provider);
    assert_eq!(fonts.ui.role, FontRole::Ui);
    assert_eq!(fonts.ui.origin, FontOrigin::WindowsFile);
    assert_eq!(fonts.ui.file_name.as_deref(), Some("segoeui.ttf"));
    assert_eq!(fonts.ui.bytes(), Some(b"synthetic-ui".as_slice()));
    assert_eq!(
        fonts.ui.path.as_deref(),
        Some(temp.path().join("segoeui.ttf").as_path())
    );
    assert_eq!(fonts.monospace.file_name.as_deref(), Some("consola.ttf"));
    assert!(!fonts.is_fully_bundled());

    let ui_only = TestFontProvider::new()
        .with_font("arial.ttf", b"alternate-ui")
        .with_font("consola.ttf", b"");
    let fonts = iss_companion::platform::discover_fonts(&ui_only);
    assert_eq!(fonts.ui.file_name.as_deref(), Some("arial.ttf"));
    assert_eq!(fonts.monospace, FontSet::bundled().monospace);
    assert!(fonts.monospace.is_bundled());

    let no_fonts = iss_companion::platform::discover_fonts(&TestFontProvider::new());
    assert_eq!(no_fonts, FontSet::bundled());
    assert_eq!(no_fonts.ui.bytes(), None);
    assert!(no_fonts.ui.display_name().contains("bundled"));
}

#[test]
fn theme_values_are_deterministic_and_convert_windows_representations() {
    let colors = SystemColors::new(
        Rgb::new(250, 250, 250),
        Rgb::new(10, 10, 10),
        Rgb::new(80, 80, 80),
        Rgb::new(240, 240, 240),
        Rgb::new(20, 20, 20),
        Rgb::new(0, 100, 200),
        Rgb::new(255, 255, 255),
        Rgb::new(100, 100, 100),
        Rgb::new(0, 90, 180),
    );
    let source = TestThemeSource::new(SystemTheme::Dark)
        .with_high_contrast(true)
        .with_colors(colors);
    let snapshot = source.snapshot();
    assert_eq!(snapshot.app_theme(), AppMode::Dark);
    assert!(snapshot.is_high_contrast());
    assert_eq!(snapshot.system_colors(), colors);
    assert_eq!(colors.color(SystemColor::Window), Rgb::new(250, 250, 250));
    assert_eq!(SystemColor::ALL.len(), 9);

    assert_eq!(app_theme_from_registry_value(Some(0)), SystemTheme::Dark);
    assert_eq!(app_theme_from_registry_value(Some(1)), SystemTheme::Light);
    assert_eq!(app_theme_from_registry_value(None), SystemTheme::Light);
    assert!(!high_contrast_from_flags(0));
    assert!(high_contrast_from_flags(0x8000_0001));
    assert_eq!(color_from_colorref(0x0000_00FF), Rgb::new(255, 0, 0));
    assert_eq!(color_from_colorref(0x00FF_FFFF), Rgb::new(255, 255, 255));
}

#[test]
fn synthetic_directory_lister_reports_permission_failure() {
    let steam = PathBuf::from(r"C:\SyntheticSteam");
    let lister = TestDirectoryLister::new()
        .with_failure(steam.join("userdata"), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        discover_steam_screenshot_folders_with(&steam, &lister)
            .expect_err("synthetic failure")
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert!(!lister.is_directory(&steam));
}
