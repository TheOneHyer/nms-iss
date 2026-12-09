//! Integration tests for `iss-tools doctor` against temporary fixture trees.
//!
//! Every path is under a `tempfile` temp directory: the fake game folder,
//! fake saves folder, fake Steam library, and the doctor's own output files.
//! No path inside the real No Man's Sky game or save folders is used.
//!
//! The fixtures cover the design's doctor schemas and the read-only guarantee:
//! input files are snapshotted (relative path, size, mtime, hash) before the
//! run and must be identical afterwards.

use std::collections::BTreeSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use iss_logic::version::Version;
use iss_tools::cli::{DoctorArgs, Format};
use iss_tools::doctor::{
    self, CheckStatus, ConflictsReport, DoctorEnv, DoctorReport, LocalConfig, NmSpyDetection,
    NmSpyProbe, NmsRsReport, ToolDetection, ToolInventory, ToolProbe, ToolSpec,
};

// --- Fixture construction -------------------------------------------------

const BUILD_MARKER: &str = "186923";
const STEAM_BUILD_ID: &str = "26924890";

/// A temp root holding fake saves, a fake Steam library, and output paths.
struct Sandbox {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    saves_dir: PathBuf,
    out_dir: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().to_path_buf();
        let saves_dir = root.join("appdata").join("HelloGames").join("NMS");
        write_saves(&saves_dir);
        let out_dir = root.join("out");
        Self {
            _tmp: tmp,
            root,
            saves_dir,
            out_dir,
        }
    }

    fn env(&self, iss_game_dir: Option<&Path>, steam_path: Option<&Path>) -> DoctorEnv {
        DoctorEnv {
            repo_root: self.root.join("repo"),
            iss_game_dir: iss_game_dir.map(Path::to_path_buf),
            appdata: Some(self.root.join("appdata")),
            steam_path: steam_path.map(Path::to_path_buf),
        }
    }

    fn args(&self, game_dir: Option<PathBuf>) -> DoctorArgs {
        DoctorArgs {
            game_dir,
            json: self.out_dir.join("doctor.json"),
            local: self.out_dir.join("local.toml"),
            format: Format::Text,
        }
    }

    fn run(
        args: &DoctorArgs,
        env: &DoctorEnv,
        inventory: &ToolInventory,
        probe: &dyn ToolProbe,
        nmspy_probe: &dyn NmSpyProbe,
    ) -> RunResult {
        let code = doctor::run_with(args, env, inventory, probe, nmspy_probe);
        let json = fs::read_to_string(&args.json).expect("doctor.json written");
        let toml_text = fs::read_to_string(&args.local).expect("local.toml written");
        let report: DoctorReport = serde_json::from_str(&json).expect("valid doctor.json");
        let local: LocalConfig = toml::from_str(&toml_text).expect("valid local.toml");
        RunResult {
            code,
            json,
            toml_text,
            report,
            local,
        }
    }
}

struct RunResult {
    code: ExitCode,
    json: String,
    toml_text: String,
    report: DoctorReport,
    local: LocalConfig,
}

fn write_saves(saves_dir: &Path) {
    let slot = saves_dir.join("st_123456789");
    fs::create_dir_all(&slot).expect("create saves fixture");
    fs::write(slot.join("save.hg"), b"save-slot-data").expect("write save.hg");
    fs::write(slot.join("mf_save.hg"), b"save-slot-meta").expect("write mf_save.hg");
    fs::write(saves_dir.join("accountdata.hg"), b"account-data").expect("write accountdata");
    fs::write(saves_dir.join("mf_accountdata.hg"), b"account-meta").expect("write mf_account");
}

/// Builds `<parent>/No Man's Sky/Binaries` with the given marker build.
fn make_game(parent: &Path, build: &str) -> PathBuf {
    let game = parent.join("No Man's Sky");
    let binaries = game.join("Binaries");
    fs::create_dir_all(&binaries).expect("create Binaries");
    let exe = format!("junk{build}\0\0https://svn.hellogames.dev/trunk/NMS.exe");
    fs::write(binaries.join("NMS.exe"), exe.as_bytes()).expect("write NMS.exe");

    let mut loader = export_pe(&["XInputGetState"]);
    loader.extend_from_slice(b"NMS.rs proxy marker");
    fs::write(binaries.join("xinput9_1_0.dll"), loader).expect("write NMS.rs loader");

    fs::write(binaries.join("winhttp.dll"), b"conflicting loader").expect("write winhttp.dll");
    fs::write(
        binaries.join("dinput8.dll"),
        export_pe(&["IsUltimateASILoader"]),
    )
    .expect("write ASI loader");
    game
}

/// Builds a Steam install with one library, `appmanifest_275850.acf`, and the game.
fn make_steam(root: &Path, build: &str) -> PathBuf {
    let steamapps = root.join("steamapps");
    let library = root.join("library");
    fs::create_dir_all(&steamapps).expect("create steamapps");
    fs::create_dir_all(&library).expect("create library");

    let library_text = library.to_string_lossy().replace('\\', "\\\\");
    let vdf = format!(
        "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{library_text}\"\n\t}}\n}}\n"
    );
    fs::write(steamapps.join("libraryfolders.vdf"), vdf).expect("write libraryfolders.vdf");

    let game = make_game(&library.join("steamapps").join("common"), build);
    let manifest = format!(
        "\"AppState\"\n{{\n\t\"appid\"\t\t\"275850\"\n\t\"installdir\"\t\"No Man's Sky\"\n\t\"buildid\"\t\"{STEAM_BUILD_ID}\"\n}}\n"
    );
    fs::write(
        library.join("steamapps").join("appmanifest_275850.acf"),
        manifest,
    )
    .expect("write appmanifest");
    game
}

fn tool_spec(name: &str, min: &str) -> ToolSpec {
    ToolSpec {
        name: name.to_owned(),
        purpose: String::new(),
        min: min.to_owned(),
        min_version: Version::parse(min).expect("minimum version parses"),
        recorded: String::new(),
        source: String::new(),
        first_spec: String::new(),
    }
}

fn inventory(specs: &[(&str, &str)]) -> ToolInventory {
    ToolInventory {
        tools: specs
            .iter()
            .map(|(name, min)| tool_spec(name, min))
            .collect(),
        nmspy_default: "187080.0".to_owned(),
        pymhf: "0.2.5".to_owned(),
    }
}

struct FixedToolProbe(ToolDetection);

impl ToolProbe for FixedToolProbe {
    fn detect(&self, _tool: &ToolSpec) -> ToolDetection {
        self.0.clone()
    }
}

struct FixedNmSpyProbe(NmSpyDetection);

impl NmSpyProbe for FixedNmSpyProbe {
    fn detect(&self, _repo_root: &Path) -> NmSpyDetection {
        self.0.clone()
    }
}

fn all_tools_ok() -> FixedToolProbe {
    FixedToolProbe(ToolDetection::found("99.0.0"))
}

fn matching_nmspy() -> FixedNmSpyProbe {
    FixedNmSpyProbe(NmSpyDetection {
        python: None,
        version: Some("186923.0".to_owned()),
        note: None,
    })
}

fn nmspy_version(version: &str) -> FixedNmSpyProbe {
    FixedNmSpyProbe(NmSpyDetection {
        python: None,
        version: Some(version.to_owned()),
        note: None,
    })
}

// --- Read-only snapshots --------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileState {
    relative: PathBuf,
    size: u64,
    modified: SystemTime,
    hash: u64,
}

/// Recursively records every regular file's relative path, size, mtime, and hash.
fn snapshot(root: &Path) -> Vec<FileState> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<FileState>) {
        let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)
            .expect("read fixture dir")
            .map(|entry| entry.expect("dir entry"))
            .collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).expect("fixture metadata");
            if metadata.file_type().is_dir() {
                walk(root, &path, out);
            } else if metadata.file_type().is_file() {
                let bytes = fs::read(&path).expect("read fixture file");
                let mut hasher = DefaultHasher::new();
                bytes.hash(&mut hasher);
                out.push(FileState {
                    relative: path.strip_prefix(root).expect("under root").to_path_buf(),
                    size: metadata.len(),
                    modified: metadata.modified().expect("mtime"),
                    hash: hasher.finish(),
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

// --- Schema checks --------------------------------------------------------

fn json_keys(value: &serde_json::Value) -> BTreeSet<String> {
    value
        .as_object()
        .expect("JSON object")
        .keys()
        .cloned()
        .collect()
}

fn expected_keys(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

/// Asserts the design's `.iss/doctor.json` and `.iss/local.toml` keys exactly.
fn assert_design_schemas(json: &str, toml_text: &str) {
    let value: serde_json::Value = serde_json::from_str(json).expect("JSON parses");
    assert_eq!(
        json_keys(&value),
        expected_keys(&[
            "schema",
            "generated_at",
            "overall",
            "tools",
            "game",
            "nmsrs",
            "conflicts",
            "nmspy",
            "warnings",
            "failures",
        ])
    );
    assert_eq!(
        json_keys(&value["game"]),
        expected_keys(&[
            "dir",
            "dir_source",
            "build",
            "build_source",
            "steam_buildid"
        ])
    );
    assert_eq!(
        json_keys(&value["nmsrs"]),
        expected_keys(&["installed", "loader_file", "version"])
    );
    assert_eq!(
        json_keys(&value["conflicts"]),
        expected_keys(&["winhttp_dll", "asi_loader"])
    );
    assert_eq!(
        json_keys(&value["nmspy"]),
        expected_keys(&["installed", "matches_build", "status"])
    );
    let tool = &value["tools"][0];
    assert_eq!(
        json_keys(tool),
        expected_keys(&["name", "required", "found", "min", "status"])
    );

    let local: toml::Value = toml::from_str(toml_text).expect("TOML parses");
    let keys: BTreeSet<String> = local
        .as_table()
        .expect("TOML table")
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        keys,
        expected_keys(&[
            "schema",
            "generated_at",
            "game_dir",
            "game_dir_source",
            "saves_dir",
            "game_build",
            "game_build_source",
            "steam_buildid",
            "steam_dir",
        ])
    );
}

// --- Tests ----------------------------------------------------------------

#[test]
fn fixture_game_reports_build_loader_conflicts_and_schemas() {
    let sandbox = Sandbox::new();
    let env_game = make_game(&sandbox.root.join("env"), BUILD_MARKER);
    let steam_root = sandbox.root.join("steam");
    let steam_game = make_steam(&steam_root, "186924");

    let game_before = snapshot(&env_game);
    let saves_before = snapshot(&sandbox.saves_dir);
    let steam_before = snapshot(&steam_root);

    let env = sandbox.env(Some(&env_game), Some(&steam_root));
    // The CLI points at a different game; ISS_GAME_DIR must win.
    let args = sandbox.args(Some(steam_game));
    let inventory = inventory(&[("rust", "1.100.1"), ("gh", "2.90")]);
    let result = Sandbox::run(&args, &env, &inventory, &all_tools_ok(), &matching_nmspy());

    assert_eq!(result.code, ExitCode::SUCCESS);
    assert_design_schemas(&result.json, &result.toml_text);

    let report = &result.report;
    assert_eq!(report.schema, 1);
    assert_eq!(report.overall, CheckStatus::Ok);
    assert!(report.generated_at.ends_with('Z'));
    assert_eq!(
        report.game.dir,
        Some(env_game.to_string_lossy().into_owned())
    );
    assert_eq!(report.game.dir_source, "ISS_GAME_DIR");
    assert_eq!(report.game.build, BUILD_MARKER);
    assert_eq!(report.game.build_source, "marker");
    assert_eq!(
        report.nmsrs,
        NmsRsReport {
            installed: true,
            loader_file: Some("xinput9_1_0.dll".to_owned()),
            version: Some("unknown".to_owned()),
        }
    );
    assert_eq!(
        report.conflicts,
        ConflictsReport {
            winhttp_dll: true,
            asi_loader: true,
        }
    );
    assert_eq!(
        report.failures,
        Vec::<String>::new(),
        "{:?}",
        report.failures
    );

    let local = &result.local;
    assert_eq!(local.schema, 1);
    assert_eq!(local.game_dir, env_game.to_string_lossy());
    assert_eq!(local.game_dir_source, "ISS_GAME_DIR");
    assert_eq!(local.saves_dir, sandbox.saves_dir.to_string_lossy());
    assert_eq!(local.game_build, BUILD_MARKER);
    assert_eq!(local.game_build_source, "marker");
    assert_eq!(local.steam_buildid, "");

    // Doctor writes only its output files; inputs are untouched.
    assert_eq!(snapshot(&env_game), game_before, "game files changed");
    assert_eq!(
        snapshot(&sandbox.saves_dir),
        saves_before,
        "saves files changed"
    );
    assert_eq!(snapshot(&steam_root), steam_before, "steam files changed");
}

#[test]
fn iss_game_dir_precedes_cli_and_steam_discovery() {
    let sandbox = Sandbox::new();
    let env_game = make_game(&sandbox.root.join("env"), BUILD_MARKER);
    let steam_root = sandbox.root.join("steam");
    let steam_game = make_steam(&steam_root, "186924");
    let inventory = inventory(&[("rust", "1.100.1")]);

    // No overrides: the fake libraryfolders.vdf discovers the Steam game.
    let env = sandbox.env(None, Some(&steam_root));
    let args = sandbox.args(None);
    let result = Sandbox::run(&args, &env, &inventory, &all_tools_ok(), &matching_nmspy());
    assert_eq!(result.code, ExitCode::SUCCESS);
    assert_eq!(result.report.game.dir_source, "steam-libraryfolders");
    assert_eq!(
        result.report.game.dir.as_deref(),
        Some(steam_game.to_string_lossy().as_ref())
    );
    assert_eq!(result.report.game.build, "186924");
    assert_eq!(
        result.report.game.steam_buildid.as_deref(),
        Some(STEAM_BUILD_ID)
    );
    assert_eq!(result.local.steam_buildid, STEAM_BUILD_ID);

    // --game-dir beats Steam discovery.
    let args = sandbox.args(Some(env_game.clone()));
    let result = Sandbox::run(&args, &env, &inventory, &all_tools_ok(), &matching_nmspy());
    assert_eq!(result.report.game.dir_source, "manual");
    assert_eq!(
        result.report.game.dir.as_deref(),
        Some(env_game.to_string_lossy().as_ref())
    );
    assert_eq!(result.report.game.build, BUILD_MARKER);

    // ISS_GAME_DIR beats both.
    let env = sandbox.env(Some(&env_game), Some(&steam_root));
    let result = Sandbox::run(&args, &env, &inventory, &all_tools_ok(), &matching_nmspy());
    assert_eq!(result.report.game.dir_source, "ISS_GAME_DIR");
    assert_eq!(
        result.report.game.dir.as_deref(),
        Some(env_game.to_string_lossy().as_ref())
    );
    assert_eq!(result.report.game.build, BUILD_MARKER);
}

#[test]
fn steam_dir_is_recorded_from_an_injected_steam_tree_and_empty_when_not_found() {
    let sandbox = Sandbox::new();
    let steam_root = sandbox.root.join("steam");
    make_steam(&steam_root, "186924");
    let inventory = inventory(&[("rust", "1.100.1")]);
    let args = sandbox.args(None);

    // Discovery succeeds: the injected temp Steam path is written to local.toml.
    // No registry lookup happens because `steam_path` is supplied directly.
    let env = sandbox.env(None, Some(&steam_root));
    let result = Sandbox::run(&args, &env, &inventory, &all_tools_ok(), &matching_nmspy());
    assert_eq!(result.code, ExitCode::SUCCESS);
    assert_eq!(result.local.steam_dir, steam_root.to_string_lossy());
    let local: toml::Value = toml::from_str(&result.toml_text).expect("TOML parses");
    assert_eq!(
        local["steam_dir"].as_str(),
        Some(steam_root.to_string_lossy().as_ref())
    );

    // Discovery fails: the recorded value is empty rather than a real path.
    let env = sandbox.env(None, None);
    let result = Sandbox::run(&args, &env, &inventory, &all_tools_ok(), &matching_nmspy());
    assert_eq!(result.code, ExitCode::SUCCESS);
    assert_eq!(result.local.steam_dir, "");
    let local: toml::Value = toml::from_str(&result.toml_text).expect("TOML parses");
    assert_eq!(local["steam_dir"].as_str(), Some(""));
}

#[test]
fn missing_or_old_required_tool_exits_one() {
    let sandbox = Sandbox::new();
    let game = make_game(&sandbox.root.join("env"), BUILD_MARKER);
    let env = sandbox.env(Some(&game), None);
    let args = sandbox.args(None);
    let inventory = inventory(&[("rust", "1.100.1")]);

    for (label, detection) in [
        ("missing", ToolDetection::missing()),
        ("old", ToolDetection::found("0.0.1")),
    ] {
        let result = Sandbox::run(
            &args,
            &env,
            &inventory,
            &FixedToolProbe(detection),
            &matching_nmspy(),
        );
        assert_eq!(result.code, ExitCode::from(1), "{label} tool");
        assert_eq!(result.report.overall, CheckStatus::Fail, "{label} tool");
        assert_eq!(result.report.tools[0].status, CheckStatus::Fail, "{label}");
        assert_eq!(result.report.failures.len(), 1, "{label}: {result:?}");
        assert!(
            result.report.failures[0].contains("rust"),
            "{label}: {:?}",
            result.report.failures
        );
    }
}

#[test]
fn nmspy_mismatch_warns_and_exits_zero() {
    let sandbox = Sandbox::new();
    let game = make_game(&sandbox.root.join("env"), BUILD_MARKER);
    let env = sandbox.env(Some(&game), None);
    let args = sandbox.args(None);
    let inventory = inventory(&[("rust", "1.100.1")]);

    let result = Sandbox::run(
        &args,
        &env,
        &inventory,
        &all_tools_ok(),
        &nmspy_version("187080.0"),
    );

    assert_eq!(result.code, ExitCode::SUCCESS);
    assert_eq!(result.report.overall, CheckStatus::Warn);
    assert_eq!(result.report.nmspy.status, CheckStatus::Warn);
    assert_eq!(result.report.nmspy.installed.as_deref(), Some("187080.0"));
    assert!(!result.report.nmspy.matches_build);
    assert_eq!(result.report.failures, Vec::<String>::new());
    assert!(
        result
            .report
            .warnings
            .iter()
            .any(|warning| warning.contains("187080.0") && warning.contains(BUILD_MARKER)),
        "{:?}",
        result.report.warnings
    );
}

impl std::fmt::Debug for RunResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunResult")
            .field("code", &self.code)
            .field("report", &self.report)
            .field("local", &self.local)
            .finish_non_exhaustive()
    }
}

// --- Minimal PE32+ builder for a synthetic ASI loader ---------------------
//
// Test-only: a PE image with one section containing an export table. The
// doctor must identify Ultimate ASI Loader by the export name, not the file
// name, so the fixture is a real (if tiny) PE rather than marker bytes.

const SECTION_RVA: u32 = 0x1000;
const FILE_ALIGNMENT: u32 = 0x200;
const PE_OFFSET: usize = 0x40;
const DIR_EXPORT: usize = 0;

fn u16_of(value: usize) -> u16 {
    u16::try_from(value).expect("fits in u16")
}

fn u32_of(value: usize) -> u32 {
    u32::try_from(value).expect("fits in u32")
}

fn put_u16(buf: &mut [u8], at: usize, value: u16) {
    buf[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(buf: &mut [u8], at: usize, value: u64) {
    buf[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn export_pe(names: &[&str]) -> Vec<u8> {
    let n = names.len();
    let (eat, npt) = (40, 40 + 4 * n);
    let ord = npt + 4 * n;
    let mut blob = vec![0u8; ord + 2 * n];
    let rva = |offset: usize| SECTION_RVA + u32_of(offset);
    let dll_name = blob.len();
    blob.extend_from_slice(b"fixture.dll\0");
    let mut name_offsets = Vec::new();
    for name in names {
        name_offsets.push(blob.len());
        blob.extend_from_slice(name.as_bytes());
        blob.push(0);
    }
    let dir_size = u32_of(blob.len());
    let stub = blob.len();
    blob.push(0xC3);
    put_u32(&mut blob, 12, rva(dll_name));
    put_u32(&mut blob, 16, 1);
    put_u32(&mut blob, 20, u32_of(n));
    put_u32(&mut blob, 24, u32_of(n));
    put_u32(&mut blob, 28, rva(eat));
    put_u32(&mut blob, 32, rva(npt));
    put_u32(&mut blob, 36, rva(ord));
    for (index, offset) in name_offsets.iter().enumerate() {
        put_u32(&mut blob, eat + 4 * index, rva(stub));
        put_u32(&mut blob, npt + 4 * index, rva(*offset));
        put_u16(&mut blob, ord + 2 * index, u16_of(index));
    }

    let virtual_size = u32_of(blob.len());
    let raw_size = virtual_size.div_ceil(FILE_ALIGNMENT) * FILE_ALIGNMENT;
    let raw_ptr = FILE_ALIGNMENT;
    let size_of_image = SECTION_RVA + virtual_size.div_ceil(0x1000) * 0x1000;
    let mut buf = vec![0u8; (raw_ptr + raw_size) as usize];

    buf[0..2].copy_from_slice(b"MZ");
    put_u32(&mut buf, 0x3C, u32_of(PE_OFFSET));
    buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    put_u16(&mut buf, coff, 0x8664);
    put_u16(&mut buf, coff + 2, 1);
    put_u16(&mut buf, coff + 16, 240);
    put_u16(&mut buf, coff + 18, 0x2022);

    let opt = coff + 20;
    put_u16(&mut buf, opt, 0x20B);
    put_u32(&mut buf, opt + 8, raw_size);
    put_u32(&mut buf, opt + 20, SECTION_RVA);
    put_u64(&mut buf, opt + 24, 0x1_8000_0000);
    put_u32(&mut buf, opt + 32, 0x1000);
    put_u32(&mut buf, opt + 36, FILE_ALIGNMENT);
    put_u16(&mut buf, opt + 40, 6);
    put_u16(&mut buf, opt + 48, 6);
    put_u32(&mut buf, opt + 56, size_of_image);
    put_u32(&mut buf, opt + 60, FILE_ALIGNMENT);
    put_u16(&mut buf, opt + 68, 2);
    put_u16(&mut buf, opt + 70, 0x0160);
    put_u64(&mut buf, opt + 72, 0x10_0000);
    put_u64(&mut buf, opt + 80, 0x1000);
    put_u64(&mut buf, opt + 88, 0x10_0000);
    put_u64(&mut buf, opt + 96, 0x1000);
    put_u32(&mut buf, opt + 108, 16);
    put_u32(&mut buf, opt + 112 + 8 * DIR_EXPORT, SECTION_RVA);
    put_u32(&mut buf, opt + 116 + 8 * DIR_EXPORT, dir_size);

    let section = opt + 240;
    buf[section..section + 8].copy_from_slice(b".edata\0\0");
    put_u32(&mut buf, section + 8, virtual_size);
    put_u32(&mut buf, section + 12, SECTION_RVA);
    put_u32(&mut buf, section + 16, raw_size);
    put_u32(&mut buf, section + 20, raw_ptr);
    put_u32(&mut buf, section + 36, 0x4000_0040);

    let start = raw_ptr as usize;
    buf[start..start + blob.len()].copy_from_slice(&blob);
    buf
}
