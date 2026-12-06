// Feature: project-foundation, Property 3: PE export-name reader is robust and exact
//! **Property 3: PE export-name reader is robust and exact**
//!
//! **Validates: Requirements 20.6, 20.8**
//!
//! Every synthetic PE image is built in memory by a minimal hand-assembled PE32+
//! builder ([`build_pe64`]) and never written to disk.

use std::collections::BTreeSet;

use iss_logic::pe::export_names;
use object::{Object, ObjectSection};
use proptest::prelude::*;

const SECTION_RVA: u32 = 0x1000;
const FILE_ALIGNMENT: u32 = 0x200;
const SECTION_ALIGNMENT: u32 = 0x1000;
/// `e_lfanew`: the PE signature directly follows the 64-byte DOS header.
const PE_OFFSET: usize = 0x40;
/// DOS header + PE signature + COFF header + PE32+ optional header + one section header.
const HEADERS_END: usize = PE_OFFSET + 4 + 20 + 240 + 40;
/// DLL name stored in the export directory (deliberately not a forbidden name).
const DLL_NAME: &[u8] = b"iss_synthetic.dll\0";

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u64(buf: &mut [u8], at: usize, v: u64) {
    buf[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn align_up(v: u32, a: u32) -> u32 {
    v.div_ceil(a) * a
}

fn to_u32(v: usize) -> u32 {
    u32::try_from(v).expect("synthetic PE fits in u32")
}

/// Builds the `.edata` section body: export directory, address table, name
/// pointer table (sorted ascending), ordinal table, names, then a `ret` stub
/// outside the export data directory that every export points at.
///
/// Returns `(section bytes, export directory size)`.
fn build_edata(names: &BTreeSet<String>) -> (Vec<u8>, u32) {
    let n = names.len();
    let dir = 0usize;
    let eat = dir + 40;
    let npt = eat + 4 * n;
    let ord = npt + 4 * n;
    let strings = ord + 2 * n;

    let mut blob = vec![0u8; strings];
    let rva = |off: usize| SECTION_RVA + to_u32(off);

    let dll_name_off = blob.len();
    blob.extend_from_slice(DLL_NAME);
    // BTreeSet iterates in ascending byte order, as the name pointer table requires.
    let mut name_offs = Vec::with_capacity(n);
    for name in names {
        name_offs.push(blob.len());
        blob.extend_from_slice(name.as_bytes());
        blob.push(0);
    }
    let export_dir_size = to_u32(blob.len());
    let stub_off = blob.len();
    blob.push(0xC3); // ret

    put_u32(&mut blob, dir + 12, rva(dll_name_off)); // Name
    put_u32(&mut blob, dir + 16, 1); // Base
    put_u32(&mut blob, dir + 20, to_u32(n)); // NumberOfFunctions
    put_u32(&mut blob, dir + 24, to_u32(n)); // NumberOfNames
    put_u32(&mut blob, dir + 28, rva(eat)); // AddressOfFunctions
    put_u32(&mut blob, dir + 32, rva(npt)); // AddressOfNames
    put_u32(&mut blob, dir + 36, rva(ord)); // AddressOfNameOrdinals
    for (i, name_off) in name_offs.iter().enumerate() {
        put_u32(&mut blob, eat + 4 * i, rva(stub_off));
        put_u32(&mut blob, npt + 4 * i, rva(*name_off));
        put_u16(
            &mut blob,
            ord + 2 * i,
            u16::try_from(i).expect("few exports"),
        );
    }
    (blob, export_dir_size)
}

/// Builds a minimal 64-bit (PE32+, AMD64) DLL image whose export table holds `names`.
fn build_pe64(names: &BTreeSet<String>) -> Vec<u8> {
    let (edata, export_dir_size) = build_edata(names);
    let virtual_size = to_u32(edata.len());
    let raw_size = align_up(virtual_size, FILE_ALIGNMENT);
    let raw_ptr = FILE_ALIGNMENT; // headers fit in the first 0x200 bytes
    let size_of_image = SECTION_RVA + align_up(virtual_size, SECTION_ALIGNMENT);

    let mut buf = vec![0u8; (raw_ptr + raw_size) as usize];

    // DOS header.
    buf[0..2].copy_from_slice(b"MZ");
    put_u32(&mut buf, 0x3C, to_u32(PE_OFFSET));

    // PE signature and COFF file header.
    buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    put_u16(&mut buf, coff, 0x8664); // Machine: AMD64
    put_u16(&mut buf, coff + 2, 1); // NumberOfSections
    put_u16(&mut buf, coff + 16, 240); // SizeOfOptionalHeader
    put_u16(&mut buf, coff + 18, 0x2022); // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE | DLL

    // PE32+ optional header.
    let opt = coff + 20;
    put_u16(&mut buf, opt, 0x20B); // Magic: PE32+
    put_u32(&mut buf, opt + 8, raw_size); // SizeOfInitializedData
    put_u32(&mut buf, opt + 20, SECTION_RVA); // BaseOfCode
    put_u64(&mut buf, opt + 24, 0x1_8000_0000); // ImageBase
    put_u32(&mut buf, opt + 32, SECTION_ALIGNMENT);
    put_u32(&mut buf, opt + 36, FILE_ALIGNMENT);
    put_u16(&mut buf, opt + 40, 6); // MajorOperatingSystemVersion
    put_u16(&mut buf, opt + 48, 6); // MajorSubsystemVersion
    put_u32(&mut buf, opt + 56, size_of_image);
    put_u32(&mut buf, opt + 60, FILE_ALIGNMENT); // SizeOfHeaders
    put_u16(&mut buf, opt + 68, 2); // Subsystem: Windows GUI
    put_u16(&mut buf, opt + 70, 0x0160); // DllCharacteristics
    put_u64(&mut buf, opt + 72, 0x10_0000); // SizeOfStackReserve
    put_u64(&mut buf, opt + 80, 0x1000); // SizeOfStackCommit
    put_u64(&mut buf, opt + 88, 0x10_0000); // SizeOfHeapReserve
    put_u64(&mut buf, opt + 96, 0x1000); // SizeOfHeapCommit
    put_u32(&mut buf, opt + 108, 16); // NumberOfRvaAndSizes
    // Data directory 0: export table.
    put_u32(&mut buf, opt + 112, SECTION_RVA);
    put_u32(&mut buf, opt + 116, export_dir_size);

    // Section header.
    let sh = opt + 240;
    buf[sh..sh + 8].copy_from_slice(b".edata\0\0");
    put_u32(&mut buf, sh + 8, virtual_size);
    put_u32(&mut buf, sh + 12, SECTION_RVA);
    put_u32(&mut buf, sh + 16, raw_size);
    put_u32(&mut buf, sh + 20, raw_ptr);
    put_u32(&mut buf, sh + 36, 0x4000_0040); // INITIALIZED_DATA | MEM_READ
    assert_eq!(sh + 40, HEADERS_END);

    // Section body.
    let start = raw_ptr as usize;
    buf[start..start + edata.len()].copy_from_slice(&edata);
    buf
}

/// Distinct ASCII identifier names, 0..20 of them.
fn export_set() -> impl Strategy<Value = BTreeSet<String>> {
    prop::collection::btree_set("[A-Za-z_][A-Za-z0-9_]{0,31}", 0..20)
}

fn sorted_set(names: Vec<String>) -> BTreeSet<String> {
    names.into_iter().collect()
}

/// Sanity check for the builder: `object` itself parses the image as a PE32+
/// DLL and sees exactly the generated export names.
#[test]
fn builder_output_parses_with_object() {
    let names: BTreeSet<String> = ["IsUltimateASILoader", "DllMain_", "alpha", "Zeta"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let image = build_pe64(&names);

    let file = object::File::parse(image.as_slice()).expect("object parses synthetic PE");
    assert_eq!(file.format(), object::BinaryFormat::Pe);
    assert!(file.is_64());
    assert_eq!(file.architecture(), object::Architecture::X86_64);
    assert!(file.section_by_name(".edata").is_some_and(|s| s.size() > 0));

    let seen: BTreeSet<String> = file
        .exports()
        .expect("export table parses")
        .map(|e| {
            let e = e.expect("export entry parses");
            match e.name() {
                object::read::NameOrOrdinal::Name(n) => {
                    String::from_utf8(n.to_vec()).expect("ASCII name")
                }
                object::read::NameOrOrdinal::Ordinal(o) => panic!("unexpected unnamed export {o}"),
            }
        })
        .collect();
    assert_eq!(seen, names);

    let empty = build_pe64(&BTreeSet::new());
    let file = object::File::parse(empty.as_slice()).expect("object parses empty-export PE");
    assert_eq!(file.exports().expect("export table parses").count(), 0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Exact: a synthetic PE32+ image yields exactly its export set.
    #[test]
    fn synthetic_pe_yields_exact_export_set(names in export_set()) {
        let image = build_pe64(&names);
        prop_assert_eq!(sorted_set(export_names(&image)), names);
    }

    /// Robust: random bytes (pure, or with a DOS/PE signature prefix) yield an empty list.
    #[test]
    fn random_bytes_yield_empty(
        body in prop::collection::vec(any::<u8>(), 0..2048),
        with_signatures in any::<bool>(),
    ) {
        let mut buf = body;
        if with_signatures && buf.len() >= PE_OFFSET + 4 {
            buf[0..2].copy_from_slice(b"MZ");
            buf[0x3C..0x40].copy_from_slice(&to_u32(PE_OFFSET).to_le_bytes());
            buf[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
        }
        prop_assert!(export_names(&buf).is_empty());
    }

    /// Robust: every truncated prefix of a valid image returns without panicking
    /// and yields a subset of the export set; a prefix that ends inside the
    /// headers (no complete section table) yields an empty list.
    ///
    /// A subset (not always empty) is asserted because a prefix that only drops
    /// the trailing `ret` stub or file-alignment padding still holds the complete
    /// export directory, so a correct reader may legitimately return every name.
    #[test]
    fn truncated_prefix_yields_subset(names in export_set(), cut in any::<prop::sample::Index>()) {
        let image = build_pe64(&names);
        let len = cut.index(image.len()); // strictly shorter than the full image
        let got = sorted_set(export_names(&image[..len]));
        prop_assert!(got.is_subset(&names), "prefix {} returned {:?}", len, got);
        if len < HEADERS_END {
            prop_assert!(got.is_empty(), "header-only prefix {} returned {:?}", len, got);
        }
    }
}
