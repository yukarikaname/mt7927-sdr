//! connac2 RAM-image file format (decoded 2026-12-27 from the vendor
//! `WIFI_RAM_CODE_MT6639_2_1.bin` trailer/region tables and the mt76
//! `mt76_connac2_fw_trailer` / `mt76_connac2_fw_region` structs).
//!
//! File layout (all offsets from the END of the file for the metadata):
//!
//! ```text
//! [region data — contiguous, in region-table order]
//! [marker block — opaque to the driver; never streamed to the chip]
//! [region table — n_region * 40 bytes; region[0] first (farthest from
//!  the trailer), matching payload order]
//! [trailer — 36 bytes]
//! ```
//!
//! The driver (`mt76_connac2_load_ram`) reads only the trailer (last 36
//! bytes) and walks the region table backwards from it; region data is
//! streamed from file offset 0 in table order. The marker block sits
//! between the data and the table and carries a version string
//! (`CMD_VER:...`-like, `#`-padded); its length varies per build (68 B on
//! MT6639, 172 B on MT7925), so parse recovers it by subtraction.

/// Trailer size in bytes (chip_id..crc).
pub const TRAILER_LEN: usize = 36;
/// Region-table entry size in bytes.
pub const REGION_LEN: usize = 40;

// Region feature bits (mt76_connac_mcu.h / MtkWifiTools patch_ram_merger.c).
/// FW_FEATURE_SET_ENCRYPT — region payload is AES-encrypted on disk.
pub const F_ENCRYPT: u8 = 1 << 0;
/// FW_FEATURE_SET_KEY_IDX — key index, bits [2:1].
pub const F_KEY_IDX: u8 = 0b110;
/// FW_FEATURE_ENCRY_MODE — select encryption mode (connac2/3 only).
pub const F_ENCRY_MODE: u8 = 1 << 4;
/// FW_FEATURE_OVERRIDE_ADDR — FW_START jumps to this region's address.
pub const F_OVERRIDE_ADDR: u8 = 1 << 5;
/// FW_FEATURE_NON_DL — region exists in the file but is not downloaded.
pub const F_NON_DL: u8 = 1 << 6;

/// One region-table entry (40 bytes, little-endian).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FwRegion {
    /// Compression CRC (0 when not compressed).
    pub decomp_crc: u32,
    /// Compressed length (0 when not compressed).
    pub decomp_len: u32,
    /// Compression block size.
    pub decomp_blk_sz: u32,
    /// Load address in MCU SYSRAM.
    pub addr: u32,
    /// Payload length in bytes (data streamed for this region).
    pub len: u32,
    /// Feature bits (see `F_*` constants).
    pub feature_set: u8,
    /// Region type (0 for WM; 2 = CLC on MT7925).
    pub rtype: u8,
}

impl FwRegion {
    /// Encode to the 40-byte table entry.
    pub fn encode(&self) -> [u8; REGION_LEN] {
        let mut b = [0u8; REGION_LEN];
        b[0..4].copy_from_slice(&self.decomp_crc.to_le_bytes());
        b[4..8].copy_from_slice(&self.decomp_len.to_le_bytes());
        b[8..12].copy_from_slice(&self.decomp_blk_sz.to_le_bytes());
        // bytes 12..16 reserved
        b[16..20].copy_from_slice(&self.addr.to_le_bytes());
        b[20..24].copy_from_slice(&self.len.to_le_bytes());
        b[24] = self.feature_set;
        b[25] = self.rtype;
        b
    }

    /// Decode a 40-byte table entry.
    pub fn decode(b: &[u8; REGION_LEN]) -> Self {
        Self {
            decomp_crc: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            decomp_len: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            decomp_blk_sz: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            addr: u32::from_le_bytes(b[16..20].try_into().unwrap()),
            len: u32::from_le_bytes(b[20..24].try_into().unwrap()),
            feature_set: b[24],
            rtype: b[25],
        }
    }

    /// True when the driver skips this region (not downloaded).
    pub fn is_non_dl(&self) -> bool {
        self.feature_set & F_NON_DL != 0
    }

    /// True when the driver streams this region with encryption enabled.
    pub fn is_encrypted(&self) -> bool {
        self.feature_set & F_ENCRYPT != 0
    }

    /// Key index carried in the feature bits ([2:1]).
    pub fn key_idx(&self) -> u8 {
        (self.feature_set & F_KEY_IDX) >> 1
    }
}

/// The 36-byte trailer at the end of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FwTrailer {
    /// Chip id (0x15 on MT6639).
    pub chip_id: u8,
    /// ECO code.
    pub eco_code: u8,
    /// Number of region-table entries.
    pub n_region: u8,
    /// Format version (2 on the vendor images).
    pub format_ver: u8,
    /// Format flags (0x1 on the vendor images).
    pub format_flag: u8,
    /// Firmware version string (10 bytes, NUL padded).
    pub fw_ver: [u8; 10],
    /// Build date string (15 bytes, NUL padded).
    pub build_date: [u8; 15],
    /// Trailer CRC. The driver never checks it; the checksum algorithm is
    /// unverified (build writes 0 — see firmware/README.md FW-0 note).
    pub crc: u32,
}

impl FwTrailer {
    /// Encode to the 36-byte trailer. Field offsets (verified against the
    /// vendor trailer AND the fw0 fire, where the driver's `%.10s` print
    /// exposed an off-by-one at 6): fw_ver starts at byte 7 — the header
    /// is chip, eco, n_region, fmt_ver, fmt_flag + rsv[2].
    pub fn encode(&self) -> [u8; TRAILER_LEN] {
        let mut b = [0u8; TRAILER_LEN];
        b[0] = self.chip_id;
        b[1] = self.eco_code;
        b[2] = self.n_region;
        b[3] = self.format_ver;
        b[4] = self.format_flag;
        // bytes 5..7 reserved
        b[7..17].copy_from_slice(&self.fw_ver);
        b[17..32].copy_from_slice(&self.build_date);
        b[32..36].copy_from_slice(&self.crc.to_le_bytes());
        b
    }

    /// Decode the 36-byte trailer.
    pub fn decode(b: &[u8; TRAILER_LEN]) -> Self {
        let mut fw_ver = [0u8; 10];
        fw_ver.copy_from_slice(&b[7..17]);
        let mut build_date = [0u8; 15];
        build_date.copy_from_slice(&b[17..32]);
        Self {
            chip_id: b[0],
            eco_code: b[1],
            n_region: b[2],
            format_ver: b[3],
            format_flag: b[4],
            fw_ver,
            build_date,
            crc: u32::from_le_bytes(b[32..36].try_into().unwrap()),
        }
    }
}

/// A parsed RAM image: metadata plus the raw file (region data access is
/// the caller's job — the driver streams `data[0..len]`, `data[len..2*len]`,
/// ... in table order).
#[derive(Clone, Debug, PartialEq)]
pub struct FwImage {
    /// Region table, ordered as the driver streams them (region[0] first).
    pub regions: Vec<FwRegion>,
    /// The opaque marker block between data and table (as-is bytes).
    pub marker: Vec<u8>,
    /// The trailer.
    pub trailer: FwTrailer,
    /// Total region payload length (sum of `len`); equals the data area.
    pub data_len: usize,
}

/// Error from [`parse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// File shorter than trailer + table.
    TooShort,
    /// Marker-block length went negative (table overlaps data).
    BadMarker,
}

/// Parse a RAM image from its full file bytes.
pub fn parse(file: &[u8]) -> Result<FwImage, ParseError> {
    if file.len() < TRAILER_LEN {
        return Err(ParseError::TooShort);
    }
    let n = file.len();
    let mut tb = [0u8; TRAILER_LEN];
    tb.copy_from_slice(&file[n - TRAILER_LEN..]);
    let trailer = FwTrailer::decode(&tb);
    let n_region = trailer.n_region as usize;
    if n < TRAILER_LEN + n_region * REGION_LEN {
        return Err(ParseError::TooShort);
    }
    // Region table sits immediately before the trailer. Driver layout:
    // region[i] = trailer_start - (n_region - i)*REGION_LEN, i.e. region[0]
    // is the FIRST table entry (farthest from the trailer), matching the
    // file order of the region payloads.
    let table_start = n - TRAILER_LEN - n_region * REGION_LEN;
    let mut regions = Vec::with_capacity(n_region);
    for i in 0..n_region {
        let mut rb = [0u8; REGION_LEN];
        let off = table_start + i * REGION_LEN;
        rb.copy_from_slice(&file[off..off + REGION_LEN]);
        regions.push(FwRegion::decode(&rb));
    }
    let data_len: usize = regions.iter().map(|r| r.len as usize).sum();
    if data_len > table_start {
        return Err(ParseError::BadMarker);
    }
    Ok(FwImage {
        regions,
        marker: file[data_len..table_start].to_vec(),
        trailer,
        data_len,
    })
}

/// Build a RAM image file. Region payloads are concatenated in table order;
/// the marker block is inserted verbatim (pass the vendor marker to keep the
/// layout byte-familiar, or a minimal `b"###..."` block — the driver never
/// reads it). The trailer CRC is written as 0 (driver does not check; see
/// [`FwTrailer::crc`]).
#[allow(clippy::too_many_arguments)]
pub fn build(
    payloads: &[&[u8]],
    regions: &[FwRegion],
    marker: &[u8],
    chip_id: u8,
    eco_code: u8,
    format_ver: u8,
    format_flag: u8,
    fw_ver: [u8; 10],
    build_date: [u8; 15],
) -> Vec<u8> {
    assert_eq!(payloads.len(), regions.len(), "payload/region count");
    let mut out = Vec::new();
    for (p, r) in payloads.iter().zip(regions) {
        assert_eq!(p.len(), r.len as usize, "payload length vs region len");
        out.extend_from_slice(p);
    }
    out.extend_from_slice(marker);
    for r in regions {
        out.extend_from_slice(&r.encode());
    }
    let trailer = FwTrailer {
        chip_id,
        eco_code,
        n_region: regions.len() as u8,
        format_ver,
        format_flag,
        fw_ver,
        build_date,
        crc: 0,
    };
    out.extend_from_slice(&trailer.encode());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vendor MT6639 trailer, decoded byte-exact from the gitignored
    /// local analysis blob research/WIFI_RAM_CODE_MT6639_2_1.bin
    /// (golden vector: chip=0x15,
    /// 6 regions, format v2, flag 0x1, build 20260414134255).
    fn vendor_trailer() -> FwTrailer {
        FwTrailer {
            chip_id: 0x15,
            eco_code: 0,
            n_region: 6,
            format_ver: 2,
            format_flag: 0x1,
            fw_ver: *b"____000000",
            build_date: *b"20260414134255\0",
            crc: 0x8b832da8,
        }
    }

    /// The vendor MT6639 region table (golden vector): region 0 is the WM
    /// entry at 0x0091c000 (ENCRYPT|OVERRIDE_ADDR), the other five are
    /// encrypted payload regions.
    fn vendor_regions() -> Vec<FwRegion> {
        vec![
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0x0091c000,
                len: 0x3d10,
                feature_set: F_ENCRYPT | F_OVERRIDE_ADDR,
                rtype: 0,
            },
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0x02212800,
                len: 0x55fd0,
                feature_set: F_ENCRYPT,
                rtype: 0,
            },
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0x00404000,
                len: 0x7fd0,
                feature_set: F_ENCRYPT,
                rtype: 0,
            },
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0xe0140000,
                len: 0x4ffd0,
                feature_set: F_ENCRYPT,
                rtype: 0,
            },
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0xe006c000,
                len: 0xa87d0,
                feature_set: F_ENCRYPT,
                rtype: 0,
            },
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0xe0114800,
                len: 0x2b7d0,
                feature_set: F_ENCRYPT,
                rtype: 0,
            },
        ]
    }

    #[test]
    fn region_roundtrip() {
        for r in vendor_regions() {
            assert_eq!(FwRegion::decode(&r.encode()), r);
        }
    }

    #[test]
    fn trailer_roundtrip() {
        let t = vendor_trailer();
        assert_eq!(FwTrailer::decode(&t.encode()), t);
    }

    #[test]
    fn vendor_trailer_offsets() {
        // Golden bytes from the vendor MT6639 trailer tail (fire-verified):
        // ... 15 00 06 02 01 00 00 | 5f×4 30×6 | "20260414134255\0" | a8 2d 83 8b
        let mut b = [0u8; TRAILER_LEN];
        b[0] = 0x15;
        b[2] = 6;
        b[3] = 2;
        b[4] = 1;
        b[7..11].fill(0x5f);
        b[11..17].fill(0x30);
        b[17..32].copy_from_slice(b"20260414134255\0");
        b[32..36].copy_from_slice(&[0xa8, 0x2d, 0x83, 0x8b]);
        let t = FwTrailer::decode(&b);
        assert_eq!(&t.fw_ver, b"____000000");
        assert_eq!(&t.build_date, b"20260414134255\0");
        assert_eq!(t.crc, 0x8b832da8);
        assert_eq!(FwTrailer::decode(&t.encode()), t);
    }

    #[test]
    fn vendor_region_facts() {
        let regs = vendor_regions();
        assert_eq!(regs.len(), 6);
        assert!(regs[0].feature_set & F_OVERRIDE_ADDR != 0);
        assert!(regs[0].is_encrypted());
        assert_eq!(regs[0].key_idx(), 0);
        assert!(regs
            .iter()
            .skip(1)
            .all(|r| r.is_encrypted() && !r.is_non_dl()));
        // data area must equal the sum of region lengths: 0x185c20 on the
        // vendor file (file size 0x185d78 = data + 68 marker + 240 table
        // + 36 trailer).
        let sum: u32 = regs.iter().map(|r| r.len).sum();
        assert_eq!(sum, 0x185c20);
        assert_eq!(
            0x185c20 + 68 + 6 * REGION_LEN as u32 + TRAILER_LEN as u32,
            0x185d78
        );
    }

    #[test]
    fn build_parse_roundtrip() {
        let regs = vec![
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0x0091c000,
                len: 8,
                feature_set: F_OVERRIDE_ADDR,
                rtype: 0,
            },
            FwRegion {
                decomp_crc: 0,
                decomp_len: 0,
                decomp_blk_sz: 0,
                addr: 0x02212800,
                len: 4,
                feature_set: F_NON_DL,
                rtype: 0,
            },
        ];
        let payloads: Vec<&[u8]> = vec![&[1, 2, 3, 4, 5, 6, 7, 8], &[9, 9, 9, 9]];
        let marker = b"####vers####";
        let file = build(
            &payloads,
            &regs,
            marker,
            0x15,
            0,
            2,
            1,
            *b"____000000",
            *b"20260414134255\0",
        );
        let img = parse(&file).unwrap();
        assert_eq!(img.regions, regs);
        assert_eq!(img.marker, marker.to_vec());
        assert_eq!(img.data_len, 12);
        assert_eq!(img.trailer.chip_id, 0x15);
        assert_eq!(img.trailer.n_region, 2);
        // region[0] data lands at file offset 0
        assert_eq!(&file[0..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        // rebuild is byte-stable (crc aside, which we fix at 0)
        let file2 = build(
            &payloads,
            &img.regions,
            &img.marker,
            img.trailer.chip_id,
            img.trailer.eco_code,
            img.trailer.format_ver,
            img.trailer.format_flag,
            img.trailer.fw_ver,
            img.trailer.build_date,
        );
        assert_eq!(file, file2);
    }

    #[test]
    fn parse_rejects_short() {
        assert_eq!(parse(&[0u8; 10]), Err(ParseError::TooShort));
        // trailer claims 6 regions but table does not fit
        let mut file = vec![0u8; TRAILER_LEN];
        file[TRAILER_LEN - 34] = 6; // n_region
        assert_eq!(parse(&file), Err(ParseError::TooShort));
    }

    #[test]
    fn parse_rejects_bad_marker() {
        // Hand-build: 16 bytes of "data" but the table claims len=0x10000,
        // so data_len would exceed the space before the table.
        let mut file = vec![0u8; 16];
        let reg = FwRegion {
            decomp_crc: 0,
            decomp_len: 0,
            decomp_blk_sz: 0,
            addr: 0,
            len: 0x10000,
            feature_set: 0,
            rtype: 0,
        };
        file.extend_from_slice(&reg.encode());
        let mut tb = [0u8; TRAILER_LEN];
        tb[0] = 0x15;
        tb[2] = 1; // n_region
        tb[3] = 2;
        file.extend_from_slice(&tb);
        assert_eq!(parse(&file), Err(ParseError::BadMarker));
    }
}
