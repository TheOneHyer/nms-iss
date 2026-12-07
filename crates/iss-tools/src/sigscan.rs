//! `iss-tools sigscan`: resolve signature catalogs against an `NMS.exe`.
//!
//! The executable is opened read-only with [`File::open`] and read into memory
//! once. Its bytes are scanned only in executable sections; matches are mapped
//! to RVAs through [`ImageView`], resolved with the catalog rule, and checked
//! for overlap with the NMS.rs ownership catalog. The command never opens a
//! write handle on the executable or any game path.
//!
//! Exit codes: 0 = the scan completed, including ambiguous, missing,
//! invalid-target, unresolved-site, and overlap findings; 1 = the executable
//! could not be read or is not a 64-bit PE, a catalog is invalid, or the report
//! could not be written.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use iss_logic::catalogs::{
    CatalogError, OwnershipCatalog, OwnershipEntry, OwnershipKind, Rule, SignatureCatalog,
    SignatureEntry, parse_ownership_catalog, parse_signature_catalog,
};
use iss_logic::overlap::{self, ResolvedRange};
use iss_logic::pe_image::{ImageView, Resolution, resolve};
use iss_logic::signature::{MatchStatus, Pattern, classify, find_all};
use serde::{Deserialize, Serialize};

use crate::cli::{SigscanArgs, SigscanFormat};
use crate::doctor::report::utc_now;

const EXIT_FAILURE: u8 = 1;
const REPORT_SCHEMA: u32 = 1;
const LOCAL_CONFIG_PATH: &str = ".iss/local.toml";
const HOOK_RANGE_LEN: u64 = 16;
const UNRESOLVED_NOTE: &str = "overlap check does not cover this site";

/// The parts of `.iss/local.toml` that `sigscan` reads.
#[derive(Debug, Deserialize)]
struct LocalConfig {
    #[serde(default)]
    game_dir: Option<String>,
    #[serde(default)]
    game_build: Option<String>,
}

#[derive(Debug)]
struct LocatedExe {
    path: PathBuf,
    game_build: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum ScanStatus {
    Unique,
    Ambiguous,
    Missing,
    InvalidTarget,
    UnresolvedSite,
}

impl ScanStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Unique => "unique",
            Self::Ambiguous => "ambiguous",
            Self::Missing => "missing",
            Self::InvalidTarget => "invalid-target",
            Self::UnresolvedSite => "unresolved-site",
        }
    }
}

#[derive(Debug)]
struct SignatureScan {
    status: ScanStatus,
    count: usize,
    match_rva: Option<u64>,
    target_rva: Option<u64>,
    range: Option<Range<u64>>,
}

#[derive(Debug)]
struct OwnershipScan {
    status: ScanStatus,
    range: Option<Range<u64>>,
}

/// One entry of the report's `signatures` array.
#[derive(Debug, Serialize)]
struct SignatureReport {
    id: String,
    status: ScanStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    match_rva: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_rva: Option<String>,
    count: usize,
}

/// One entry of the report's `ownership` array.
#[derive(Debug, Serialize)]
struct OwnershipReport {
    owner: String,
    name: String,
    status: ScanStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<[String; 2]>,
}

/// One entry of the report's `overlaps` array.
#[derive(Debug, Serialize)]
struct OverlapReport {
    signature: String,
    owner: String,
    name: String,
    reason: String,
}

/// One entry of the report's `unresolved_sites` array.
#[derive(Debug, Serialize)]
struct UnresolvedSite {
    owner: String,
    name: String,
    note: String,
}

/// The `.iss/sigscan.json` document.
#[derive(Debug, Serialize)]
struct ScanReport {
    schema: u32,
    generated_at: String,
    game_build: String,
    exe: String,
    exe_sha256: String,
    signatures: Vec<SignatureReport>,
    ownership: Vec<OwnershipReport>,
    overlaps: Vec<OverlapReport>,
    unresolved_sites: Vec<UnresolvedSite>,
    errors: Vec<String>,
}

/// Runs the scan and writes the report; returns the process exit code.
pub fn run(args: &SigscanArgs) -> ExitCode {
    let local = match read_local_config(Path::new(LOCAL_CONFIG_PATH)) {
        Ok(local) => local,
        Err(message) => {
            eprintln!("sigscan: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let located = match locate_exe(args.exe.as_deref(), local.as_ref()) {
        Ok(located) => located,
        Err(message) => {
            eprintln!("sigscan: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let signatures = match load_catalog(&args.signatures, parse_signature_catalog) {
        Ok(catalog) => catalog,
        Err(message) => {
            eprintln!("sigscan: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let ownership = match load_catalog(&args.ownership, parse_ownership_catalog) {
        Ok(catalog) => catalog,
        Err(message) => {
            eprintln!("sigscan: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let data = match read_exe(&located.path) {
        Ok(data) => data,
        Err(message) => {
            eprintln!("sigscan: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let image = match ImageView::parse(&data) {
        Ok(image) => image,
        Err(error) => {
            eprintln!("sigscan: {}: {error}", located.path.display());
            return ExitCode::from(EXIT_FAILURE);
        }
    };

    let report = build_report(&located, &data, &image, &signatures, &ownership);
    let json = match serde_json::to_string_pretty(&report) {
        Ok(json) => json,
        Err(error) => {
            eprintln!("sigscan: cannot serialize report: {error}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    if let Err(message) = write_report(&args.out, &json) {
        eprintln!("sigscan: {message}");
        return ExitCode::from(EXIT_FAILURE);
    }

    match args.format {
        SigscanFormat::Text => print!("{}", render_text(&report)),
        SigscanFormat::Json => println!("{json}"),
    }
    ExitCode::SUCCESS
}

/// Reads `Local_Config` when present; a missing file is normal for `--exe`.
fn read_local_config(path: &Path) -> Result<Option<LocalConfig>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    toml::from_str(&text)
        .map(Some)
        .map_err(|error| format!("cannot parse {}: {error}", path.display()))
}

/// Uses `--exe` when given, otherwise `game_dir` + `Binaries\NMS.exe`.
fn locate_exe(explicit: Option<&Path>, local: Option<&LocalConfig>) -> Result<LocatedExe, String> {
    let game_build = local
        .and_then(|config| config.game_build.as_deref())
        .filter(|build| !build.is_empty() && *build != "Unknown")
        .unwrap_or("Unknown")
        .to_owned();

    if let Some(path) = explicit {
        return Ok(LocatedExe {
            path: path.to_path_buf(),
            game_build,
        });
    }

    let game_dir = local
        .and_then(|config| config.game_dir.as_deref())
        .filter(|dir| !dir.is_empty())
        .ok_or_else(|| {
            format!(
                "cannot locate NMS.exe: pass --exe or provide {LOCAL_CONFIG_PATH} with game_dir"
            )
        })?;
    Ok(LocatedExe {
        path: Path::new(game_dir).join("Binaries").join("NMS.exe"),
        game_build,
    })
}

/// Parses one catalog; errors name the file and the offending entry id.
fn load_catalog<T>(
    path: &Path,
    parse: fn(&str) -> Result<T, Vec<CatalogError>>,
) -> Result<T, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse(&text).map_err(|errors| {
        let mut message = format!("invalid catalog {}:", path.display());
        for error in &errors {
            message.push_str("\n  ");
            message.push_str(&error.to_string());
        }
        message
    })
}

/// Opens the executable with a read-only handle and reads it once.
fn read_exe(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(data)
}

fn build_report(
    located: &LocatedExe,
    data: &[u8],
    image: &ImageView<'_>,
    signatures: &SignatureCatalog,
    ownership: &OwnershipCatalog,
) -> ScanReport {
    let mut signature_reports = Vec::with_capacity(signatures.entries.len());
    let mut candidate_ranges = Vec::with_capacity(signatures.entries.len());
    for entry in &signatures.entries {
        let scan = scan_signature(entry, data, image);
        signature_reports.push(SignatureReport {
            id: entry.id.clone(),
            status: scan.status,
            match_rva: scan.match_rva.map(format_rva),
            target_rva: scan.target_rva.map(format_rva),
            count: scan.count,
        });
        candidate_ranges.push(ResolvedRange {
            id: entry.id.clone(),
            function: entry.function.clone(),
            range: scan.range,
        });
    }

    let mut ownership_reports = Vec::with_capacity(ownership.entries.len());
    let mut owned_ranges = Vec::with_capacity(ownership.entries.len());
    let mut unresolved_sites = Vec::new();
    for entry in &ownership.entries {
        if entry.pattern.trim().is_empty() {
            ownership_reports.push(OwnershipReport {
                owner: entry.owner.clone(),
                name: entry.name.clone(),
                status: ScanStatus::UnresolvedSite,
                range: None,
            });
            unresolved_sites.push(UnresolvedSite {
                owner: entry.owner.clone(),
                name: entry.name.clone(),
                note: UNRESOLVED_NOTE.to_owned(),
            });
            owned_ranges.push(ResolvedRange {
                id: entry.id(),
                function: entry.function.clone(),
                range: None,
            });
            continue;
        }

        let scan = scan_ownership(entry, data, image);
        ownership_reports.push(OwnershipReport {
            owner: entry.owner.clone(),
            name: entry.name.clone(),
            status: scan.status,
            range: scan.range.as_ref().map(format_range),
        });
        owned_ranges.push(ResolvedRange {
            id: entry.id(),
            function: entry.function.clone(),
            range: scan.range,
        });
    }

    let overlaps = overlap::find_overlaps(&candidate_ranges, &owned_ranges)
        .into_iter()
        .map(|found| {
            let (owner, name) = ownership
                .entries
                .iter()
                .find(|entry| entry.id() == found.owned)
                .map_or_else(
                    || (String::new(), found.owned.clone()),
                    |entry| (entry.owner.clone(), entry.name.clone()),
                );
            OverlapReport {
                signature: found.candidate,
                owner,
                name,
                reason: found.reason.as_str().to_owned(),
            }
        })
        .collect();

    ScanReport {
        schema: REPORT_SCHEMA,
        generated_at: utc_now(),
        game_build: located.game_build.clone(),
        exe: located.path.to_string_lossy().into_owned(),
        exe_sha256: sha256_hex(data),
        signatures: signature_reports,
        ownership: ownership_reports,
        overlaps,
        unresolved_sites,
        errors: Vec::new(),
    }
}

/// Searches executable sections and resolves one signature entry.
fn scan_signature(entry: &SignatureEntry, data: &[u8], image: &ImageView<'_>) -> SignatureScan {
    // The catalog parser already validated this pattern.
    let pattern = Pattern::parse(&entry.pattern).expect("validated signature pattern");
    let matches = find_rvas(&pattern, data, image);
    match classify(matches.len()) {
        MatchStatus::Missing => SignatureScan {
            status: ScanStatus::Missing,
            count: 0,
            match_rva: None,
            target_rva: None,
            range: None,
        },
        MatchStatus::Ambiguous(count) => SignatureScan {
            status: ScanStatus::Ambiguous,
            count,
            match_rva: None,
            target_rva: None,
            range: None,
        },
        MatchStatus::Unique => {
            let match_rva = matches[0];
            match resolve(entry.rule, match_rva, image) {
                Resolution::Resolved(target) => SignatureScan {
                    status: ScanStatus::Unique,
                    count: 1,
                    match_rva: Some(match_rva),
                    target_rva: Some(target),
                    range: range_from(target, entry.detour_len),
                },
                Resolution::InvalidTarget => SignatureScan {
                    status: ScanStatus::InvalidTarget,
                    count: 1,
                    match_rva: Some(match_rva),
                    target_rva: None,
                    range: None,
                },
            }
        }
    }
}

/// Searches executable sections and builds one ownership entry's range.
fn scan_ownership(entry: &OwnershipEntry, data: &[u8], image: &ImageView<'_>) -> OwnershipScan {
    let pattern = Pattern::parse(&entry.pattern).expect("validated ownership pattern");
    let matches = find_rvas(&pattern, data, image);
    if matches.is_empty() {
        return OwnershipScan {
            status: ScanStatus::Missing,
            range: None,
        };
    }
    if matches.len() > 1 {
        return OwnershipScan {
            status: ScanStatus::Ambiguous,
            range: None,
        };
    }

    let match_rva = matches[0];
    match entry.kind {
        OwnershipKind::Hook => match resolve(entry.rule, match_rva, image) {
            Resolution::Resolved(target) => OwnershipScan {
                status: ScanStatus::Unique,
                range: range_from(target, HOOK_RANGE_LEN),
            },
            Resolution::InvalidTarget => OwnershipScan {
                status: ScanStatus::InvalidTarget,
                range: None,
            },
        },
        OwnershipKind::Patch => {
            let at = match entry.rule {
                Rule::Direct { offset } => offset,
                Rule::Rip { operand, .. } => operand,
            };
            let range = match_rva
                .checked_add(at)
                .filter(|start| image.contains_rva(*start))
                .and_then(|start| range_from(start, entry.len))
                .filter(|range| range.end <= image.size_of_image());
            let status = if range.is_some() {
                ScanStatus::Unique
            } else {
                ScanStatus::InvalidTarget
            };
            OwnershipScan { status, range }
        }
    }
}

/// Returns the RVA of every match inside executable sections, in RVA order.
fn find_rvas(pattern: &Pattern, data: &[u8], image: &ImageView<'_>) -> Vec<u64> {
    let mut rvas = Vec::new();
    for section in image.executable_sections() {
        let Ok(start) = usize::try_from(section.file_range.start) else {
            continue;
        };
        let Ok(end) = usize::try_from(section.file_range.end) else {
            continue;
        };
        let Some(section_bytes) = data.get(start..end) else {
            continue;
        };
        for local_offset in find_all(pattern, section_bytes) {
            let Ok(local_offset) = u64::try_from(local_offset) else {
                continue;
            };
            let file_offset = section.file_range.start.saturating_add(local_offset);
            if let Some(rva) = image.rva_of(file_offset) {
                rvas.push(rva);
            }
        }
    }
    rvas.sort_unstable();
    rvas
}

fn range_from(start: u64, len: u64) -> Option<Range<u64>> {
    let end = start.checked_add(len)?;
    Some(start..end)
}

fn format_rva(rva: u64) -> String {
    format!("{rva:#x}")
}

fn format_range(range: &Range<u64>) -> [String; 2] {
    [format_rva(range.start), format_rva(range.end)]
}

fn render_text(report: &ScanReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "ISS signature scan");
    let _ = writeln!(out, "generated: {}", report.generated_at);
    let _ = writeln!(out, "game build: {}", report.game_build);
    let _ = writeln!(out, "exe: {}", report.exe);
    let _ = writeln!(out, "sha256: {}", report.exe_sha256);
    let _ = writeln!(out);

    let _ = writeln!(out, "signatures ({}):", report.signatures.len());
    for entry in &report.signatures {
        let _ = write!(out, "  {:<14} {}", entry.status.as_str(), entry.id);
        if let Some(match_rva) = &entry.match_rva {
            let _ = write!(out, " match={match_rva}");
        }
        if let Some(target_rva) = &entry.target_rva {
            let _ = write!(out, " target={target_rva}");
        }
        if entry.status == ScanStatus::Ambiguous {
            let _ = write!(out, " count={}", entry.count);
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "ownership ({}):", report.ownership.len());
    for entry in &report.ownership {
        let _ = write!(
            out,
            "  {:<14} {}/{}",
            entry.status.as_str(),
            entry.owner,
            entry.name
        );
        if let Some([start, end]) = &entry.range {
            let _ = write!(out, " [{start}..{end}]");
        }
        let _ = writeln!(out);
    }

    if !report.overlaps.is_empty() {
        let _ = writeln!(out, "overlaps ({}):", report.overlaps.len());
        for overlap in &report.overlaps {
            let _ = writeln!(
                out,
                "  {} {}/{} ({})",
                overlap.signature, overlap.owner, overlap.name, overlap.reason
            );
        }
    }
    if !report.unresolved_sites.is_empty() {
        let _ = writeln!(out, "unresolved sites ({}):", report.unresolved_sites.len());
        for site in &report.unresolved_sites {
            let _ = writeln!(out, "  {}/{}: {}", site.owner, site.name, site.note);
        }
    }
    if !report.errors.is_empty() {
        let _ = writeln!(out, "errors ({}):", report.errors.len());
        for error in &report.errors {
            let _ = writeln!(out, "  {error}");
        }
    }
    out
}

fn write_report(path: &Path, json: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    fs::write(path, format!("{json}\n"))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Lowercase hex SHA-256, implemented here to keep the workspace dependency
/// set unchanged.
fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256(data);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

const SHA256_INITIAL: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

const SHA256_K: [u32; 64] = [
    0x428A_2F98,
    0x7137_4491,
    0xB5C0_FBCF,
    0xE9B5_DBA5,
    0x3956_C25B,
    0x59F1_11F1,
    0x923F_82A4,
    0xAB1C_5ED5,
    0xD807_AA98,
    0x1283_5B01,
    0x2431_85BE,
    0x550C_7DC3,
    0x72BE_5D74,
    0x80DE_B1FE,
    0x9BDC_06A7,
    0xC19B_F174,
    0xE49B_69C1,
    0xEFBE_4786,
    0x0FC1_9DC6,
    0x240C_A1CC,
    0x2DE9_2C6F,
    0x4A74_84AA,
    0x5CB0_A9DC,
    0x76F9_88DA,
    0x983E_5152,
    0xA831_C66D,
    0xB003_27C8,
    0xBF59_7FC7,
    0xC6E0_0BF3,
    0xD5A7_9147,
    0x06CA_6351,
    0x1429_2967,
    0x27B7_0A85,
    0x2E1B_2138,
    0x4D2C_6DFC,
    0x5338_0D13,
    0x650A_7354,
    0x766A_0ABB,
    0x81C2_C92E,
    0x9272_2C85,
    0xA2BF_E8A1,
    0xA81A_664B,
    0xC24B_8B70,
    0xC76C_51A3,
    0xD192_E819,
    0xD699_0624,
    0xF40E_3585,
    0x106A_A070,
    0x19A4_C116,
    0x1E37_6C08,
    0x2748_774C,
    0x34B0_BCB5,
    0x391C_0CB3,
    0x4ED8_AA4A,
    0x5B9C_CA4F,
    0x682E_6FF3,
    0x748F_82EE,
    0x78A5_636F,
    0x84C8_7814,
    0x8CC7_0208,
    0x90BE_FFFA,
    0xA450_6CEB,
    0xBEF9_A3F7,
    0xC671_78F2,
];

fn sha256(data: &[u8]) -> [u8; 32] {
    let bit_len = u64::try_from(data.len())
        .unwrap_or(u64::MAX)
        .wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut state = SHA256_INITIAL;
    for block in padded.as_chunks::<64>().0 {
        sha256_compress(&mut state, block);
    }

    let mut digest = [0u8; 32];
    for (chunk, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

#[allow(clippy::many_single_char_names)]
fn sha256_compress(state: &mut [u32; 8], block: &[u8]) {
    let mut schedule = [0u32; 64];
    for (index, word) in schedule.iter_mut().take(16).enumerate() {
        let at = index * 4;
        *word = u32::from_be_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    }
    for index in 16..64 {
        let previous = schedule[index - 15];
        let s0 = previous.rotate_right(7) ^ previous.rotate_right(18) ^ (previous >> 3);
        let current = schedule[index - 2];
        let s1 = current.rotate_right(17) ^ current.rotate_right(19) ^ (current >> 10);
        schedule[index] = schedule[index - 16]
            .wrapping_add(s0)
            .wrapping_add(schedule[index - 7])
            .wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for index in 0..64 {
        let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choose = (e & f) ^ (!e & g);
        let temp1 = h
            .wrapping_add(sum1)
            .wrapping_add(choose)
            .wrapping_add(SHA256_K[index])
            .wrapping_add(schedule[index]);
        let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = sum0.wrapping_add(majority);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    for (word, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *word = word.wrapping_add(value);
    }
}

#[cfg(test)]
mod tests {
    use super::sha256_hex;

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
