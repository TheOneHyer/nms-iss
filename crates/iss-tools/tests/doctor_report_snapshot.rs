//! Snapshot test for the doctor's human-readable report.
//!
//! `render_text` is pure: the report and local configuration below are fixed
//! values, so the expected text is exact and independent of the machine, the
//! game install, and the tool probes. No environment or file-system access.

use iss_tools::doctor::report::render_text;
use iss_tools::doctor::{
    CheckStatus, ConflictsReport, DoctorReport, GameReport, LocalConfig, NmSpyReport, NmsRsReport,
    ToolReport,
};

fn fixed_report() -> DoctorReport {
    DoctorReport {
        schema: 1,
        generated_at: "2026-11-28T12:00:00Z".to_owned(),
        overall: CheckStatus::Warn,
        tools: vec![
            ToolReport {
                name: "rust".to_owned(),
                required: true,
                found: Some("1.100.1".to_owned()),
                min: "1.100.1".to_owned(),
                status: CheckStatus::Ok,
            },
            ToolReport {
                name: "ghidra".to_owned(),
                required: true,
                found: None,
                min: "12.2".to_owned(),
                status: CheckStatus::Fail,
            },
        ],
        game: GameReport {
            dir: Some(r"D:\Steam\steamapps\common\No Man's Sky".to_owned()),
            dir_source: "steam-libraryfolders".to_owned(),
            build: "186923".to_owned(),
            build_source: "marker+resource".to_owned(),
            steam_buildid: Some("26924890".to_owned()),
        },
        nmsrs: NmsRsReport {
            installed: true,
            loader_file: Some("xinput9_1_0.dll".to_owned()),
            version: Some("4.0.9".to_owned()),
        },
        conflicts: ConflictsReport {
            winhttp_dll: true,
            asi_loader: true,
        },
        nmspy: NmSpyReport {
            installed: Some("187080.0".to_owned()),
            matches_build: false,
            status: CheckStatus::Warn,
        },
        warnings: vec!["nmspy 187080.0 does not match game build 186923".to_owned()],
        failures: vec!["ghidra: missing (min 12.2)".to_owned()],
    }
}

fn fixed_local() -> LocalConfig {
    LocalConfig {
        schema: 1,
        generated_at: "2026-11-28T12:00:00Z".to_owned(),
        game_dir: r"D:\Steam\steamapps\common\No Man's Sky".to_owned(),
        game_dir_source: "steam-libraryfolders".to_owned(),
        saves_dir: r"C:\Users\tester\AppData\Roaming\HelloGames\NMS".to_owned(),
        game_build: "186923".to_owned(),
        game_build_source: "marker+resource".to_owned(),
        steam_buildid: "26924890".to_owned(),
        steam_dir: r"D:\Steam".to_owned(),
    }
}

const EXPECTED: &str = r"ISS environment doctor
generated: 2026-11-28T12:00:00Z
overall: warn

tools:
  name           status found            min
  rust           ok 1.100.1          1.100.1
  ghidra         fail -                12.2

game:
  dir: D:\Steam\steamapps\common\No Man's Sky (steam-libraryfolders)
  build: 186923 (marker+resource)
  steam buildid: 26924890 (diagnostic only)
  saves: C:\Users\tester\AppData\Roaming\HelloGames\NMS

NMS.rs:
  installed: true
  loader: xinput9_1_0.dll
  version: 4.0.9

conflicts:
  winhttp.dll: true
  ASI loader: true

nmspy:
  installed: 187080.0
  matches build: false
  status: warn

warnings:
  - nmspy 187080.0 does not match game build 186923
failures:
  - ghidra: missing (min 12.2)
";

#[test]
fn text_report_matches_snapshot() {
    let text = render_text(&fixed_report(), &fixed_local());
    assert_eq!(text, EXPECTED);
}
