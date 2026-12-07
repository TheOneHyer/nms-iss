//! Read-only view of a 64-bit PE image for RVA mapping and resolution.
//!
//! The signature scanner finds matches in file bytes, then needs the relative
//! virtual address (RVA) each match has once the image is mapped. `ImageView`
//! keeps the section table and `SizeOfImage` needed for that mapping and for
//! resolving the `direct` and `rip` rules stored in the catalogs.

use std::fmt;
use std::ops::Range;

use object::LittleEndian as LE;
use object::pe::{self, ImageSectionHeader};
use object::read::pe::PeFile;

use crate::catalogs::Rule;

/// Why a byte buffer is not a usable 64-bit PE image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeError {
    /// The buffer is not a PE image.
    NotPe,
    /// The buffer is a 32-bit PE image (PE32); only PE32+ is supported.
    Not64Bit,
}

impl fmt::Display for PeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPe => f.write_str("not a PE image"),
            Self::Not64Bit => f.write_str("32-bit PE image is not supported; expected PE32+"),
        }
    }
}

impl std::error::Error for PeError {}

/// One section's file and virtual ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Section name, decoded lossily from the eight-byte COFF name.
    pub name: String,
    /// Raw file bytes that are mapped for this section.
    ///
    /// The range is clipped to the data actually present in the buffer, so it
    /// can be shorter than the declared raw size of a truncated image.
    pub file_range: Range<u64>,
    /// RVA range the section occupies once mapped.
    pub virtual_range: Range<u64>,
    /// Whether the section has `IMAGE_SCN_MEM_EXECUTE`.
    pub executable: bool,
}

impl Section {
    fn from_header(data: &[u8], header: &ImageSectionHeader) -> Self {
        // `pe_file_range` is the part of the raw data the loader maps: the
        // smaller of the virtual size and the raw size.
        let (raw_offset, raw_size) = header.pe_file_range();
        let file_start = u64::from(raw_offset);
        let data_len = u64::try_from(data.len()).unwrap_or(u64::MAX);
        let file_end = file_start
            .saturating_add(u64::from(raw_size))
            .min(data_len)
            .max(file_start);

        let virtual_start = u64::from(header.virtual_address.get(LE));
        let virtual_size = u64::from(header.virtual_size.get(LE));
        let virtual_end = virtual_start.saturating_add(virtual_size);
        let name_end = header
            .name
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(header.name.len());
        let name = String::from_utf8_lossy(&header.name[..name_end]).into_owned();
        let characteristics = header.characteristics.get(LE);

        Self {
            name,
            file_range: file_start..file_end,
            virtual_range: virtual_start..virtual_end,
            executable: characteristics.contains(pe::IMAGE_SCN_MEM_EXECUTE),
        }
    }
}

/// A parsed 64-bit PE image.
///
/// The view borrows the file bytes and records the section table plus
/// `SizeOfImage`. It never writes to the buffer.
#[derive(Debug, Clone)]
pub struct ImageView<'data> {
    data: &'data [u8],
    size_of_image: u64,
    sections: Vec<Section>,
}

impl<'data> ImageView<'data> {
    /// Parses a 64-bit PE image (PE32+).
    ///
    /// Returns [`PeError::NotPe`] when the buffer is not a PE image and
    /// [`PeError::Not64Bit`] when it is a 32-bit PE image.
    pub fn parse(data: &'data [u8]) -> Result<Self, PeError> {
        match PeFile::<pe::ImageNtHeaders64>::parse(data) {
            Ok(file) => {
                let size_of_image =
                    u64::from(file.nt_headers().optional_header.size_of_image.get(LE));
                let sections = file
                    .section_table()
                    .iter()
                    .map(|header| Section::from_header(data, header))
                    .collect();
                Ok(Self {
                    data,
                    size_of_image,
                    sections,
                })
            }
            Err(_) => {
                if PeFile::<pe::ImageNtHeaders32>::parse(data).is_ok() {
                    Err(PeError::Not64Bit)
                } else {
                    Err(PeError::NotPe)
                }
            }
        }
    }

    /// `SizeOfImage` from the optional header.
    #[must_use]
    pub const fn size_of_image(&self) -> u64 {
        self.size_of_image
    }

    /// Every section in header order.
    pub fn sections(&self) -> impl Iterator<Item = &Section> {
        self.sections.iter()
    }

    /// Every executable section in header order.
    pub fn executable_sections(&self) -> impl Iterator<Item = &Section> {
        self.sections.iter().filter(|section| section.executable)
    }

    /// Maps a file offset in a section's raw data to its RVA.
    ///
    /// Returns `None` for offsets outside every section's mapped file range.
    #[must_use]
    pub fn rva_of(&self, file_offset: u64) -> Option<u64> {
        self.sections.iter().find_map(|section| {
            if !section.file_range.contains(&file_offset) {
                return None;
            }
            Some(section.virtual_range.start + (file_offset - section.file_range.start))
        })
    }

    /// Returns true when `rva` is inside the mapped image.
    ///
    /// An RVA is mapped when it is below `SizeOfImage` and inside at least one
    /// section's virtual range.
    #[must_use]
    pub fn contains_rva(&self, rva: u64) -> bool {
        rva < self.size_of_image
            && self
                .sections
                .iter()
                .any(|section| section.virtual_range.contains(&rva))
    }

    /// Maps an RVA to the file offset that supplies its bytes.
    ///
    /// Returns `None` when the RVA is outside every section's virtual range or
    /// falls in the zero-filled part beyond the section's file data.
    fn file_offset_of_rva(&self, rva: u64) -> Option<u64> {
        self.sections.iter().find_map(|section| {
            if !section.virtual_range.contains(&rva) {
                return None;
            }
            let offset = rva - section.virtual_range.start;
            let file_offset = section.file_range.start.checked_add(offset)?;
            (file_offset < section.file_range.end).then_some(file_offset)
        })
    }

    /// Reads a little-endian rel32 at `rva`, only when all four bytes are
    /// file-backed inside one section.
    fn read_rel32_at_rva(&self, rva: u64) -> Option<i32> {
        let section = self
            .sections
            .iter()
            .find(|section| section.virtual_range.contains(&rva))?;
        let file_offset = self.file_offset_of_rva(rva)?;
        if rva.checked_add(4)? > section.virtual_range.end {
            return None;
        }
        if file_offset.checked_add(4)? > section.file_range.end {
            return None;
        }
        read_i32(self.data, file_offset)
    }
}

/// The result of applying a resolution rule to a signature match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The rule resolved to a mapped RVA.
    Resolved(u64),
    /// The rule pointed outside the mapped image, or the operand bytes needed
    /// to evaluate it were not present.
    InvalidTarget,
}

/// Resolves a signature match to its target RVA.
///
/// `direct` targets `match_rva + offset`. `rip` reads a little-endian rel32 at
/// `match_rva + operand` and targets `match_rva + next + rel32`. A target
/// outside every section's virtual range, or at or above `SizeOfImage`, is
/// [`Resolution::InvalidTarget`].
#[must_use]
pub fn resolve(rule: Rule, match_rva: u64, image: &ImageView<'_>) -> Resolution {
    let target = match rule {
        Rule::Direct { offset } => match_rva.checked_add(offset),
        Rule::Rip { operand, next } => resolve_rip(match_rva, operand, next, image),
    };
    match target {
        Some(rva) if image.contains_rva(rva) => Resolution::Resolved(rva),
        _ => Resolution::InvalidTarget,
    }
}

fn resolve_rip(match_rva: u64, operand: u64, next: u64, image: &ImageView<'_>) -> Option<u64> {
    let operand_rva = match_rva.checked_add(operand)?;
    let rel32 = image.read_rel32_at_rva(operand_rva)?;
    let base = match_rva.checked_add(next)?;
    add_signed(base, i64::from(rel32))
}

fn read_i32(data: &[u8], file_offset: u64) -> Option<i32> {
    let start = usize::try_from(file_offset).ok()?;
    let bytes = data.get(start..start.checked_add(4)?)?;
    Some(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn add_signed(base: u64, delta: i64) -> Option<u64> {
    u64::try_from(i128::from(base) + i128::from(delta)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::test_fixtures::{
        FILE_ALIGNMENT, IMAGE_SCN_CNT_CODE, IMAGE_SCN_CNT_INITIALIZED_DATA, IMAGE_SCN_MEM_EXECUTE,
        IMAGE_SCN_MEM_READ, IMAGE_SCN_MEM_WRITE, SECTION_RVA, SectionSpec, build_pe32,
        build_pe64_image, garbage, put_u32,
    };

    const TEXT: u32 = IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ;
    const DATA: u32 = IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_WRITE;

    fn text_section(body: &[u8]) -> SectionSpec<'_> {
        SectionSpec::new(*b".text\0\0\0", body, SECTION_RVA, TEXT)
    }

    fn put_i32(buf: &mut [u8], at: usize, value: i32) {
        buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn parse_rejects_non_pe_and_32_bit_images() {
        assert_eq!(ImageView::parse(&[]).err(), Some(PeError::NotPe));
        assert_eq!(ImageView::parse(b"MZ").err(), Some(PeError::NotPe));
        assert_eq!(ImageView::parse(&garbage()).err(), Some(PeError::NotPe));
        assert_eq!(
            ImageView::parse(b"MZ\0\0PE\0\0").err(),
            Some(PeError::NotPe)
        );

        let pe32 = build_pe32(*b".text\0\0\0", &[0x90; 16]);
        assert_eq!(ImageView::parse(&pe32).err(), Some(PeError::Not64Bit));
        assert!(PeError::Not64Bit.to_string().contains("32-bit"));
    }

    #[test]
    fn parse_reads_size_of_image_and_all_sections() {
        let text = vec![0x90; 0x40];
        let data = vec![0u8; 0x20];
        let specs = [
            text_section(&text),
            SectionSpec::new(*b".data\0\0\0", &data, 0x2000, DATA),
        ];
        let bytes = build_pe64_image(&specs, 0x3000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(image.size_of_image(), 0x3000);
        let names: Vec<&str> = image.sections().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec![".text", ".data"]);
    }

    #[test]
    fn executable_sections_lists_file_and_virtual_ranges() {
        let text = vec![0x90; 0x40];
        let rdata = vec![0u8; 0x20];
        let data = vec![0u8; 0x20];
        let specs = [
            text_section(&text),
            // Code characteristic without execute permission is not scanned.
            SectionSpec::new(
                *b".rdata\0\0",
                &rdata,
                0x2000,
                IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_READ,
            ),
            SectionSpec::new(*b".data\0\0\0", &data, 0x3000, DATA),
        ];
        let bytes = build_pe64_image(&specs, 0x4000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        let exec: Vec<&Section> = image.executable_sections().collect();
        assert_eq!(exec.len(), 1);
        assert_eq!(exec[0].name, ".text");
        assert_eq!(
            exec[0].file_range,
            u64::from(FILE_ALIGNMENT)..u64::from(FILE_ALIGNMENT) + 0x40
        );
        assert_eq!(
            exec[0].virtual_range,
            u64::from(SECTION_RVA)..u64::from(SECTION_RVA) + 0x40
        );
        assert!(exec[0].executable);
    }

    #[test]
    fn rva_of_maps_raw_bytes_and_rejects_gaps_and_padding() {
        let text = vec![0x90; 0x40];
        let data = vec![0u8; 0x20];
        let specs = [
            text_section(&text),
            SectionSpec {
                name: *b".data\0\0\0",
                body: &data,
                rva: 0x3000,
                virtual_size: 0x80,
                characteristics: DATA,
            },
        ];
        let bytes = build_pe64_image(&specs, 0x4000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(image.rva_of(0x200), Some(0x1000));
        assert_eq!(image.rva_of(0x23F), Some(0x103F));
        // Raw alignment padding beyond VirtualSize is not mapped.
        assert_eq!(image.rva_of(0x240), None);
        assert_eq!(image.rva_of(0x3FF), None);
        // The second section starts at 0x200 + align_up(0x40, 0x200) = 0x400.
        assert_eq!(image.rva_of(0x400), Some(0x3000));
        assert_eq!(image.rva_of(0x41F), Some(0x301F));
        assert_eq!(image.rva_of(0x420), Some(0x3020));
        assert_eq!(image.rva_of(0x1FF), None);
        assert_eq!(image.rva_of(u64::MAX), None);
    }

    #[test]
    fn rva_of_stops_at_raw_size_when_virtual_size_is_larger() {
        let data = vec![0u8; 0x20];
        let specs = [SectionSpec {
            name: *b".data\0\0\0",
            body: &data,
            rva: 0x3000,
            virtual_size: 0x400,
            characteristics: DATA,
        }];
        let bytes = build_pe64_image(&specs, 0x4000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        // Raw data is one aligned 0x200 block; the rest is zero-filled.
        assert_eq!(image.rva_of(0x200), Some(0x3000));
        assert_eq!(image.rva_of(0x3FF), Some(0x31FF));
        assert_eq!(image.rva_of(0x400), None);
    }

    #[test]
    fn contains_rva_requires_a_section_and_size_of_image() {
        let text = vec![0x90; 0x100];
        let specs = [SectionSpec {
            name: *b".text\0\0\0",
            body: &text,
            rva: SECTION_RVA,
            virtual_size: 0x100,
            characteristics: TEXT,
        }];
        let bytes = build_pe64_image(&specs, 0x1080);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert!(image.contains_rva(0x1000));
        assert!(image.contains_rva(0x107F));
        // Inside the declared virtual range, but at or above SizeOfImage.
        assert!(!image.contains_rva(0x1080));
        assert!(!image.contains_rva(0x10FF));
        // Inside SizeOfImage, but outside every section.
        assert!(!image.contains_rva(0x0FFF));
        assert!(!image.contains_rva(0x2000));
    }

    #[test]
    fn resolve_direct_adds_offset_and_validates_target() {
        let text = vec![0x90; 0x100];
        let specs = [text_section(&text)];
        let bytes = build_pe64_image(&specs, 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(
            resolve(Rule::Direct { offset: 0 }, 0x1010, &image),
            Resolution::Resolved(0x1010)
        );
        assert_eq!(
            resolve(Rule::Direct { offset: 0x20 }, 0x1010, &image),
            Resolution::Resolved(0x1030)
        );
        // Past the section end.
        assert_eq!(
            resolve(Rule::Direct { offset: 0x100 }, 0x1010, &image),
            Resolution::InvalidTarget
        );
        // Overflow.
        assert_eq!(
            resolve(Rule::Direct { offset: u64::MAX }, 0x1010, &image),
            Resolution::InvalidTarget
        );
    }

    #[test]
    fn resolve_direct_accepts_data_sections_and_rejects_gaps() {
        let text = vec![0x90; 0x100];
        let data = vec![0u8; 0x20];
        let specs = [
            text_section(&text),
            SectionSpec {
                name: *b".data\0\0\0",
                body: &data,
                rva: 0x3000,
                virtual_size: 0x80,
                characteristics: DATA,
            },
        ];
        let bytes = build_pe64_image(&specs, 0x4000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(
            resolve(Rule::Direct { offset: 0x2000 }, 0x1000, &image),
            Resolution::Resolved(0x3000)
        );
        assert_eq!(
            resolve(Rule::Direct { offset: 0x1000 }, 0x1000, &image),
            Resolution::InvalidTarget
        );
    }

    #[test]
    fn resolve_rip_reads_rel32_at_operand() {
        let mut body = vec![0x90u8; 0x100];
        let match_rva = u64::from(SECTION_RVA) + 0x10;
        let target_rva = u64::from(SECTION_RVA) + 0x80;
        // target = match + next + rel32
        let rel: i32 = 0x1080 - (0x1010 + 5);
        body[0x10] = 0xE8;
        put_i32(&mut body, 0x11, rel);
        let specs = [text_section(&body)];
        let bytes = build_pe64_image(&specs, 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 1,
                    next: 5
                },
                match_rva,
                &image
            ),
            Resolution::Resolved(target_rva)
        );
    }

    #[test]
    fn resolve_rip_supports_negative_displacement() {
        let mut body = vec![0x90u8; 0x100];
        let match_rva = u64::from(SECTION_RVA) + 0x10;
        // target = 0x1000, before the match at 0x1010.
        let rel: i32 = 0x1000 - (0x1010 + 5);
        body[0x10] = 0xE9;
        put_i32(&mut body, 0x11, rel);
        let specs = [text_section(&body)];
        let bytes = build_pe64_image(&specs, 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 1,
                    next: 5
                },
                match_rva,
                &image
            ),
            Resolution::Resolved(u64::from(SECTION_RVA))
        );
    }

    #[test]
    fn resolve_rip_rejects_targets_outside_the_mapped_image() {
        let mut body = vec![0x90u8; 0x100];
        let match_rva = u64::from(SECTION_RVA) + 0x10;
        // 0x1500 is inside SizeOfImage but in no section.
        let rel: i32 = 0x1500 - (0x1010 + 5);
        body[0x10] = 0xE8;
        put_i32(&mut body, 0x11, rel);
        let specs = [text_section(&body)];
        let bytes = build_pe64_image(&specs, 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 1,
                    next: 5
                },
                match_rva,
                &image
            ),
            Resolution::InvalidTarget
        );

        // 0x2000 is the SizeOfImage boundary.
        let rel: i32 = 0x2000 - (0x1010 + 5);
        put_i32(&mut body, 0x11, rel);
        let bytes = build_pe64_image(&[text_section(&body)], 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");
        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 1,
                    next: 5
                },
                match_rva,
                &image
            ),
            Resolution::InvalidTarget
        );
    }

    #[test]
    fn resolve_rip_rejects_unreadable_operand_bytes() {
        let mut body = vec![0x90u8; 0x100];
        let match_rva = u64::from(SECTION_RVA) + 0x10;
        body[0x10] = 0xE8;
        put_u32(&mut body, 0x11, 0);
        let specs = [SectionSpec {
            name: *b".text\0\0\0",
            body: &body,
            rva: SECTION_RVA,
            virtual_size: 0x100,
            characteristics: TEXT,
        }];
        let bytes = build_pe64_image(&specs, 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        // The operand starts at the last byte of the section, so the four-byte
        // displacement crosses the section's mapped file range.
        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 0xEF,
                    next: 5
                },
                match_rva,
                &image
            ),
            Resolution::InvalidTarget
        );
        // The operand RVA is outside the section altogether.
        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 0x1000,
                    next: 5
                },
                match_rva,
                &image
            ),
            Resolution::InvalidTarget
        );
    }

    #[test]
    fn resolve_uses_only_present_file_bytes_for_rel32() {
        // A section whose raw data is shorter than its virtual size: a rel32
        // in the zero-filled tail is not readable from the file.
        let body = vec![0x90u8; 0x20];
        let specs = [SectionSpec {
            name: *b".text\0\0\0",
            body: &body,
            rva: SECTION_RVA,
            virtual_size: 0x400,
            characteristics: TEXT,
        }];
        let bytes = build_pe64_image(&specs, 0x2000);
        let image = ImageView::parse(&bytes).expect("valid PE32+");

        // Raw data is one aligned 0x200 block, so this operand starts at the
        // first zero-filled byte.
        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 0x200,
                    next: 5
                },
                u64::from(SECTION_RVA),
                &image
            ),
            Resolution::InvalidTarget
        );
        // This operand is file-backed but the four-byte rel32 crosses the end
        // of the raw data.
        assert_eq!(
            resolve(
                Rule::Rip {
                    operand: 0x1FE,
                    next: 5
                },
                u64::from(SECTION_RVA),
                &image
            ),
            Resolution::InvalidTarget
        );
    }
}
