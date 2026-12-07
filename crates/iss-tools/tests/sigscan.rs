//! Integration tests for `iss-tools sigscan`.
//!
//! Every fixture is a generated 64-bit PE image written under a `tempfile`
//! directory; the tests never open the `Installed_Binary`, the saves, or the
//! save-backup folder. Each test runs the real binary with the temp directory
//! as its working directory, so no repository `.iss/local.toml` can redirect
//! the scan at the game installation.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

const PE_OFFSET: usize = 0x40;
const FILE_ALIGNMENT: usize = 0x200;
const SECTION_ALIGNMENT: usize = 0x1000;
const TEXT_RVA: u32 = 0x1000;
const DATA_RVA: u32 = 0x2000;
const SIZE_OF_IMAGE: u32 = 0x3000;
const IMAGE_BASE: u64 = 0x1_8000_0000;
const TEXT_CHARACTERISTICS: u32 = 0x6000_0020; // code | execute | read
const DATA_CHARACTERISTICS: u32 = 0xC000_0040; // initialized data | read | write

const PROTECTED_MARKERS: [&str; 3] = ["no man's sky", "hellogames", "nms-save-backups"];

fn align_up_to(value: usize, alignment: usize) -> usize {
    value.div_ceil(alignment) * alignment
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

fn put_bytes(buf: &mut [u8], at: usize, bytes: &[u8]) {
    buf[at..at + bytes.len()].copy_from_slice(bytes);
}

/// A synthetic PE32+ image with one executable `.text` and one non-executable
/// `.data` section. Section RVAs are fixed so tests can assert exact RVAs.
fn build_pe64(text: &[u8], data: &[u8]) -> Vec<u8> {
    let text_raw = align_up_to(text.len().max(1), FILE_ALIGNMENT);
    let data_raw = align_up_to(data.len().max(1), FILE_ALIGNMENT);
    let text_ptr = FILE_ALIGNMENT;
    let data_ptr = text_ptr + text_raw;
    let mut buf = vec![0u8; data_ptr + data_raw];

    buf[0..2].copy_from_slice(b"MZ");
    put_u32(&mut buf, 0x3C, u32_of(PE_OFFSET));
    buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    put_u16(&mut buf, coff, 0x8664);
    put_u16(&mut buf, coff + 2, 2);
    put_u16(&mut buf, coff + 16, 240);
    put_u16(&mut buf, coff + 18, 0x2022);

    let opt = coff + 20;
    put_u16(&mut buf, opt, 0x20B);
    put_u32(&mut buf, opt + 8, u32_of(text_raw + data_raw));
    put_u32(&mut buf, opt + 20, TEXT_RVA);
    put_u64(&mut buf, opt + 24, IMAGE_BASE);
    put_u32(&mut buf, opt + 32, u32_of(SECTION_ALIGNMENT));
    put_u32(&mut buf, opt + 36, u32_of(FILE_ALIGNMENT));
    put_u16(&mut buf, opt + 40, 6);
    put_u16(&mut buf, opt + 48, 6);
    put_u32(&mut buf, opt + 56, SIZE_OF_IMAGE);
    put_u32(&mut buf, opt + 60, u32_of(FILE_ALIGNMENT));
    put_u16(&mut buf, opt + 68, 2);
    put_u16(&mut buf, opt + 70, 0x0160);
    put_u64(&mut buf, opt + 72, 0x10_0000);
    put_u64(&mut buf, opt + 80, 0x1000);
    put_u64(&mut buf, opt + 88, 0x10_0000);
    put_u64(&mut buf, opt + 96, 0x1000);
    put_u32(&mut buf, opt + 108, 16);

    let sections = [
        (
            *b".text\0\0\0",
            text,
            TEXT_RVA,
            TEXT_CHARACTERISTICS,
            text_ptr,
            text_raw,
        ),
        (
            *b".data\0\0\0",
            data,
            DATA_RVA,
            DATA_CHARACTERISTICS,
            data_ptr,
            data_raw,
        ),
    ];
    for (index, (name, body, rva, characteristics, raw_ptr, raw_size)) in
        sections.iter().enumerate()
    {
        let sh = opt + 240 + 40 * index;
        buf[sh..sh + 8].copy_from_slice(name);
        put_u32(&mut buf, sh + 8, u32_of(body.len()));
        put_u32(&mut buf, sh + 12, *rva);
        put_u32(&mut buf, sh + 16, u32_of(*raw_size));
        put_u32(&mut buf, sh + 20, u32_of(*raw_ptr));
        put_u32(&mut buf, sh + 36, *characteristics);
        put_bytes(&mut buf, *raw_ptr, body);
    }
    buf
}

/// A minimal PE32 (32-bit) image, used to verify the PE32+ requirement.
fn build_pe32(body: &[u8]) -> Vec<u8> {
    let virtual_size = u32_of(body.len());
    let raw_size = align_up_to(body.len(), FILE_ALIGNMENT);
    let raw_ptr = FILE_ALIGNMENT;
    let size_of_image = u32_of(align_up_to(
        TEXT_RVA as usize + body.len(),
        SECTION_ALIGNMENT,
    ));
    let mut buf = vec![0u8; raw_ptr + raw_size];

    buf[0..2].copy_from_slice(b"MZ");
    put_u32(&mut buf, 0x3C, u32_of(PE_OFFSET));
    buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    put_u16(&mut buf, coff, 0x14C);
    put_u16(&mut buf, coff + 2, 1);
    put_u16(&mut buf, coff + 16, 224);
    put_u16(&mut buf, coff + 18, 0x2102);

    let opt = coff + 20;
    put_u16(&mut buf, opt, 0x10B);
    put_u32(&mut buf, opt + 8, u32_of(raw_size));
    put_u32(&mut buf, opt + 20, TEXT_RVA);
    put_u32(&mut buf, opt + 28, 0x40_0000);
    put_u32(&mut buf, opt + 32, u32_of(SECTION_ALIGNMENT));
    put_u32(&mut buf, opt + 36, u32_of(FILE_ALIGNMENT));
    put_u16(&mut buf, opt + 40, 6);
    put_u16(&mut buf, opt + 48, 6);
    put_u32(&mut buf, opt + 56, size_of_image);
    put_u32(&mut buf, opt + 60, u32_of(FILE_ALIGNMENT));
    put_u16(&mut buf, opt + 68, 2);
    put_u16(&mut buf, opt + 70, 0x0140);
    put_u32(&mut buf, opt + 72, 0x10_0000);
    put_u32(&mut buf, opt + 76, 0x1000);
    put_u32(&mut buf, opt + 80, 0x10_0000);
    put_u32(&mut buf, opt + 84, 0x1000);
    put_u32(&mut buf, opt + 92, 16);

    let sh = opt + 224;
    buf[sh..sh + 8].copy_from_slice(b".text\0\0\0");
    put_u32(&mut buf, sh + 8, virtual_size);
    put_u32(&mut buf, sh + 12, TEXT_RVA);
    put_u32(&mut buf, sh + 16, u32_of(raw_size));
    put_u32(&mut buf, sh + 20, u32_of(raw_ptr));
    put_u32(&mut buf, sh + 36, 0x4000_0040);
    put_bytes(&mut buf, raw_ptr, body);
    buf
}

fn garbage() -> Vec<u8> {
    (0u32..4096)
        .map(|i| u8::try_from(i.wrapping_mul(2_654_435_761) >> 24).unwrap_or(0))
        .collect()
}

/// Returns true when a path names a protected game/save location.
fn is_protected_location(path: &Path) -> bool {
    let lowered = path.to_string_lossy().to_lowercase();
    PROTECTED_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

/// Every path a test hands to `sigscan` must live in its temp directory and
/// must not point at the `Installed_Binary`, saves, or save backups.
fn assert_sandboxed(root: &Path, path: &Path) {
    assert!(
        path.starts_with(root),
        "test path {} escapes temp root {}",
        path.display(),
        root.display()
    );
    assert!(
        !is_protected_location(path),
        "test path {} points at a protected game/save location",
        path.display()
    );
}

struct Sandbox {
    tmp: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            tmp: tempfile::tempdir().expect("tempdir"),
        }
    }

    fn root(&self) -> &Path {
        self.tmp.path()
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root().join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture directory");
        }
        fs::write(&path, bytes).expect("write fixture");
        path
    }
}

fn signature_entry(id: &str, function: &str, pattern: &str, rule: &str) -> String {
    format!(
        "[[entry]]\nid = \"{id}\"\nfunction = \"{function}\"\npattern = \"{pattern}\"\nrule = {{ {rule} }}\ndetour_len = 16\n\n"
    )
}

fn ownership_entry(
    owner: &str,
    name: &str,
    function: &str,
    kind: &str,
    pattern: &str,
    rule: &str,
    len: u64,
) -> String {
    format!(
        "[[entry]]\nowner = \"{owner}\"\nname = \"{name}\"\nfunction = \"{function}\"\nkind = \"{kind}\"\npattern = \"{pattern}\"\nrule = {{ {rule} }}\nlen = {len}\n\n"
    )
}

fn write_signatures(sandbox: &Sandbox, entries: &str) -> PathBuf {
    sandbox.write(
        "signatures.toml",
        format!("schema = 1\n\n{entries}").as_bytes(),
    )
}

fn write_ownership(sandbox: &Sandbox, entries: &str) -> PathBuf {
    sandbox.write(
        "nmsrs-ownership.toml",
        format!("schema = 1\nnmsrs_commit = \"test\"\n\n{entries}").as_bytes(),
    )
}

fn run_with_exe(
    sandbox: &Sandbox,
    exe: &Path,
    signatures: &Path,
    ownership: &Path,
    out: &Path,
) -> Output {
    for path in [exe, signatures, ownership, out] {
        assert_sandboxed(sandbox.root(), path);
    }
    Command::new(env!("CARGO_BIN_EXE_iss-tools"))
        .current_dir(sandbox.root())
        .arg("sigscan")
        .arg("--exe")
        .arg(exe)
        .arg("--signatures")
        .arg(signatures)
        .arg("--ownership")
        .arg(ownership)
        .arg("--out")
        .arg(out)
        .output()
        .expect("run iss-tools sigscan")
}

fn run_with_local_config(
    sandbox: &Sandbox,
    signatures: &Path,
    ownership: &Path,
    out: &Path,
) -> Output {
    for path in [signatures, ownership, out] {
        assert_sandboxed(sandbox.root(), path);
    }
    Command::new(env!("CARGO_BIN_EXE_iss-tools"))
        .current_dir(sandbox.root())
        .arg("sigscan")
        .arg("--signatures")
        .arg(signatures)
        .arg("--ownership")
        .arg(ownership)
        .arg("--out")
        .arg(out)
        .output()
        .expect("run iss-tools sigscan")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn read_report(out: &Path) -> Value {
    let text = fs::read_to_string(out).expect("scan report written");
    serde_json::from_str(&text).expect("valid scan report JSON")
}

fn entry_by_id<'a>(entries: &'a [Value], id: &str) -> &'a Value {
    entries
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("report has no entry {id}"))
}

#[test]
fn test_paths_never_point_at_the_installed_binary_or_saves() {
    let sandbox = Sandbox::new();
    let exe = sandbox.write("fixture.exe", b"fixture");
    let signatures = write_signatures(&sandbox, "");
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");
    for path in [&exe, &signatures, &ownership, &out] {
        assert_sandboxed(sandbox.root(), path);
    }

    // The guard itself must reject the real install, saves, and backup roots.
    for protected in [
        Path::new(r"D:\Steam\steamapps\common\No Man's Sky\Binaries\NMS.exe"),
        Path::new(r"C:\Users\tester\AppData\Roaming\HelloGames\NMS\st_123\save.hg"),
        Path::new(r"C:\Users\tester\NMS-Save-Backups\NMS-20261206"),
    ] {
        assert!(
            is_protected_location(protected),
            "guard must reject {}",
            protected.display()
        );
    }
}

fn planted_fixture(sandbox: &Sandbox) -> PathBuf {
    let mut text = vec![0x90u8; 0x400];
    let mut data = vec![0u8; 0x100];
    put_bytes(&mut text, 0x20, &[0x48, 0x8B, 0x05, 0xDE, 0xAD, 0xBE, 0xEF]);
    put_bytes(
        &mut text,
        0x40,
        &[0x4C, 0x8D, 0x05, 0x11, 0x22, 0x33, 0x44, 0x55],
    );
    put_bytes(
        &mut text,
        0x100,
        &[0x4C, 0x8D, 0x05, 0x11, 0x22, 0x33, 0x44, 0x55],
    );
    put_bytes(&mut text, 0x60, &[0xE8, 0xCA, 0xFE, 0xBA, 0xBE, 0x00, 0x11]);
    put_bytes(
        &mut data,
        0x10,
        &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
    );
    sandbox.write("fixture.exe", &build_pe64(&text, &data))
}

#[test]
fn completed_scan_reports_unique_ambiguous_and_missing() {
    let sandbox = Sandbox::new();
    let exe = planted_fixture(&sandbox);
    let direct = "kind = \"direct\", offset = 0";
    let entries = format!(
        "{}{}{}{}",
        signature_entry(
            "sig.unique",
            "Unique::Function",
            "48 8B 05 DE AD BE EF",
            direct
        ),
        signature_entry(
            "sig.ambiguous",
            "Ambiguous::Function",
            "4C 8D 05 11 22 33 44 55",
            direct
        ),
        signature_entry(
            "sig.missing",
            "Missing::Function",
            "0F 0B 55 AA 5A A5 5A",
            direct
        ),
        signature_entry(
            "sig.data_only",
            "Data::Function",
            "11 22 33 44 55 66 77 88",
            direct
        ),
    );
    let signatures = write_signatures(&sandbox, &entries);
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let report = read_report(&out);
    assert_eq!(report["schema"], 1);
    assert_eq!(report["game_build"], "Unknown");
    assert_eq!(report["exe"], exe.to_string_lossy().as_ref());
    assert_eq!(report["errors"], json!([]));
    assert_eq!(report["overlaps"], json!([]));
    assert_eq!(report["unresolved_sites"], json!([]));
    assert_ne!(report["generated_at"].as_str().expect("generated_at"), "");
    let digest = report["exe_sha256"].as_str().expect("sha256");
    assert_eq!(digest.len(), 64);
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "sha256 must be lowercase hex: {digest}"
    );

    let signatures = report["signatures"].as_array().expect("signatures");
    assert_eq!(signatures.len(), 4);

    let unique = entry_by_id(signatures, "sig.unique");
    assert_eq!(unique["status"], "unique");
    assert_eq!(unique["count"], 1);
    assert_eq!(unique["match_rva"], "0x1020");
    assert_eq!(unique["target_rva"], "0x1020");

    let ambiguous = entry_by_id(signatures, "sig.ambiguous");
    assert_eq!(ambiguous["status"], "ambiguous");
    assert_eq!(ambiguous["count"], 2);
    assert!(ambiguous.get("match_rva").is_none());
    assert!(ambiguous.get("target_rva").is_none());

    for id in ["sig.missing", "sig.data_only"] {
        let missing = entry_by_id(signatures, id);
        assert_eq!(missing["status"], "missing", "{id}");
        assert_eq!(missing["count"], 0, "{id}");
        assert!(missing.get("match_rva").is_none(), "{id}");
        assert!(missing.get("target_rva").is_none(), "{id}");
    }

    let text_out = stdout(&output);
    assert!(text_out.contains("unique"), "stdout: {text_out}");
    assert!(text_out.contains("sig.unique"), "stdout: {text_out}");
}

#[test]
fn invalid_target_reports_match_without_target_and_exits_zero() {
    let sandbox = Sandbox::new();
    let exe = planted_fixture(&sandbox);
    let signatures = write_signatures(
        &sandbox,
        &signature_entry(
            "sig.invalid_target",
            "Invalid::Function",
            "E8 CA FE BA BE 00 11",
            "kind = \"direct\", offset = 1048576",
        ),
    );
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let report = read_report(&out);
    assert_eq!(report["errors"], json!([]));
    let invalid = &report["signatures"][0];
    assert_eq!(invalid["id"], "sig.invalid_target");
    assert_eq!(invalid["status"], "invalid-target");
    assert_eq!(invalid["count"], 1);
    assert_eq!(invalid["match_rva"], "0x1060");
    assert!(invalid.get("target_rva").is_none());
}

#[test]
fn range_overlap_names_both_entries_and_exits_zero() {
    let sandbox = Sandbox::new();
    let mut text = vec![0x90u8; 0x400];
    let pattern = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83];
    put_bytes(&mut text, 0x80, &pattern);
    let exe = sandbox.write("fixture.exe", &build_pe64(&text, &[0u8; 0x100]));

    let signatures = write_signatures(
        &sandbox,
        &signature_entry(
            "sig.range",
            "Candidate::Function",
            "48 89 5C 24 08 57 48 83",
            "kind = \"direct\", offset = 0",
        ),
    );
    let ownership = write_ownership(
        &sandbox,
        &ownership_entry(
            "TestOwner",
            "HOOK",
            "Owner::Different",
            "hook",
            "48 89 5C 24 08 57 48 83",
            "kind = \"direct\", offset = 0",
            16,
        ),
    );
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let report = read_report(&out);
    let owned = &report["ownership"][0];
    assert_eq!(owned["owner"], "TestOwner");
    assert_eq!(owned["name"], "HOOK");
    assert_eq!(owned["status"], "unique");
    assert_eq!(owned["range"], json!(["0x1080", "0x1090"]));

    assert_eq!(
        report["overlaps"],
        json!([{
            "signature": "sig.range",
            "owner": "TestOwner",
            "name": "HOOK",
            "reason": "range",
        }])
    );
}

#[test]
fn name_overlap_is_reported_even_when_the_ownership_signature_is_missing() {
    let sandbox = Sandbox::new();
    let mut text = vec![0x90u8; 0x400];
    put_bytes(
        &mut text,
        0x120,
        &[0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x08, 0x48],
    );
    let exe = sandbox.write("fixture.exe", &build_pe64(&text, &[0u8; 0x100]));

    let signatures = write_signatures(
        &sandbox,
        &signature_entry(
            "sig.name",
            "cGcInventoryStore::Add",
            "48 8B C4 48 89 58 08 48",
            "kind = \"direct\", offset = 0",
        ),
    );
    let ownership = write_ownership(
        &sandbox,
        &ownership_entry(
            "QuickTransferAll",
            "ADD",
            "cgcinventorystore::add",
            "hook",
            "DE AD BE EF 01 02 03 04 05",
            "kind = \"direct\", offset = 0",
            16,
        ),
    );
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let report = read_report(&out);
    let owned = &report["ownership"][0];
    assert_eq!(owned["status"], "missing");
    assert!(owned.get("range").is_none());

    assert_eq!(
        report["overlaps"],
        json!([{
            "signature": "sig.name",
            "owner": "QuickTransferAll",
            "name": "ADD",
            "reason": "name",
        }])
    );
}

#[test]
fn empty_ownership_pattern_is_an_unresolved_site_not_covered_by_overlap() {
    let sandbox = Sandbox::new();
    let mut text = vec![0x90u8; 0x400];
    put_bytes(&mut text, 0x20, &[0x48, 0x8B, 0x05, 0xDE, 0xAD, 0xBE, 0xEF]);
    let exe = sandbox.write("fixture.exe", &build_pe64(&text, &[0u8; 0x100]));

    let signatures = write_signatures(
        &sandbox,
        &signature_entry(
            "sig.unrelated",
            "Unrelated::Function",
            "48 8B 05 DE AD BE EF",
            "kind = \"direct\", offset = 0",
        ),
    );
    let ownership = write_ownership(
        &sandbox,
        &ownership_entry(
            "SmallerInventorySlots",
            "filter cave",
            "cGcInventoryStore::Filter",
            "patch",
            "",
            "kind = \"direct\", offset = 2",
            6,
        ),
    );
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let report = read_report(&out);
    let owned = &report["ownership"][0];
    assert_eq!(owned["owner"], "SmallerInventorySlots");
    assert_eq!(owned["name"], "filter cave");
    assert_eq!(owned["status"], "unresolved-site");
    assert!(owned.get("range").is_none());

    assert_eq!(
        report["unresolved_sites"],
        json!([{
            "owner": "SmallerInventorySlots",
            "name": "filter cave",
            "note": "overlap check does not cover this site",
        }])
    );
    assert_eq!(report["overlaps"], json!([]));
}

#[test]
fn local_config_locates_the_exe_and_supplies_the_game_build() {
    let sandbox = Sandbox::new();
    let game_dir = sandbox.root().join("game");
    let exe = game_dir.join("Binaries").join("NMS.exe");
    fs::create_dir_all(exe.parent().expect("Binaries directory")).expect("create game directory");
    fs::write(&exe, build_pe64(&[0x90; 0x400], &[0u8; 0x100])).expect("write fixture exe");

    let local = sandbox.root().join(".iss").join("local.toml");
    let escaped_game_dir = game_dir.to_string_lossy().replace('\\', "\\\\");
    fs::create_dir_all(local.parent().expect(".iss directory")).expect("create .iss directory");
    fs::write(
        &local,
        format!("schema = 1\ngame_dir = \"{escaped_game_dir}\"\ngame_build = \"187408\"\n"),
    )
    .expect("write local config");
    assert_sandboxed(sandbox.root(), &local);
    assert_sandboxed(sandbox.root(), &exe);

    let signatures = write_signatures(
        &sandbox,
        &signature_entry(
            "sig.local",
            "Local::Function",
            "48 8B 05 DE AD BE EF",
            "kind = \"direct\", offset = 0",
        ),
    );
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_local_config(&sandbox, &signatures, &ownership, &out);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let report = read_report(&out);
    assert_eq!(report["game_build"], "187408");
    assert_eq!(report["exe"], exe.to_string_lossy().as_ref());
    assert_eq!(report["signatures"][0]["status"], "missing");
}

#[test]
fn missing_exe_exits_one_names_the_path_and_writes_no_report() {
    let sandbox = Sandbox::new();
    let exe = sandbox.root().join("absent").join("missing.exe");
    let signatures = write_signatures(&sandbox, "");
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    let error = stderr(&output);

    assert_eq!(output.status.code(), Some(1), "stderr: {error}");
    assert!(
        error.contains(&exe.to_string_lossy().to_string()),
        "stderr must name {}: {error}",
        exe.display()
    );
    assert!(!out.exists(), "no report on a missing executable");
}

#[test]
fn garbage_exe_exits_one_and_writes_no_report() {
    let sandbox = Sandbox::new();
    let exe = sandbox.write("garbage.exe", &garbage());
    let signatures = write_signatures(&sandbox, "");
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    let error = stderr(&output);

    assert_eq!(output.status.code(), Some(1), "stderr: {error}");
    assert!(
        error.contains(&exe.to_string_lossy().to_string()),
        "stderr must name {}: {error}",
        exe.display()
    );
    assert!(error.contains("not a PE image"), "stderr: {error}");
    assert!(!out.exists(), "no report on a bad PE");
}

#[test]
fn pe32_exe_exits_one_and_writes_no_report() {
    let sandbox = Sandbox::new();
    let exe = sandbox.write("pe32.exe", &build_pe32(&[0x90; 0x100]));
    let signatures = write_signatures(&sandbox, "");
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    let error = stderr(&output);

    assert_eq!(output.status.code(), Some(1), "stderr: {error}");
    assert!(
        error.contains(&exe.to_string_lossy().to_string()),
        "stderr must name {}: {error}",
        exe.display()
    );
    assert!(error.contains("32-bit"), "stderr: {error}");
    assert!(!out.exists(), "no report on a 32-bit PE");
}

#[test]
fn invalid_catalog_pattern_exits_one_names_file_and_entry_and_writes_no_report() {
    let sandbox = Sandbox::new();
    let mut text = vec![0x90u8; 0x400];
    put_bytes(&mut text, 0x20, &[0x48, 0x89, 0x5C]);
    let exe = sandbox.write("fixture.exe", &build_pe64(&text, &[0u8; 0x100]));

    let signatures = write_signatures(
        &sandbox,
        &signature_entry(
            "bad.sig",
            "Bad::Function",
            "48 89 GG",
            "kind = \"direct\", offset = 0",
        ),
    );
    let ownership = write_ownership(&sandbox, "");
    let out = sandbox.root().join("sigscan.json");

    let output = run_with_exe(&sandbox, &exe, &signatures, &ownership, &out);
    let error = stderr(&output);

    assert_eq!(output.status.code(), Some(1), "stderr: {error}");
    assert!(
        error.contains(&signatures.to_string_lossy().to_string()),
        "stderr must name {}: {error}",
        signatures.display()
    );
    assert!(error.contains("bad.sig"), "stderr: {error}");
    assert!(error.contains("GG"), "stderr: {error}");
    assert!(!out.exists(), "no report on an invalid catalog");
}
