//! Read-only inspection of the game folder: build, NMS.rs loader, conflicts.

use std::path::Path;

use iss_logic::build_marker::{self, BuildResult};
use iss_logic::pe::{self, VersionInfo};

use super::fsread;
use super::report::{ConflictsReport, NmsRsReport};

/// Loader file names NMS.rs may install under, in detection order.
pub const NMSRS_LOADER_NAMES: [&str; 4] =
    ["xinput9_1_0.dll", "winmm.dll", "version.dll", "nms_rs.asi"];

/// Everything the doctor reads out of a game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInspection {
    pub build: BuildResult,
    pub marker_build: Option<String>,
    pub resource_build: Option<String>,
    pub nmsrs: NmsRsReport,
    pub conflicts: ConflictsReport,
}

/// Inspects `<game_dir>\Binaries` without writing anything.
#[must_use]
pub fn inspect(game_dir: &Path) -> GameInspection {
    let binaries = game_dir.join("Binaries");
    let exe = fsread::read_bytes(&binaries.join("NMS.exe")).ok();
    let marker_build = exe.as_deref().and_then(build_marker::build_from_bytes);
    let resource_build = exe
        .as_deref()
        .and_then(pe::version_resource)
        .and_then(version_string);
    let build = build_marker::decide_build(marker_build.as_deref(), resource_build.as_deref());

    let names = fsread::list_file_names(&binaries).unwrap_or_default();
    let winhttp_dll = names
        .iter()
        .any(|name| name.eq_ignore_ascii_case("winhttp.dll"));
    let asi_loader = names
        .iter()
        .filter(|name| is_asi_candidate(name))
        .any(|name| {
            fsread::read_bytes(&binaries.join(name))
                .is_ok_and(|bytes| pe::is_ultimate_asi_loader(&bytes))
        });
    let nmsrs = detect_nmsrs(&binaries);

    GameInspection {
        build,
        marker_build,
        resource_build,
        nmsrs,
        conflicts: ConflictsReport {
            winhttp_dll,
            asi_loader,
        },
    }
}

fn detect_nmsrs(binaries: &Path) -> NmsRsReport {
    for name in NMSRS_LOADER_NAMES {
        let Ok(bytes) = fsread::read_bytes(&binaries.join(name)) else {
            continue;
        };
        if !pe::is_nmsrs_loader(&bytes) {
            continue;
        }
        let version = pe::version_resource(&bytes)
            .and_then(version_string)
            .unwrap_or_else(|| "unknown".to_owned());
        return NmsRsReport {
            installed: true,
            loader_file: Some(name.to_owned()),
            version: Some(version),
        };
    }
    NmsRsReport {
        installed: false,
        loader_file: None,
        version: None,
    }
}

fn version_string(info: VersionInfo) -> Option<String> {
    info.file_version.or(info.product_version)
}

fn is_asi_candidate(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("asi"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn detects_marker_build_and_conflicts_in_a_fixture() {
        let game = tempfile::tempdir().expect("tempdir");
        let binaries = game.path().join("Binaries");
        fs::create_dir_all(&binaries).expect("mkdir");
        fs::write(
            binaries.join("NMS.exe"),
            b"junk186923\0\0https://svn.hellogames.dev/trunk",
        )
        .expect("write exe");
        fs::write(binaries.join("xinput9_1_0.dll"), b"NMS.rs proxy marker").expect("write loader");
        fs::write(binaries.join("WinHttp.DLL"), b"conflict").expect("write conflict");

        let found = inspect(game.path());
        assert_eq!(found.marker_build.as_deref(), Some("186923"));
        assert_eq!(found.resource_build, None);
        assert_eq!(found.build.value_str(), "186923");
        assert_eq!(found.build.source_str(), "marker");
        assert!(found.nmsrs.installed);
        assert_eq!(found.nmsrs.loader_file.as_deref(), Some("xinput9_1_0.dll"));
        assert_eq!(found.nmsrs.version.as_deref(), Some("unknown"));
        assert!(found.conflicts.winhttp_dll);
        assert!(!found.conflicts.asi_loader);
    }

    #[test]
    fn missing_game_folder_is_unknown_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let found = inspect(dir.path());
        assert_eq!(found.build, BuildResult::Unknown);
        assert!(!found.nmsrs.installed);
        assert!(!found.conflicts.winhttp_dll);
        assert!(!found.conflicts.asi_loader);
    }

    #[test]
    fn version_prefers_file_version() {
        let info = VersionInfo {
            file_version: Some("4.0.9".to_owned()),
            product_version: Some("4.0.0".to_owned()),
        };
        assert_eq!(version_string(info).as_deref(), Some("4.0.9"));
        assert_eq!(
            version_string(VersionInfo {
                file_version: None,
                product_version: Some("4.0.0".to_owned()),
            })
            .as_deref(),
            Some("4.0.0")
        );
    }
}
