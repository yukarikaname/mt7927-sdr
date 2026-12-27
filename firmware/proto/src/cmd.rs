//! Host<->MCU command framing constants and codecs (docs/protocol.md;
//! transcribed from the vendor driver — local analysis material kept
//! in the gitignored `research/` tree, not part of a fresh clone).
//!
//! Covers the subset the open responder must implement (protocol.md §6):
//! plain MCU command headers, the MCU->host rxd frame, UNI command ids,
//! and the download-mode derivation from region feature bits.

// ---------------------------------------------------------------------------
// Plain MCU command ids (MCU_CMD_*)
// ---------------------------------------------------------------------------

/// TARGET_ADDRESS_LEN_REQ (0x01) — never acked by this chip outside the
/// patch-address special cases.
pub const CMD_TARGET_ADDRESS_LEN_REQ: u8 = 0x01;
/// FW_START_REQ (0x02).
pub const CMD_FW_START_REQ: u8 = 0x02;
/// INIT_ACCESS_REG (0x03).
pub const CMD_INIT_ACCESS_REG: u8 = 0x03;
/// NIC_POWER_CTRL (0x04).
pub const CMD_NIC_POWER_CTRL: u8 = 0x04;
/// PATCH_START_REQ (0x05) — used for section addresses 0x900000/0xe0002800.
pub const CMD_PATCH_START_REQ: u8 = 0x05;
/// PATCH_FINISH_REQ (0x07).
pub const CMD_PATCH_FINISH_REQ: u8 = 0x07;
/// PATCH_SEM_CONTROL (0x10).
pub const CMD_PATCH_SEM_CONTROL: u8 = 0x10;
/// EXT_CID (0xed).
pub const CMD_EXT_CID: u8 = 0xed;
/// FW_SCATTER (0xee) — raw payload on the FWDL ring, no header.
pub const CMD_FW_SCATTER: u8 = 0xee;
/// RESTART_DL_REQ (0xef).
pub const CMD_RESTART_DL_REQ: u8 = 0xef;

// ---------------------------------------------------------------------------
// UNI command ids
// ---------------------------------------------------------------------------

/// BSS_INFO_UPDATE (UNI 0x02).
pub const UNI_BSS_INFO_UPDATE: u8 = 0x02;
/// DEV_MODE_REQ (UNI 0x03)... kept minimal: the responder subset needs
/// CHIP_CONFIG and WSYS_CONFIG only; the rest are listed for reference.
pub const UNI_DOMAIN: u8 = 0x15;
/// CHIP_CONFIG (UNI 0x0e) — tag NIC_CAPA=3 requests the capability event.
pub const UNI_CHIP_CONFIG: u8 = 0x0e;
/// WSYS_CONFIG (UNI 0x0b) — tag FW_LOG_CTRL.
pub const UNI_WSYS_CONFIG: u8 = 0x0b;

/// MCU packet id on the wire (MCU_PKT_ID).
pub const MCU_PKT_ID: u8 = 0xa0;

// ---------------------------------------------------------------------------
// Download-mode bits (init_download `mode` argument; mt76_connac_mcu.h)
// ---------------------------------------------------------------------------

/// DL_MODE_ENCRYPT.
pub const DL_MODE_ENCRYPT: u32 = 1 << 0;
/// DL_MODE_KEY_IDX — mask, bits [2:1].
pub const DL_MODE_KEY_IDX: u32 = 0b110;
/// DL_MODE_RESET_SEC_IV.
pub const DL_MODE_RESET_SEC_IV: u32 = 1 << 3;
/// DL_MODE_WORKING_PDA_CR4.
pub const DL_MODE_WORKING_PDA_CR4: u32 = 1 << 4;
/// DL_MODE_VALID_RAM_ENTRY.
pub const DL_MODE_VALID_RAM_ENTRY: u32 = 1 << 5;
/// DL_CONFIG_ENCRY_MODE_SEL.
pub const DL_CONFIG_ENCRY_MODE_SEL: u32 = 1 << 6;
/// DL_MODE_NEED_RSP — every RAM region download expects a response.
pub const DL_MODE_NEED_RSP: u32 = 1 << 31;

use crate::image::{F_ENCRYPT, F_ENCRY_MODE, F_KEY_IDX};

/// Derive the init_download mode from a region's feature bits, matching
/// `mt76_connac_mcu_gen_dl_mode` for connac2/3 (the MT6639 case): plain
/// regions get NEED_RSP only; encrypted regions add ENCRYPT|RESET_SEC_IV,
/// the key index, and (bit 4) the encryption-mode selector.
pub fn dl_mode_from_feature(feature_set: u8, is_wa: bool, is_connac23: bool) -> u32 {
    let mut ret = 0u32;
    if feature_set & F_ENCRYPT != 0 {
        ret |= DL_MODE_ENCRYPT | DL_MODE_RESET_SEC_IV;
    }
    if is_connac23 && feature_set & F_ENCRY_MODE != 0 {
        ret |= DL_CONFIG_ENCRY_MODE_SEL;
    }
    ret |= (feature_set & F_KEY_IDX) as u32; // bits [2:1] -> [2:1]
    ret |= DL_MODE_NEED_RSP;
    if is_wa {
        ret |= DL_MODE_WORKING_PDA_CR4;
    }
    ret
}

// ---------------------------------------------------------------------------
// Host->MCU plain command header (64 bytes; protocol.md §2)
// ---------------------------------------------------------------------------

/// Encode the 64-byte plain MCU command header.
///
/// `q_idx` is the queue index programmed into txd[0] bits [31:25] (0x20 for
/// WM commands); `pkt_fmt` is 2. `pq_id` = (port<<15)|(q<<10), typically
/// 0x8000 (port 1, q 0x20).
#[allow(clippy::too_many_arguments)]
pub fn encode_plain_header(
    bytes: u16,
    q_idx: u8,
    pq_id: u16,
    cid: u8,
    set_query: u8,
    seq: u8,
    uc_d2b0_rev: u8,
    ext_cid: u8,
    s2d_index: u8,
    ext_cid_ack: u8,
) -> [u8; 64] {
    let mut h = [0u8; 64];
    // txd[0]: bytes | pkt_fmt<<23 | q_idx<<25
    let txd0 = bytes as u32 | 2u32 << 23 | (q_idx as u32) << 25;
    h[0..4].copy_from_slice(&txd0.to_le_bytes());
    // txd[1]: 0x00010000 (PCIe header format CMD)
    h[4..8].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[32..34].copy_from_slice(&bytes.to_le_bytes());
    h[34..36].copy_from_slice(&pq_id.to_le_bytes());
    h[36] = cid;
    h[37] = MCU_PKT_ID;
    h[38] = set_query;
    h[39] = seq;
    h[40] = uc_d2b0_rev;
    h[41] = ext_cid;
    h[42] = s2d_index;
    h[43] = ext_cid_ack;
    h
}

/// Query flag for `set_query` (plain header byte 38).
pub const SQ_QUERY: u8 = 1;
/// Set flag for `set_query` (plain header byte 38).
pub const SQ_SET: u8 = 2;

// ---------------------------------------------------------------------------
// MCU->host rxd frame (44-byte header; protocol.md §3)
// ---------------------------------------------------------------------------

/// Parsed MCU->host response/event frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rxd<'a> {
    /// Payload length field (header bytes 32..34).
    pub len: u16,
    /// pkt_type_id (header 34..36).
    pub pkt_type_id: u16,
    /// Command/event id (header 36).
    pub eid: u8,
    /// Sequence (header 37) — must echo the request seq.
    pub seq: u8,
    /// Option (header 38).
    pub option: u8,
    /// Extended eid (header 40).
    pub ext_eid: u8,
    /// s2d index (header 43): 0 H2N, 1 C2N, 2 H2C, 3 H2N+H2C.
    pub s2d_index: u8,
    /// TLV payload after the 44-byte header.
    pub payload: &'a [u8],
}

/// Header size of an MCU->host frame on this stack.
pub const RXD_HDR_LEN: usize = 44;

/// Parse an MCU->host rxd frame.
pub fn parse_rxd(b: &[u8]) -> Option<Rxd<'_>> {
    if b.len() < RXD_HDR_LEN {
        return None;
    }
    Some(Rxd {
        len: u16::from_le_bytes([b[32], b[33]]),
        pkt_type_id: u16::from_le_bytes([b[34], b[35]]),
        eid: b[36],
        seq: b[37],
        option: b[38],
        ext_eid: b[40],
        s2d_index: b[43],
        payload: &b[RXD_HDR_LEN..],
    })
}

/// Patch-semaphore / patch-finish status enum (response payload byte at
/// offset 40 — the driver skips `sizeof(rxd)-4`, so this lands at payload
/// index 0 of the 44-byte frame... transcribed from protocol.md §3).
pub const SEM_NOT_DL_FAIL: u8 = 0;
/// IS_DL — semaphore already held.
pub const SEM_IS_DL: u8 = 1;
/// NOT_DL_SEM_SUCCESS — semaphore acquired.
pub const SEM_NOT_DL_SUCCESS: u8 = 2;
/// REL_SEM_SUCCESS — semaphore released.
pub const SEM_REL_SUCCESS: u8 = 3;

/// Iterate `{le16 tag, le16 len}` TLVs (len includes the 4-byte header).
pub fn tlv_iter<'a>(payload: &'a [u8]) -> TlvIter<'a> {
    TlvIter { payload }
}

/// TLV iterator over an rxd payload.
pub struct TlvIter<'a> {
    payload: &'a [u8],
}

impl<'a> Iterator for TlvIter<'a> {
    type Item = (u16, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        if self.payload.len() < 4 {
            return None;
        }
        let tag = u16::from_le_bytes([self.payload[0], self.payload[1]]);
        let len = u16::from_le_bytes([self.payload[2], self.payload[3]]) as usize;
        if len < 4 || len > self.payload.len() {
            return None;
        }
        let (val, tail) = self.payload[4..len].split_at(len - 4);
        self.payload = tail;
        Some((tag, val))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dl_mode_plain_region() {
        // A plaintext override region (feature 0x20): NEED_RSP only.
        let m = dl_mode_from_feature(0x20, false, true);
        assert_eq!(m, DL_MODE_NEED_RSP);
    }

    #[test]
    fn dl_mode_encrypted_region() {
        // Vendor WM region (feature 0x21 = ENCRYPT|OVERRIDE, key 0):
        // ENCRYPT|RESET_SEC_IV|NEED_RSP.
        let m = dl_mode_from_feature(0x21, false, true);
        assert_eq!(m, DL_MODE_ENCRYPT | DL_MODE_RESET_SEC_IV | DL_MODE_NEED_RSP);
    }

    #[test]
    fn dl_mode_key_idx_and_wa() {
        // key idx 2 (bits [2:1] = 0b10 -> 0x4), WA mode adds CR4 bit.
        let m = dl_mode_from_feature(0x05 | 0b100, true, true);
        assert_eq!(
            m,
            DL_MODE_ENCRYPT
                | DL_MODE_RESET_SEC_IV
                | DL_MODE_NEED_RSP
                | DL_MODE_WORKING_PDA_CR4
                | 0b100
        );
    }

    #[test]
    fn plain_header_layout() {
        let h = encode_plain_header(
            0x123,
            0x20,
            0x8000,
            CMD_PATCH_SEM_CONTROL,
            SQ_QUERY,
            7,
            0,
            0,
            0,
            0,
        );
        // txd[0] = 0x123 | 2<<23 | 0x20<<25
        assert_eq!(
            u32::from_le_bytes(h[0..4].try_into().unwrap()),
            0x123 | (2 << 23) | (0x20 << 25)
        );
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 0x0001_0000);
        assert_eq!(u16::from_le_bytes(h[32..34].try_into().unwrap()), 0x123);
        assert_eq!(u16::from_le_bytes(h[34..36].try_into().unwrap()), 0x8000);
        assert_eq!(h[36], CMD_PATCH_SEM_CONTROL);
        assert_eq!(h[37], MCU_PKT_ID);
        assert_eq!(h[38], SQ_QUERY);
        assert_eq!(h[39], 7);
    }

    #[test]
    fn rxd_parse_and_tlv() {
        // Build a frame: 44-byte header + one TLV {tag=3, len=8, val 4 words}
        let mut b = vec![0u8; RXD_HDR_LEN + 8];
        b[32..34].copy_from_slice(&12u16.to_le_bytes()); // len
        b[36] = CMD_PATCH_SEM_CONTROL; // eid
        b[37] = 5; // seq
        b[43] = 0; // s2d H2N
        b[RXD_HDR_LEN] = 3; // tlv tag lo
        b[RXD_HDR_LEN + 1] = 0;
        b[RXD_HDR_LEN + 2] = 8; // tlv len lo (incl header)
        b[RXD_HDR_LEN + 3] = 0;
        b[RXD_HDR_LEN + 4..RXD_HDR_LEN + 8].copy_from_slice(&[SEM_NOT_DL_SUCCESS, 0, 0, 0]);
        let r = parse_rxd(&b).unwrap();
        assert_eq!(r.len, 12);
        assert_eq!(r.eid, CMD_PATCH_SEM_CONTROL);
        assert_eq!(r.seq, 5);
        let tv: Vec<_> = tlv_iter(r.payload).collect();
        assert_eq!(tv.len(), 1);
        assert_eq!(tv[0].0, 3);
        assert_eq!(tv[0].1, &[SEM_NOT_DL_SUCCESS, 0, 0, 0]);
        assert!(parse_rxd(&[0u8; 10]).is_none());
    }

    #[test]
    fn tlv_truncation_safe() {
        // len beyond payload -> iterator stops (no panic)
        let mut b = vec![0u8; 8];
        b[2] = 0xff; // len = 255 > payload
        assert_eq!(tlv_iter(&b).count(), 0);
        // len < 4 -> stops
        let b2 = [0u8, 0, 2, 0];
        assert_eq!(tlv_iter(&b2).count(), 0);
    }
}
