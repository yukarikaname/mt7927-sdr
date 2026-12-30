//! SCIF UART command channel (patch sec-1, `sys_patch_common_scif_uart.c`).
//!
//! Decoded offline from the decrypted sec-1 patch pages
//! (`0xe0020000-0xe00217ff`; the TX half is fully readable, the RX
//! parser lives at `0xe0021800+` beyond the dumped page). This module
//! holds the on-wire header layout, the firmware's non-reflected CRC16
//! (`0xe0021318`), the API id/queue constants, and the TX state-machine
//! values transcribed from `0xe00213c2` (enqueue), `0xe00215ac` (state
//! step) and `0xe0020f04` (TX engine). See `docs/protocol.md` §8.

// ---------------------------------------------------------------------------
// On-wire header (16 bytes, inline in each 28-byte queue slot at +0x08)
// ---------------------------------------------------------------------------

/// First header byte (magic) on every SCIF packet.
pub const SCIF_MAGIC: u8 = 0x44;
/// Fixed header size in bytes.
pub const SCIF_HDR_LEN: usize = 16;
/// CRC covers the first 12 header bytes (with the crc field zeroed).
pub const SCIF_CRC_LEN: usize = 12;
/// Constant value of the header `len` field (bytes 3..5 LE) set by the
/// enqueue path (`sb s8=7` at header+3, zero at header+4).
pub const SCIF_HDR_LEN_FIELD: u16 = 7;
/// Number of slots in the software TX queue (`rem ..., 0x15`).
pub const SCIF_QUEUE_DEPTH: u8 = 21;
/// Queue slot stride in bytes (`mul ..., 0x1c`).
pub const SCIF_SLOT_STRIDE: usize = 28;
/// Queue structure base (patch SRAM, sec-1 data): state u32 at `+0x00`,
/// TX/consumer index byte at `+0x21`, RX/enqueue index byte at `+0x22`,
/// 21 slots at `+0x24`, u16 seq counter at `+0x270`, u16 rx seq at
/// `+0x272`, signed halfword seq seed at `+0x18`.
pub const SCIF_RAM_BASE: u32 = 0xe002_64fc;
/// First queue slot address (slot = base + 0x24 + idx*0x1c).
pub const SCIF_SLOT_BASE: u32 = SCIF_RAM_BASE + 0x24;
/// Offset of the TX (consumer) index byte from `SCIF_RAM_BASE`.
pub const SCIF_OFF_TX_IDX: u32 = 0x21;
/// Offset of the RX (enqueue/producer) index byte from `SCIF_RAM_BASE`.
pub const SCIF_OFF_RX_IDX: u32 = 0x22;
/// Offset of the incrementing u16 seq counter from `SCIF_RAM_BASE`.
pub const SCIF_OFF_SEQ: u32 = 0x270;
/// Offset of the u16 expected RX seq from `SCIF_RAM_BASE`.
pub const SCIF_OFF_RX_SEQ: u32 = 0x272;
/// Header offset within a queue slot (slot bytes `+0x08..+0x18`).
pub const SCIF_SLOT_HDR_OFF: usize = 8;
/// Slot offset of the u16 byte-progress counter (zeroed at enqueue,
/// accumulated by the TX FIFO writer at `0xe00210f0`).
pub const SCIF_SLOT_PROGRESS_OFF: usize = 6;
/// Slot offset of the optional payload descriptor pointer (cmd 5,
/// cleared at enqueue, read by TX engine/callback).
pub const SCIF_SLOT_PAYLOAD_OFF: usize = 0x18;

// ---------------------------------------------------------------------------
// SCIF API ids (cmd field; `0xe00213c2` rejects api > 7)
// ---------------------------------------------------------------------------

/// API id 0: generic command (uses `SEQ_COUNTER`).
pub const SCIF_APID_0: u8 = 0;
/// API id 1: wake setup — sets queue state to 2, uses `SEQ_COUNTER`.
pub const SCIF_APID_1: u8 = 1;
/// API id 2: `cmd_wake` — uses signed seq at `+0x18`, state -> 3.
pub const SCIF_APID_2: u8 = 2;
/// API id 3: generic command (uses `SEQ_COUNTER`).
pub const SCIF_APID_3: u8 = 3;
/// API id 4: SLP/ack reply (arg=1) — signed seq at `+0x18`, state -> 6.
pub const SCIF_APID_4: u8 = 4;
/// API id 5: generic command with appended payload (TEI? 16-byte header
/// + up to 0xdc bytes per TX FIFO chunk); uses `SEQ_COUNTER`.
pub const SCIF_APID_5: u8 = 5;
/// API id 6: signed seq at `+0x18` (clear bit 1 == 4 branch).
pub const SCIF_APID_6: u8 = 6;
/// API id 7: generic command (uses `SEQ_COUNTER`).
pub const SCIF_APID_7: u8 = 7;
/// Highest valid SCIF API id.
pub const SCIF_APID_MAX: u8 = SCIF_APID_7;

/// Sequence-number source selected by the enqueue path (`0xe0021462`).
///
/// APIs 2, 4 and 6 take a signed halfword from queue offset `+0x18`
/// (advanced elsewhere by the power/wake handshake); the rest
/// post-increment the shared u16 counter at `+0x270`.
pub fn uses_counter_seq(api: u8) -> bool {
    !matches!(api, 2 | 4 | 6)
}

/// Queue state values stored at `SCIF_RAM_BASE + 0x00` (u32), observed
/// in the state machine at `0xe00215ac`.
pub const SCIF_STATE_UNINIT: u32 = 0;
/// Wake armed / ready state (API 1 and the wake step set state 2).
pub const SCIF_STATE_WAKE_READY: u32 = 2;
/// Wake request in flight (API 2 sets state 3); state step 3 waits for
/// the TX slot to drain, then enqueues API 4 (SLP ack) and moves to 6.
pub const SCIF_STATE_SLEEP_ARMED: u32 = 3;
/// SLP ack enqueued / TX advance state (API 4 sets state 6); the state
/// step advances the TX index and pumps the TX engine.
pub const SCIF_STATE_ACK_SENT: u32 = 6;

/// SCIF packet header (`docs/protocol.md` §8).
///
/// Wire layout (little-endian):
///
/// ```text
/// off  size  field
/// 0    1     magic = 0x44
/// 1    2     time  (low 16 bits of the tick getter)
/// 3    2     len   (constant 7 in every observed TX packet)
/// 5    1     reserved 0
/// 6    2     cmd   (API id 0..7)
/// 8    2     seq
/// 10   2     crc   (SCIF CRC16 over bytes 0..12, crc field zeroed)
/// 12   1     src
/// 13   1     dst
/// 14   2     msg
/// ```
///
/// Bytes 12..16 (`src`/`dst`/`msg`) are outside the CRC and zero in
/// packets built by the enqueue path; the TX engine only writes the
/// first 12 bytes for APIs other than 5 (16 bytes + appended payload
/// for API 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScifHeader {
    /// Low 16 bits of the source tick (`0x80c4ae` getter).
    pub time: u16,
    /// Header length field; constant 7 on all enqueue-path packets.
    pub len: u16,
    /// SCIF API id (0..7).
    pub cmd: u16,
    /// Sequence number.
    pub seq: u16,
    /// SCIF CRC16 over the first 12 bytes (with this field zero).
    pub crc: u16,
    /// Source participant id.
    pub src: u8,
    /// Destination participant id.
    pub dst: u8,
    /// Message nibble/word.
    pub msg: u16,
}

impl ScifHeader {
    /// Build a header with `len = SCIF_HDR_LEN_FIELD` and a zero CRC;
    /// call [`ScifHeader::encode`] to compute the CRC and serialize.
    pub fn new(time: u16, cmd: u16, seq: u16, src: u8, dst: u8, msg: u16) -> Self {
        Self {
            time,
            len: SCIF_HDR_LEN_FIELD,
            cmd,
            seq,
            crc: 0,
            src,
            dst,
            msg,
        }
    }

    /// Serialize to the 16-byte wire header, filling the CRC field.
    pub fn encode(&self) -> [u8; SCIF_HDR_LEN] {
        let mut b = [0u8; SCIF_HDR_LEN];
        b[0] = SCIF_MAGIC;
        b[1..3].copy_from_slice(&self.time.to_le_bytes());
        b[3..5].copy_from_slice(&self.len.to_le_bytes());
        b[6..8].copy_from_slice(&self.cmd.to_le_bytes());
        b[8..10].copy_from_slice(&self.seq.to_le_bytes());
        // CRC field stays zero while the CRC is computed.
        b[12] = self.src;
        b[13] = self.dst;
        b[14..16].copy_from_slice(&self.msg.to_le_bytes());
        let crc = scif_crc16(&b[..SCIF_CRC_LEN]);
        b[10..12].copy_from_slice(&crc.to_le_bytes());
        b
    }

    /// Parse a 16-byte header without validating the CRC (the RX
    /// parser checks it separately: "checksum check fail").
    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < SCIF_HDR_LEN || buf[0] != SCIF_MAGIC {
            return None;
        }
        Some(Self {
            time: u16::from_le_bytes([buf[1], buf[2]]),
            len: u16::from_le_bytes([buf[3], buf[4]]),
            cmd: u16::from_le_bytes([buf[6], buf[7]]),
            seq: u16::from_le_bytes([buf[8], buf[9]]),
            crc: u16::from_le_bytes([buf[10], buf[11]]),
            src: buf[12],
            dst: buf[13],
            msg: u16::from_le_bytes([buf[14], buf[15]]),
        })
    }
}

/// SCIF CRC16 as implemented at `0xe0021318`.
///
/// Non-reflected, initial value `0xffff`, no final xor, custom
/// polynomial folded into the `x ^= x >> 4` / `(x << 5)` form:
///
/// ```text
/// for b in data:
///     x = ((crc >> 8) ^ b) & 0xff
///     x ^= x >> 4
///     crc = ((crc << 8) ^ x ^ ((x << 5) & 0xff)) & 0xffff
/// ```
///
/// Check value for `b"123456789"` is `0x7584` (not a standard named
/// CRC; matches the sec-1 routine exactly).
pub fn scif_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &byte in data {
        let x = ((crc >> 8) as u8) ^ byte;
        let t = x ^ (x >> 4);
        crc = (crc << 8) ^ (t as u16) ^ (((t as u16) << 5) & 0xff);
    }
    crc
}

/// True if the header in `buf` carries a valid CRC over its first 12
/// bytes (ignoring `src`/`dst`/`msg`, which are outside the CRC).
pub fn scif_crc_valid(buf: &[u8]) -> bool {
    if buf.len() < SCIF_HDR_LEN {
        return false;
    }
    let mut tmp = [0u8; SCIF_CRC_LEN];
    tmp.copy_from_slice(&buf[..SCIF_CRC_LEN]);
    tmp[10] = 0;
    tmp[11] = 0;
    let stored = u16::from_le_bytes([buf[10], buf[11]]);
    scif_crc16(&tmp) == stored
}

/// Advance a SCIF ring index modulo [`SCIF_QUEUE_DEPTH`].
pub fn next_slot_index(idx: u8) -> u8 {
    (idx + 1) % SCIF_QUEUE_DEPTH
}

/// RX validation failures matching the sec-1 parser log strings
/// (`invalid size of packet`, `checksum check fail`, `seq: exp/rel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifRxError {
    /// Buffer shorter than [`SCIF_HDR_LEN`] or `len` field outside the
    /// parser's accepted range (`invalid size of packet`).
    BadSize,
    /// Byte 0 is not [`SCIF_MAGIC`].
    BadMagic,
    /// Stored CRC does not match [`scif_crc16`] over bytes 0..12.
    BadCrc,
    /// Sequence mismatch; the parser compares against the expected RX
    /// counter at `SCIF_OFF_RX_SEQ`.
    BadSeq {
        /// Expected sequence number.
        expected: u16,
        /// Sequence number carried by the header.
        received: u16,
    },
}

/// Validate and parse an inbound SCIF header the way the patch RX
/// parser is expected to (strings at `0xe0021700-0xe00217ff`): size,
/// magic, CRC over the first 12 bytes, then sequence vs the expected
/// counter. The exact RX slot layout lives at `0xe0021800+` (not yet
/// dumped), so this validates only the decoded wire header contract.
pub fn validate_rx(buf: &[u8], expected_seq: u16) -> Result<ScifHeader, ScifRxError> {
    if buf.len() < SCIF_HDR_LEN {
        return Err(ScifRxError::BadSize);
    }
    if buf[0] != SCIF_MAGIC {
        return Err(ScifRxError::BadMagic);
    }
    let hdr = ScifHeader::decode(buf).ok_or(ScifRxError::BadSize)?;
    if hdr.len != SCIF_HDR_LEN_FIELD {
        return Err(ScifRxError::BadSize);
    }
    if !scif_crc_valid(buf) {
        return Err(ScifRxError::BadCrc);
    }
    if hdr.seq != expected_seq {
        return Err(ScifRxError::BadSeq {
            expected: expected_seq,
            received: hdr.seq,
        });
    }
    Ok(hdr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_check_value() {
        // Sec-1 CRC routine executed directly over "123456789".
        assert_eq!(scif_crc16(b"123456789"), 0x7584);
        // Empty input returns the seed unchanged.
        assert_eq!(scif_crc16(&[]), 0xffff);
    }

    #[test]
    fn crc_single_byte_magic() {
        // Hand-executed folding form for one byte 0x44 with seed 0xffff:
        // x = (0xffff>>8)^0x44 = 0xff^0x44 = 0xbb; t = 0xbb^(0xbb>>4)
        // = 0xbb^0x0b = 0xb0; (t<<5)&0xff = 0x1600&0xff = 0;
        // crc = (0xff00 ^ 0xb0 ^ 0) & 0xffff = 0xffb0.
        assert_eq!(scif_crc16(&[0x44]), 0xffb0);
    }

    #[test]
    fn header_roundtrip() {
        let h = ScifHeader::new(0x1234, SCIF_APID_2 as u16, 0xabcd, 0x11, 0x22, 0x3344);
        let b = h.encode();
        assert_eq!(b[0], 0x44);
        assert_eq!(&b[1..3], &0x1234u16.to_le_bytes());
        assert_eq!(&b[3..5], &7u16.to_le_bytes());
        assert_eq!(b[5], 0);
        assert_eq!(&b[6..8], &2u16.to_le_bytes());
        assert_eq!(&b[8..10], &0xabcdu16.to_le_bytes());
        assert_eq!(&b[12..14], &[0x11, 0x22]);
        assert_eq!(&b[14..16], &0x3344u16.to_le_bytes());
        assert!(scif_crc_valid(&b));
        let d = ScifHeader::decode(&b).unwrap();
        assert_eq!(d.cmd, 2);
        assert_eq!(d.seq, 0xabcd);
        assert_eq!(d.time, 0x1234);
        assert_eq!(d.src, 0x11);
        assert_eq!(d.dst, 0x22);
        assert_eq!(d.msg, 0x3344);
        assert_eq!(d.len, 7);
    }

    #[test]
    fn crc_ignores_tail_and_detects_corruption() {
        let h = ScifHeader::new(0x42, 5, 9, 0, 0, 0);
        let mut b = h.encode();
        // src/dst/msg are outside the CRC.
        b[12] = 0xaa;
        b[13] = 0xbb;
        b[14] = 0xcc;
        assert!(scif_crc_valid(&b));
        // Flipping a covered byte fails the check.
        b[1] ^= 1;
        assert!(!scif_crc_valid(&b));
    }

    #[test]
    fn decode_rejects_short_and_bad_magic() {
        assert!(ScifHeader::decode(&[0u8; 15]).is_none());
        let mut b = ScifHeader::new(0, 0, 0, 0, 0, 0).encode();
        b[0] = 0x43;
        assert!(ScifHeader::decode(&b).is_none());
        assert!(!scif_crc_valid(&b[..8]));
    }

    #[test]
    fn rx_validation_paths() {
        let b = ScifHeader::new(0x77, SCIF_APID_4 as u16, 0x12, 0, 0, 0).encode();
        assert_eq!(validate_rx(&b, 0x12).unwrap().cmd, 4);
        assert_eq!(validate_rx(&b[..8], 0x12), Err(ScifRxError::BadSize));
        let mut bad = b;
        bad[0] = 0;
        assert_eq!(validate_rx(&bad, 0x12), Err(ScifRxError::BadMagic));
        let mut bad = b;
        bad[1] ^= 0x40;
        assert_eq!(validate_rx(&bad, 0x12), Err(ScifRxError::BadCrc));
        let mut bad = b;
        bad[3] = 6; // len field != 7
        assert_eq!(validate_rx(&bad, 0x12), Err(ScifRxError::BadSize));
        assert_eq!(
            validate_rx(&b, 0x13),
            Err(ScifRxError::BadSeq {
                expected: 0x13,
                received: 0x12
            })
        );
    }

    #[test]
    fn seq_source_and_ring() {
        for api in [0, 1, 3, 5, 7] {
            assert!(uses_counter_seq(api));
        }
        for api in [2, 4, 6] {
            assert!(!uses_counter_seq(api));
        }
        assert_eq!(next_slot_index(0), 1);
        assert_eq!(next_slot_index(20), 0);
        assert_eq!(SCIF_SLOT_BASE, SCIF_RAM_BASE + 0x24);
    }
}
