//! Pure helpers for reading PE export names and version information from byte buffers.
//!
//! Everything here works on an in-memory byte buffer, never panics, and treats
//! malformed input as "nothing found" (an empty list, `None`, or `false`).

use object::LittleEndian as LE;
use object::pe;
use object::read::pe::{
    ImageNtHeaders, PeFile, ResourceDirectory, ResourceDirectoryEntryData, ResourceDirectoryTable,
};

/// Export that identifies Ultimate ASI Loader builds.
const ULTIMATE_ASI_LOADER_EXPORT: &[u8] = b"IsUltimateASILoader";

/// Marker bytes NMS.rs embeds in its loader builds (DLL proxy and `.asi`).
const NMSRS_MARKERS: [&[u8]; 2] = [b"NMS.rs proxy marker", b"NMS.rs asi marker"];

/// `VS_FIXEDFILEINFO.dwSignature`.
const FIXED_FILE_INFO_SIGNATURE: u32 = 0xFEEF_04BD;
/// Size of `VS_FIXEDFILEINFO` in bytes.
const FIXED_FILE_INFO_SIZE: usize = 52;
/// Limit on resource-tree depth below the type level (name, language).
const MAX_RESOURCE_DEPTH: u32 = 4;

/// `FileVersion` and `ProductVersion` read from a PE `VS_VERSIONINFO` resource.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VersionInfo {
    /// `FileVersion`, for example `186923` or `1.2.3.4`.
    pub file_version: Option<String>,
    /// `ProductVersion`, for example `186923` or `1.2.3.4`.
    pub product_version: Option<String>,
}

/// Returns the names in the export table of a PE image (PE32+ or PE32) held in `buf`.
///
/// Any buffer that is not a valid PE file with a readable export table (random
/// bytes, truncated headers, a malformed export directory) yields an empty list.
/// Unnamed (ordinal-only) exports are skipped; names are decoded lossily as UTF-8.
#[must_use]
pub fn export_names(buf: &[u8]) -> Vec<String> {
    export_names_as::<pe::ImageNtHeaders64>(buf)
        .or_else(|| export_names_as::<pe::ImageNtHeaders32>(buf))
        .unwrap_or_default()
}

fn export_names_as<Pe: ImageNtHeaders>(buf: &[u8]) -> Option<Vec<String>> {
    let file = PeFile::<Pe>::parse(buf).ok()?;
    let Some(table) = file.export_table().ok()? else {
        return Some(Vec::new());
    };
    let exports = table.exports().ok()?;
    Some(
        exports
            .iter()
            .filter_map(|e| e.name)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect(),
    )
}

/// Returns `true` if `buf` is a PE image that exports `IsUltimateASILoader`.
#[must_use]
pub fn is_ultimate_asi_loader(buf: &[u8]) -> bool {
    export_names(buf)
        .iter()
        .any(|n| n.as_bytes() == ULTIMATE_ASI_LOADER_EXPORT)
}

/// Returns `true` if `buf` contains an NMS.rs loader marker
/// (`NMS.rs proxy marker` or `NMS.rs asi marker`) anywhere.
///
/// Identity is by marker bytes only, never by file name.
#[must_use]
pub fn is_nmsrs_loader(buf: &[u8]) -> bool {
    NMSRS_MARKERS
        .iter()
        .any(|m| buf.windows(m.len()).any(|w| w == *m))
}

/// Reads `FileVersion` and `ProductVersion` from the `VS_VERSIONINFO` resource
/// (`RT_VERSION`) of a PE image (PE32+ or PE32) held in `buf`.
///
/// Source choice, per field: the `StringFileInfo` string value is preferred,
/// because it is what Windows Explorer shows and what NMS.rs and Hello Games set
/// (for example `186923`). When a field has no non-empty string value, the
/// numeric `VS_FIXEDFILEINFO` value (`dwFileVersionMS/LS` or
/// `dwProductVersionMS/LS`) is used, formatted as `a.b.c.d`.
///
/// Returns `None` if `buf` is not a PE image, has no version resource, the
/// resource is malformed, or neither field yields a value.
#[must_use]
pub fn version_resource(buf: &[u8]) -> Option<VersionInfo> {
    let blob = version_blob_as::<pe::ImageNtHeaders64>(buf)
        .or_else(|| version_blob_as::<pe::ImageNtHeaders32>(buf))?;
    parse_version_info(blob)
}

/// Returns the raw bytes of the first `RT_VERSION` resource in a PE image.
fn version_blob_as<Pe: ImageNtHeaders>(buf: &[u8]) -> Option<&[u8]> {
    let file = PeFile::<Pe>::parse(buf).ok()?;
    let sections = file.section_table();
    let dir = file
        .data_directories()
        .resource_directory(buf, &sections)
        .ok()??;
    let root = dir.root().ok()?;
    let entry = root.entries.iter().find_map(|e| {
        if e.name_or_id().id() != Some(pe::RT_VERSION) {
            return None;
        }
        match e.data(dir).ok()? {
            ResourceDirectoryEntryData::Table(t) => first_data_entry(dir, &t, 1),
            ResourceDirectoryEntryData::Data(d) => Some(d),
        }
    })?;
    let rva = entry.offset_to_data.get(LE);
    let size = usize::try_from(entry.size.get(LE)).ok()?;
    sections.pe_data_at(buf, rva)?.get(..size)
}

/// Depth-first search for the first data entry below `table`.
fn first_data_entry<'data>(
    dir: ResourceDirectory<'data>,
    table: &ResourceDirectoryTable<'data>,
    depth: u32,
) -> Option<&'data pe::ImageResourceDataEntry> {
    table.entries.iter().find_map(|e| match e.data(dir).ok()? {
        ResourceDirectoryEntryData::Data(d) => Some(d),
        ResourceDirectoryEntryData::Table(t) if depth < MAX_RESOURCE_DEPTH => {
            first_data_entry(dir, &t, depth + 1)
        }
        ResourceDirectoryEntryData::Table(_) => None,
    })
}

fn read_u16(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn align4(v: usize) -> Option<usize> {
    Some(v.checked_add(3)? & !3)
}

/// One `VS_VERSIONINFO`-style block. Offsets are absolute within the blob,
/// and 32-bit alignment is relative to the blob start.
struct Block {
    key: String,
    /// `wValueLength`: bytes for binary values, UTF-16 units for text values.
    value_len: u16,
    /// `wType`: 1 = text, 0 = binary.
    text: bool,
    value_start: usize,
    end: usize,
}

impl Block {
    /// Parses the block header and key at `start`, bounded by `limit`.
    fn parse(blob: &[u8], start: usize, limit: usize) -> Option<Self> {
        let len = usize::from(read_u16(blob, start)?);
        let value_len = read_u16(blob, start.checked_add(2)?)?;
        let text = read_u16(blob, start.checked_add(4)?)? == 1;
        let end = start.checked_add(len)?;
        if len < 6 || end > limit.min(blob.len()) {
            return None;
        }
        let mut pos = start + 6;
        let mut units = Vec::new();
        loop {
            if pos.checked_add(2)? > end {
                return None;
            }
            let u = read_u16(blob, pos)?;
            pos += 2;
            if u == 0 {
                break;
            }
            units.push(u);
        }
        Some(Self {
            key: String::from_utf16_lossy(&units),
            value_len,
            text,
            value_start: align4(pos)?.min(end),
            end,
        })
    }

    /// Value bytes as declared by `wValueLength`, clamped to the block.
    fn value<'a>(&self, blob: &'a [u8]) -> &'a [u8] {
        let unit = if self.text { 2 } else { 1 };
        let declared = usize::from(self.value_len) * unit;
        let stop = self.value_start.saturating_add(declared).min(self.end);
        blob.get(self.value_start..stop).unwrap_or_default()
    }

    /// Child blocks following the value. Stops at the first malformed child.
    fn children(&self, blob: &[u8]) -> Vec<Self> {
        let mut out = Vec::new();
        let unit = if self.text { 2 } else { 1 };
        let declared = usize::from(self.value_len) * unit;
        let Some(mut pos) = align4(self.value_start.saturating_add(declared)) else {
            return out;
        };
        while pos.saturating_add(6) <= self.end {
            let Some(child) = Block::parse(blob, pos, self.end) else {
                break;
            };
            let Some(next) = align4(child.end) else {
                break;
            };
            out.push(child);
            pos = next;
        }
        out
    }

    /// Text value: UTF-16LE from the value start up to the first NUL or the
    /// block end. `wValueLength` is not trusted here because some resource
    /// compilers write it in bytes rather than characters.
    fn text_value(&self, blob: &[u8]) -> Option<String> {
        let bytes = blob.get(self.value_start..self.end)?;
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        let s = String::from_utf16_lossy(&units).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }
}

fn parse_version_info(blob: &[u8]) -> Option<VersionInfo> {
    let root = Block::parse(blob, 0, blob.len())?;
    if root.key != "VS_VERSION_INFO" {
        return None;
    }

    let (mut file_version, mut product_version) = (None, None);
    for sfi in root
        .children(blob)
        .into_iter()
        .filter(|b| b.key == "StringFileInfo")
    {
        for table in sfi.children(blob) {
            for s in table.children(blob) {
                let slot = match s.key.as_str() {
                    "FileVersion" => &mut file_version,
                    "ProductVersion" => &mut product_version,
                    _ => continue,
                };
                if slot.is_none() {
                    *slot = s.text_value(blob);
                }
            }
        }
    }

    if let Some((fixed_file, fixed_product)) = fixed_versions(root.value(blob)) {
        file_version.get_or_insert(fixed_file);
        product_version.get_or_insert(fixed_product);
    }

    (file_version.is_some() || product_version.is_some()).then_some(VersionInfo {
        file_version,
        product_version,
    })
}

/// Parses `VS_FIXEDFILEINFO` into `(file version, product version)` strings.
fn fixed_versions(value: &[u8]) -> Option<(String, String)> {
    if value.len() < FIXED_FILE_INFO_SIZE || read_u32(value, 0)? != FIXED_FILE_INFO_SIGNATURE {
        return None;
    }
    let fmt =
        |ms: u32, ls: u32| format!("{}.{}.{}.{}", ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF);
    Some((
        fmt(read_u32(value, 8)?, read_u32(value, 12)?),
        fmt(read_u32(value, 16)?, read_u32(value, 20)?),
    ))
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    //! Synthetic PE images built in memory only, shared by the `pe` and
    //! `pe_image` unit tests. Nothing here writes to disk.

    pub(crate) const SECTION_RVA: u32 = 0x1000;
    pub(crate) const SECTION_ALIGNMENT: u32 = 0x1000;
    pub(crate) const FILE_ALIGNMENT: u32 = 0x200;
    pub(crate) const PE_OFFSET: usize = 0x40;
    pub(crate) const DIR_EXPORT: usize = 0;
    pub(crate) const DIR_RESOURCE: usize = 2;
    pub(crate) const RT_RCDATA: u16 = 10;

    pub(crate) const IMAGE_SCN_CNT_CODE: u32 = 0x0000_0020;
    pub(crate) const IMAGE_SCN_CNT_INITIALIZED_DATA: u32 = 0x0000_0040;
    pub(crate) const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    pub(crate) const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
    pub(crate) const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

    pub(crate) fn put_u16(buf: &mut [u8], at: usize, v: u16) {
        buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    pub(crate) fn put_u32(buf: &mut [u8], at: usize, v: u32) {
        buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    pub(crate) fn put_u64(buf: &mut [u8], at: usize, v: u64) {
        buf[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }

    pub(crate) fn u32_of(v: usize) -> u32 {
        u32::try_from(v).expect("fits in u32")
    }

    pub(crate) fn u16_of(v: usize) -> u16 {
        u16::try_from(v).expect("fits in u16")
    }

    pub(crate) fn pad4(v: &mut Vec<u8>) {
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
    }

    pub(crate) fn align_up(value: u32, alignment: u32) -> u32 {
        value.div_ceil(alignment) * alignment
    }

    /// One section in a synthetic image.
    pub(crate) struct SectionSpec<'a> {
        pub(crate) name: [u8; 8],
        pub(crate) body: &'a [u8],
        pub(crate) rva: u32,
        pub(crate) virtual_size: u32,
        pub(crate) characteristics: u32,
    }

    impl<'a> SectionSpec<'a> {
        /// A section whose virtual size is the body length.
        pub(crate) fn new(name: [u8; 8], body: &'a [u8], rva: u32, characteristics: u32) -> Self {
            Self {
                name,
                body,
                rva,
                virtual_size: u32_of(body.len()),
                characteristics,
            }
        }
    }

    /// Builds a PE32+ image with `sections` laid out after the headers.
    ///
    /// `size_of_image` is written verbatim so tests can exercise the
    /// `SizeOfImage` boundary. Section raw data starts at `FILE_ALIGNMENT`
    /// and each section is file-aligned.
    pub(crate) fn build_pe64_image(sections: &[SectionSpec<'_>], size_of_image: u32) -> Vec<u8> {
        let mut raw_ptrs = Vec::with_capacity(sections.len());
        let mut raw_sizes = Vec::with_capacity(sections.len());
        let mut next_raw = FILE_ALIGNMENT;
        let mut total_raw = 0u32;
        for section in sections {
            let raw_size = align_up(u32_of(section.body.len()), FILE_ALIGNMENT);
            raw_ptrs.push(next_raw);
            raw_sizes.push(raw_size);
            total_raw = total_raw.saturating_add(raw_size);
            next_raw = next_raw.saturating_add(raw_size);
        }
        let mut buf = vec![0u8; next_raw as usize];

        buf[0..2].copy_from_slice(b"MZ");
        put_u32(&mut buf, 0x3C, u32_of(PE_OFFSET));
        buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
        let coff = PE_OFFSET + 4;
        put_u16(&mut buf, coff, 0x8664);
        put_u16(&mut buf, coff + 2, u16_of(sections.len()));
        put_u16(&mut buf, coff + 16, 240);
        put_u16(&mut buf, coff + 18, 0x2022);

        let opt = coff + 20;
        assert!(opt + 240 + 40 * sections.len() <= FILE_ALIGNMENT as usize);
        put_u16(&mut buf, opt, 0x20B);
        put_u32(&mut buf, opt + 8, total_raw);
        put_u32(
            &mut buf,
            opt + 20,
            sections.first().map_or(SECTION_RVA, |s| s.rva),
        );
        put_u64(&mut buf, opt + 24, 0x1_8000_0000);
        put_u32(&mut buf, opt + 32, SECTION_ALIGNMENT);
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

        for (index, section) in sections.iter().enumerate() {
            let sh = opt + 240 + 40 * index;
            buf[sh..sh + 8].copy_from_slice(&section.name);
            put_u32(&mut buf, sh + 8, section.virtual_size);
            put_u32(&mut buf, sh + 12, section.rva);
            put_u32(&mut buf, sh + 16, raw_sizes[index]);
            put_u32(&mut buf, sh + 20, raw_ptrs[index]);
            put_u32(&mut buf, sh + 36, section.characteristics);
        }

        for (index, section) in sections.iter().enumerate() {
            let start = raw_ptrs[index] as usize;
            buf[start..start + section.body.len()].copy_from_slice(section.body);
        }
        buf
    }

    /// Minimal PE32 (32-bit) image with one section, for rejection tests.
    pub(crate) fn build_pe32(section_name: [u8; 8], body: &[u8]) -> Vec<u8> {
        let virtual_size = u32_of(body.len());
        let raw_size = align_up(virtual_size, FILE_ALIGNMENT);
        let raw_ptr = FILE_ALIGNMENT;
        let size_of_image = SECTION_RVA + align_up(virtual_size, SECTION_ALIGNMENT);
        let mut buf = vec![0u8; (raw_ptr + raw_size) as usize];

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
        put_u32(&mut buf, opt + 8, raw_size);
        put_u32(&mut buf, opt + 20, SECTION_RVA);
        put_u32(&mut buf, opt + 28, 0x40_0000);
        put_u32(&mut buf, opt + 32, SECTION_ALIGNMENT);
        put_u32(&mut buf, opt + 36, FILE_ALIGNMENT);
        put_u16(&mut buf, opt + 40, 6);
        put_u16(&mut buf, opt + 48, 6);
        put_u32(&mut buf, opt + 56, size_of_image);
        put_u32(&mut buf, opt + 60, FILE_ALIGNMENT);
        put_u16(&mut buf, opt + 68, 2);
        put_u16(&mut buf, opt + 70, 0x0140);
        put_u32(&mut buf, opt + 72, 0x10_0000);
        put_u32(&mut buf, opt + 76, 0x1000);
        put_u32(&mut buf, opt + 80, 0x10_0000);
        put_u32(&mut buf, opt + 84, 0x1000);
        put_u32(&mut buf, opt + 92, 16);

        let sh = opt + 224;
        buf[sh..sh + 8].copy_from_slice(&section_name);
        put_u32(&mut buf, sh + 8, virtual_size);
        put_u32(&mut buf, sh + 12, SECTION_RVA);
        put_u32(&mut buf, sh + 16, raw_size);
        put_u32(&mut buf, sh + 20, raw_ptr);
        put_u32(&mut buf, sh + 36, 0x4000_0040);

        let start = raw_ptr as usize;
        buf[start..start + body.len()].copy_from_slice(body);
        buf
    }

    /// Minimal PE32+ DLL with one section at `SECTION_RVA` holding `body`,
    /// referenced by data directory `dir_index` with size `dir_size`.
    pub(crate) fn build_pe64(
        section_name: [u8; 8],
        body: &[u8],
        dir_index: usize,
        dir_size: u32,
    ) -> Vec<u8> {
        let section = SectionSpec::new(section_name, body, SECTION_RVA, 0x4000_0040);
        let size_of_image = SECTION_RVA + align_up(section.virtual_size, SECTION_ALIGNMENT);
        let mut buf = build_pe64_image(std::slice::from_ref(&section), size_of_image);
        let opt = PE_OFFSET + 4 + 20;
        put_u32(&mut buf, opt + 112 + 8 * dir_index, SECTION_RVA);
        put_u32(&mut buf, opt + 116 + 8 * dir_index, dir_size);
        buf
    }

    pub(crate) fn garbage() -> Vec<u8> {
        (0u32..4096)
            .map(|i| u8::try_from(i.wrapping_mul(2_654_435_761) >> 24).unwrap_or(0))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic PE32+ images are built in memory only and never written to disk.

    use super::test_fixtures::*;
    use super::*;

    /// PE32+ image whose export table holds `names` (sorted by the caller).
    fn export_pe(names: &[&str]) -> Vec<u8> {
        let n = names.len();
        let (eat, npt) = (40, 40 + 4 * n);
        let ord = npt + 4 * n;
        let mut blob = vec![0u8; ord + 2 * n];
        let rva = |off: usize| SECTION_RVA + u32_of(off);
        let dll_name = blob.len();
        blob.extend_from_slice(b"iss_unit.dll\0");
        let mut offs = Vec::new();
        for name in names {
            offs.push(blob.len());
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
        for (i, off) in offs.iter().enumerate() {
            put_u32(&mut blob, eat + 4 * i, rva(stub));
            put_u32(&mut blob, npt + 4 * i, rva(*off));
            put_u16(&mut blob, ord + 2 * i, u16_of(i));
        }
        build_pe64(*b".edata\0\0", &blob, DIR_EXPORT, dir_size)
    }

    fn utf16z(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    /// One `VS_VERSIONINFO`-style block; children start 32-bit aligned.
    fn block(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut b = vec![0u8; 6];
        b.extend(utf16z(key));
        pad4(&mut b);
        b.extend_from_slice(value);
        for c in children {
            pad4(&mut b);
            b.extend_from_slice(c);
        }
        let len = u16_of(b.len());
        put_u16(&mut b, 0, len);
        put_u16(&mut b, 2, value_len);
        put_u16(&mut b, 4, u16::from(text));
        b
    }

    fn string_block(key: &str, value: &str) -> Vec<u8> {
        let units = u16_of(value.encode_utf16().count() + 1);
        block(key, &utf16z(value), units, true, &[])
    }

    /// `VS_FIXEDFILEINFO` with the given file and product versions.
    fn fixed_info(file: [u16; 4], product: [u16; 4]) -> Vec<u8> {
        let mut v = vec![0u8; FIXED_FILE_INFO_SIZE];
        let hi = |a: u16, b: u16| (u32::from(a) << 16) | u32::from(b);
        put_u32(&mut v, 0, FIXED_FILE_INFO_SIGNATURE);
        put_u32(&mut v, 4, 0x0001_0000);
        put_u32(&mut v, 8, hi(file[0], file[1]));
        put_u32(&mut v, 12, hi(file[2], file[3]));
        put_u32(&mut v, 16, hi(product[0], product[1]));
        put_u32(&mut v, 20, hi(product[2], product[3]));
        v
    }

    fn version_blob(strings: &[(&str, &str)], fixed: Option<Vec<u8>>) -> Vec<u8> {
        let value = fixed.unwrap_or_default();
        let mut children = Vec::new();
        if !strings.is_empty() {
            let entries: Vec<Vec<u8>> = strings.iter().map(|(k, v)| string_block(k, v)).collect();
            let table = block("040904B0", &[], 0, true, &entries);
            children.push(block("StringFileInfo", &[], 0, true, &[table]));
        }
        let translation = block("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
        children.push(block("VarFileInfo", &[], 0, true, &[translation]));
        block(
            "VS_VERSION_INFO",
            &value,
            u16_of(value.len()),
            false,
            &children,
        )
    }

    /// `.rsrc` body: type `type_id` -> name 1 -> language 0x409 -> data `blob`.
    fn rsrc_pe(type_id: u16, blob: &[u8]) -> Vec<u8> {
        const DIR: u32 = 0x8000_0000;
        let mut body = vec![0u8; 0x58];
        for (table, id, target) in [
            (0x00, u32::from(type_id), 0x18 | DIR),
            (0x18, 1, 0x30 | DIR),
            (0x30, 0x409, 0x48),
        ] {
            put_u16(&mut body, table + 14, 1); // NumberOfIdEntries
            put_u32(&mut body, table + 16, id);
            put_u32(&mut body, table + 20, target);
        }
        put_u32(&mut body, 0x48, SECTION_RVA + 0x58);
        put_u32(&mut body, 0x4C, u32_of(blob.len()));
        body.extend_from_slice(blob);
        let size = u32_of(body.len());
        build_pe64(*b".rsrc\0\0\0", &body, DIR_RESOURCE, size)
    }

    #[test]
    fn export_names_reads_synthetic_exports() {
        let image = export_pe(&["Alpha", "IsUltimateASILoader", "beta"]);
        assert_eq!(
            export_names(&image),
            vec!["Alpha", "IsUltimateASILoader", "beta"]
        );
    }

    #[test]
    fn export_names_empty_for_garbage_and_no_export_table() {
        let none: Vec<String> = Vec::new();
        assert_eq!(export_names(&[]), none);
        assert_eq!(export_names(&garbage()), none);
        assert_eq!(export_names(b"MZ"), none);
        let rsrc_only = rsrc_pe(pe::RT_VERSION, &version_blob(&[("FileVersion", "1")], None));
        assert_eq!(export_names(&rsrc_only), none);
    }

    #[test]
    fn ultimate_asi_loader_detected_by_export() {
        assert!(is_ultimate_asi_loader(&export_pe(&["IsUltimateASILoader"])));
        assert!(!is_ultimate_asi_loader(&export_pe(&[
            "IsUltimateASILoaderX",
            "Other"
        ])));
        assert!(!is_ultimate_asi_loader(&export_pe(&[])));
        assert!(!is_ultimate_asi_loader(&garbage()));
        // The name as raw bytes outside an export table does not count.
        assert!(!is_ultimate_asi_loader(b"....IsUltimateASILoader...."));
    }

    #[test]
    fn nmsrs_loader_detected_by_marker() {
        let mut buf = garbage();
        assert!(!is_nmsrs_loader(&buf));
        buf.splice(1000..1000, b"NMS.rs proxy marker".iter().copied());
        assert!(is_nmsrs_loader(&buf));

        let mut asi = garbage();
        asi.extend_from_slice(b"NMS.rs asi marker");
        assert!(is_nmsrs_loader(&asi));

        assert!(!is_nmsrs_loader(&[]));
        assert!(!is_nmsrs_loader(b"NMS.rs proxy marke"));
        assert!(!is_nmsrs_loader(b"nms.rs proxy marker"));
        assert!(!is_nmsrs_loader(&export_pe(&["IsUltimateASILoader"])));
    }

    #[test]
    fn version_resource_prefers_strings() {
        let blob = version_blob(
            &[
                ("CompanyName", "Hello Games"),
                ("FileVersion", "186923"),
                ("ProductVersion", "186923 "),
            ],
            Some(fixed_info([1, 2, 3, 4], [5, 6, 7, 8])),
        );
        let got = version_resource(&rsrc_pe(pe::RT_VERSION, &blob));
        assert_eq!(
            got,
            Some(VersionInfo {
                file_version: Some("186923".into()),
                product_version: Some("186923".into()),
            })
        );
    }

    #[test]
    fn version_resource_falls_back_to_fixed_info() {
        let fixed = || Some(fixed_info([0, 5, 1, 2], [0, 5, 0, 0]));
        let got = version_resource(&rsrc_pe(pe::RT_VERSION, &version_blob(&[], fixed())));
        assert_eq!(
            got,
            Some(VersionInfo {
                file_version: Some("0.5.1.2".into()),
                product_version: Some("0.5.0.0".into()),
            })
        );

        // Per field: string FileVersion, fixed ProductVersion.
        let mixed = version_blob(&[("FileVersion", "0.5.1")], fixed());
        let got = version_resource(&rsrc_pe(pe::RT_VERSION, &mixed)).expect("version info");
        assert_eq!(got.file_version.as_deref(), Some("0.5.1"));
        assert_eq!(got.product_version.as_deref(), Some("0.5.0.0"));
    }

    #[test]
    fn version_resource_none_when_missing() {
        // No resource directory at all.
        assert_eq!(version_resource(&export_pe(&["A"])), None);
        // A resource tree without RT_VERSION.
        let blob = version_blob(&[("FileVersion", "1")], None);
        assert_eq!(version_resource(&rsrc_pe(RT_RCDATA, &blob)), None);
        // RT_VERSION with neither strings nor fixed info.
        assert_eq!(
            version_resource(&rsrc_pe(pe::RT_VERSION, &version_blob(&[], None))),
            None
        );
        // RT_VERSION whose data is not a VS_VERSIONINFO block.
        assert_eq!(
            version_resource(&rsrc_pe(pe::RT_VERSION, &garbage()[..64])),
            None
        );
    }

    #[test]
    fn version_resource_none_for_garbage() {
        assert_eq!(version_resource(&[]), None);
        assert_eq!(version_resource(&garbage()), None);
        assert_eq!(version_resource(b"MZ\0\0PE\0\0"), None);
    }

    #[test]
    fn version_resource_never_panics_on_truncation_or_corruption() {
        let blob = version_blob(
            &[("FileVersion", "186923"), ("ProductVersion", "186923")],
            Some(fixed_info([1, 0, 0, 0], [1, 0, 0, 0])),
        );
        let image = rsrc_pe(pe::RT_VERSION, &blob);
        for len in 0..image.len() {
            let _ = version_resource(&image[..len]);
        }
        // Corrupt each byte of the section body in turn.
        let body = FILE_ALIGNMENT as usize;
        for i in body..body + 0x58 + blob.len() {
            let mut bad = image.clone();
            bad[i] ^= 0xFF;
            let _ = version_resource(&bad);
        }
        // A blob whose declared lengths overrun the data.
        let mut overrun = blob.clone();
        put_u16(&mut overrun, 0, 0xFFFF);
        assert_eq!(version_resource(&rsrc_pe(pe::RT_VERSION, &overrun)), None);
    }
}
