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
/// Resetting state (fw74 RX decode): the message-intake handler at
/// `0xe0022718` drops everything in this state ("message enqueue during
/// resetting. drop.").
pub const SCIF_STATE_RESETTING: u32 = 5;

// ---------------------------------------------------------------------------
// RX-side structures (fw74 dump 0xe0021800-0xe00237ff, docs/protocol.md §8.6)
// ---------------------------------------------------------------------------

/// RX staging buffer (0x110 B) immediately after the TX queue structure
/// (which ends at SCIF_RAM_BASE + 0x277). u16 `+0` = ready flag (1 =
/// packet ready), u16 `+2` = packet size (max 0x40), body from `+4`.
pub const SCIF_RX_BUF: u32 = 0xe002_6774;
/// RX staging buffer length in bytes.
pub const SCIF_RX_BUF_LEN: usize = 0x110;
/// Maximum RX packet size accepted by the intake size check (`0xe00226c6`).
pub const SCIF_RX_MAX_SIZE: u16 = 0x40;
/// WF message pool base: 20 entries x 0x50 B (end 0xe00279a8); u16 in-use
/// flag at entry `+0`; allocation scan `0xe0022680`, clear `0xe00227fc`.
pub const SCIF_MSG_POOL: u32 = 0xe002_7368;
/// Message pool entry count (scan gives up at index 0x13).
pub const SCIF_MSG_POOL_ENTRIES: u32 = 20;
/// Message pool entry stride in bytes.
pub const SCIF_MSG_ENTRY_STRIDE: u32 = 0x50;
/// RX-side init (`0xe00227fc`): clears the pool, zeroes the counter word
/// at `0xe00264f8`, and repoints the feature API-2 gp slot to the intake
/// handler `0xe0022718`.
pub const SCIF_RX_INIT_ADDR: u32 = 0xe002_27fc;
/// Message-intake handler installed at gp-0x12464 by the RX-side init.
pub const SCIF_MSG_INTAKE_ADDR: u32 = 0xe002_2718;
/// WF-side SCIF message dispatcher (`scif_uart_wf_dispatch_scif_msg`).
pub const SCIF_WF_DISPATCH_ADDR: u32 = 0xe002_25de;
/// `scif_uart_ccif_callback` — the CCIF link-state callback (§8.12):
/// ctl_state 2 -> queue state 1 (the patch SCIF init trigger wm0 must
/// emulate); ctl_state 3 -> `scif_uart_reset(1)`.
pub const SCIF_CCIF_CALLBACK_ADDR: u32 = 0xe002_0ae6;
/// `scif_uart_reset` (notify) — logs `[scif] reset(): notify:%d
/// ctl_state:%d state:%d otherOn:%d`, checks queue state 4, calls the
/// gp-0x12190 hook when armed.
pub const SCIF_RESET_NOTIFY_ADDR: u32 = 0xe002_074e;
/// `scif_uart_close` (~reset-helper region).
pub const SCIF_CLOSE_ADDR: u32 = 0xe002_058c;
/// Close/reset queue state (first seen in `scif_uart_reset`'s state==4
/// check; full state set {0,1,2,3,4,5,6}).
pub const SCIF_STATE_CLOSED: u32 = 4;
/// RX context struct (parse_next_packet, §8.12): RX state at ctx+4.
pub const SCIF_RXCTX_OFF_STATE: u32 = 4;
/// RX context struct: received CRC u16 at ctx+0x13 (LE); scratch words
/// at ctx+0x1a and ctx+0xc.
pub const SCIF_RXCTX_OFF_CRC: u32 = 0x13;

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

/// Build a 16-byte TX frame the way the enqueue/TX path does: magic
/// `0x44`, `time` LE, len field [`SCIF_HDR_LEN_FIELD`], reserved 0, `cmd`
/// LE, `seq` LE, CRC16 over bytes 0..12 (crc field zeroed during the
/// computation), then src/dst/msg (zero). The TX engine only pushes the
/// first 12 bytes for APIs other than 5.
pub fn scif_build_tx_frame(
    time: u16,
    cmd: u16,
    seq: u16,
    src: u8,
    dst: u8,
    msg: u16,
) -> [u8; SCIF_HDR_LEN] {
    let mut b = [0u8; SCIF_HDR_LEN];
    b[0] = SCIF_MAGIC;
    b[1..3].copy_from_slice(&time.to_le_bytes());
    b[3..5].copy_from_slice(&SCIF_HDR_LEN_FIELD.to_le_bytes());
    b[5] = 0;
    b[6..8].copy_from_slice(&cmd.to_le_bytes());
    b[8..10].copy_from_slice(&seq.to_le_bytes());
    // bytes 10..12 (crc) stay zero during the computation
    b[12] = src;
    b[13] = dst;
    b[14..16].copy_from_slice(&msg.to_le_bytes());
    let crc = scif_crc16(&b[..SCIF_CRC_LEN]);
    b[10..12].copy_from_slice(&crc.to_le_bytes());
    b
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

// ---------------------------------------------------------------------------
// Host-side SCIF responder/state-machine model
// ---------------------------------------------------------------------------

/// Feature-API dispatcher address exported by patch sec-1 (`0xe0020a9e`).
pub const SCIF_FEATURE_DISPATCH_ADDR: u32 = 0xe002_0a9e;
/// Internal SCIF init routine called by feature API 0 (`0xe002099c`).
pub const SCIF_INIT_INTERNAL_ADDR: u32 = 0xe002_099c;
/// gp-relative slot offsets patched by `_scif_init_internal`.
pub const SCIF_GP_API3_HANDLER_OFF: u32 = 0x12460;
/// gp-relative slot offset for feature API 2 handler.
pub const SCIF_GP_API2_HANDLER_OFF: u32 = 0x12464;
/// gp-relative slot offset for the SCIF FIFO writer hook.
pub const SCIF_GP_FIFO_WRITER_OFF: u32 = 0x122fc;
/// gp-relative slot offset for the SCIF LISR logger hook.
pub const SCIF_GP_LISR_LOGGER_OFF: u32 = 0x122e4;
/// Feature API 3 handler target after init (`0xe0020182`).
pub const SCIF_API3_HANDLER_ADDR: u32 = 0xe002_0182;
/// Feature API 2 handler target after init. fw73's static decode
/// predicted `0xe00201a0`, but fw79's live call shows the init
/// installs the RX message-intake handler `0xe0022718` (§8.15).
pub const SCIF_API2_HANDLER_ADDR: u32 = 0xe002_2718;
/// Patch-owned FIFO writer target after init (`0xe00200b0`).
pub const SCIF_FIFO_WRITER_ADDR: u32 = 0xe002_00b0;
/// Patch-owned LISR logger target after init (`0xe002015e`).
pub const SCIF_LISR_LOGGER_ADDR: u32 = 0xe002_015e;

/// SCIF transport register addresses (decoded from sec-1, docs/protocol.md §8).
pub const SCIF_REG_IRQMSK: u32 = 0x7c08_f02c;
/// TX FIFO free-space field lives at `SCIF_REG_FIFO_SPACE[23:16]`.
pub const SCIF_REG_FIFO_SPACE: u32 = 0x7c08_f048;
/// TX FIFO write portal.
pub const SCIF_REG_TX_FIFO: u32 = 0x7c08_f054;
/// SCIF status register (bit 5 cleared during wake setup).
pub const SCIF_REG_STATUS: u32 = 0x7c08_f05c;
/// MCR register probed by the cmd 2/6 workaround.
pub const SCIF_REG_MCR: u32 = 0x7c08_e010;
/// Control register with bit 30 handling / wake setup.
pub const SCIF_REG_CTRL: u32 = 0x7c08_f040;
/// Control state; TX callback requires value 2.
pub const SCIF_REG_CTL_STATE: u32 = 0x7c05_b150;
/// Peer-power register (`otherOn` is bit 9).
pub const SCIF_REG_PEER_POWER: u32 = 0x7001_3014;
/// First wake register (`|= 0xff00` during wake setup).
pub const SCIF_REG_WAKE_A: u32 = 0x7c08_f014;
/// Second wake register (`|= 0xff00` during wake setup).
pub const SCIF_REG_WAKE_B: u32 = 0x7c08_f044;

/// Registers from the fw74 RX register table (`0xe002256c-0xe00225a0`),
/// roles inferred (RX FIFO portal/status/control family).
/// RX-family register 1 (table slot 0).
pub const SCIF_REG_RX_A: u32 = 0x7c08_f070;
/// RX-family register 2 (table slot 1).
pub const SCIF_REG_RX_B: u32 = 0x7c08_f074;
/// RX-family register 3 (table slot 2).
pub const SCIF_REG_RX_C: u32 = 0x7c08_f078;
/// RX-side control/irq register (table slot 3).
pub const SCIF_REG_RX_CTL: u32 = 0x7c08_f018;
/// MCR neighbour register 1 (table slot 7).
pub const SCIF_REG_MCR_ALT_A: u32 = 0x7c08_e068;
/// MCR neighbour register 2 (table slot 8).
pub const SCIF_REG_MCR_ALT_B: u32 = 0x7c08_e06c;

// fw75 live findings: the 0x7c08f000 block is four SCIF channel
// sub-blocks, stride 0x40, two types (A at 0xf000/0xf080, B at
// 0xf040/0xf0c0); the patch table maps onto type A ch0 (wake at +0x14)
// and type B ch1 (wake +0x04, TX portal +0x14, word counter +0x18, RX
// status +0x30/+0x34/+0x38).
/// Channel sub-block stride in the `0x7c08f000` block (fw75).
pub const SCIF_CH_STRIDE: u32 = 0x40;
/// Type B ch1 TX word counter (`0x7c08f058`): counted the 4 fw75 frame
/// words 0 -> 4.
pub const SCIF_REG_TX_CNT: u32 = 0x7c08_f058;
/// Type B ch1 RX status register 1 (`0x7c08f070`, the fw74 table's
/// RX-A): a status/latch (0x00ff00ff baseline), NOT a data portal — it
/// reacted to TX activity (fw75).
pub const SCIF_REG_RX_STATUS: u32 = 0x7c08_f070;
/// Type B ch1 RX status register 3 (`0x7c08f078`): took the TX word
/// count (0x00ff0000 -> 4, fw75).
pub const SCIF_REG_RX_STATUS3: u32 = 0x7c08_f078;
/// Peer-power register bit 9 = otherOn (link peer powered; fw75 read
/// 0x300 at 0x70013014).
pub const SCIF_PEER_OTHERON_BIT: u32 = 9;

/// The patch's global-pointer base = vendor RAM region-1 base
/// (docs/protocol.md §8.14): derived from the fw57 ULM2 dump — the
/// stock FIFO-writer hook value 0x00813c6a at ULM2 0x02200504 plus the
/// slot offset 0x122fc. wm0 must set gp here before calling patch code.
pub const SCIF_GP_BASE: u32 = 0x0221_2800;
/// Absolute address of the FIFO-writer hook slot (gp-0x122fc).
pub const SCIF_SLOT_FIFO_WRITER: u32 = SCIF_GP_BASE - 0x122fc;
/// Absolute address of the logger hook slot (gp-0x121c0).
pub const SCIF_SLOT_LOGGER: u32 = SCIF_GP_BASE - 0x121c0;
/// Absolute address of the LISR-logger hook slot (gp-0x122e4).
pub const SCIF_SLOT_LISR_LOGGER: u32 = SCIF_GP_BASE - 0x122e4;
/// Absolute address of the API-3 handler slot (gp-0x12460).
pub const SCIF_SLOT_API3: u32 = SCIF_GP_BASE - 0x12460;
/// Absolute address of the API-2 handler slot (gp-0x12464).
pub const SCIF_SLOT_API2: u32 = SCIF_GP_BASE - 0x12464;
/// Stock ROM FIFO-writer default under wm0 (patch dormant).
pub const SCIF_STOCK_FIFO_WRITER: u32 = 0x0081_3c6a;
/// The notify hook slot gp-0x12190 (absolute) — `_scif_init_internal`
/// calls it with (0x5014, 0x11111111); stock = ROM `0x81d412`, the
/// 12-byte-record ring enqueuer that wakes the MCU (§8.16).
pub const SCIF_SLOT_NOTIFY: u32 = SCIF_GP_BASE - 0x12190;
/// ROM no-op stub (the standard "disarm a hook" value).
pub const SCIF_ROM_NOOP: u32 = 0x0080_eb6e;
/// The notify ring base-pointer slot (gp-0xa2b8; ROM-initialized to
/// 0x0220baf4 under fw57).
pub const SCIF_SLOT_NOTIFY_RING_BASE: u32 = SCIF_GP_BASE - 0xa2b8;
/// The notify ring index slot (gp-0xa2a4; 0x23 under fw57).
pub const SCIF_SLOT_NOTIFY_RING_IDX: u32 = SCIF_GP_BASE - 0xa2a4;
/// The notify ring flag slot (gp-0xa2bc; 0 under fw57).
pub const SCIF_SLOT_NOTIFY_RING_FLAG: u32 = SCIF_GP_BASE - 0xa2bc;
/// `_scif_init_internal`'s indirect-write pointer slot (sec-1 data,
/// uninitialized under wm0 — init does `sh zero, 0(ptr)` through it).
pub const SCIF_INIT_POINTER_SLOT: u32 = 0xe002_4038;

/// The four gp hooks installed by `_scif_init_internal`:
/// `(gp-relative offset, patched target address)`.
pub const SCIF_INIT_HOOKS: [(u32, u32); 4] = [
    (SCIF_GP_API3_HANDLER_OFF, SCIF_API3_HANDLER_ADDR),
    (SCIF_GP_API2_HANDLER_OFF, SCIF_API2_HANDLER_ADDR),
    (SCIF_GP_FIFO_WRITER_OFF, SCIF_FIFO_WRITER_ADDR),
    (SCIF_GP_LISR_LOGGER_OFF, SCIF_LISR_LOGGER_ADDR),
];

/// Queue-state mirror of [`SCIF_STATE_UNINIT`] etc. for the host model.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ScifSlotModel {
    pending: u32,
    progress: u16,
    header: [u8; SCIF_HDR_LEN],
    payload: Option<Vec<u8>>,
}

impl Default for ScifSlotModel {
    fn default() -> Self {
        Self {
            pending: 0,
            progress: 0,
            header: [0; SCIF_HDR_LEN],
            payload: None,
        }
    }
}

/// Queue enqueue errors (see `0xe00213c2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifEnqueueError {
    /// API id above [`SCIF_APID_MAX`] (`invalid api:%d`).
    InvalidApi(u8),
    /// Slot at the enqueue index is still pending (`tx_queue_full`).
    QueueFull,
}

/// Wake-step failures (`0xe00215ac` arg 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifWakeError {
    /// cmd_wake is only allowed when queue state is 1 or 2.
    Ignored {
        /// Current queue state.
        state: u32,
    },
    /// The enqueue ring is full.
    QueueFull,
}

/// Sleep/ack-step failures (`0xe00215ac` arg 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifSleepError {
    /// The sleep step requires queue state 3.
    NotArmed {
        /// Current queue state.
        state: u32,
    },
    /// The slot at the TX index is still pending (`dropping slp cmd`).
    TxBusy {
        /// TX index whose slot is pending.
        slot: u8,
    },
    /// The enqueue ring is full.
    QueueFull,
}

/// Outcome of one TX-engine call (`0xe0020f04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifTxOutcome {
    /// No pending slot at the TX index.
    Empty,
    /// ctl_state is not 2 and no bypass applies (`Tx pending`).
    PendingCtlState {
        /// Observed ctl_state.
        ctl_state: u32,
    },
    /// The cmd 2/6 zero-length/FIFO-empty/MCR workaround accepted the packet.
    Workaround {
        /// Slot completed by the workaround.
        slot: u8,
        /// Command id.
        cmd: u16,
    },
    /// Header (and one cmd 5 payload chunk, if any) pushed to the TX FIFO.
    Sent {
        /// Slot index.
        slot: u8,
        /// Command id.
        cmd: u16,
        /// Sequence number.
        seq: u16,
        /// Bytes pushed to the FIFO in this call.
        bytes: usize,
        /// Accumulated slot progress after the push.
        progress: u16,
    },
}

/// Outcome of one TX-callback call (`0xe00211aa`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifTxCallbackOutcome {
    /// TX callback requires ctl_state == 2.
    WrongCtlState(u32),
    /// No pending slot at the TX index.
    Empty,
    /// The slot is still in progress.
    Pending {
        /// Bytes pushed so far.
        progress: u16,
        /// Completion threshold (`len + 4`, i.e. 11 for len=7).
        threshold: u16,
    },
    /// Slot completed and the TX index advanced.
    Completed {
        /// Completed slot.
        slot: u8,
        /// Command id.
        cmd: u16,
        /// Sequence number.
        seq: u16,
        /// Whether the next TX slot is already pending.
        next_pending: bool,
    },
}

/// RX dispatch result after header validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifRxDisposition {
    /// Frame accepted for dispatch.
    Accepted(ScifHeader),
    /// Valid `cmd_wake` ignored because queue state was not 1/2.
    IgnoredWake {
        /// Current queue state.
        state: u32,
    },
}

/// Timers armed by the TX engine (0 disarmed; reference values are 100/300 ms).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScifTimers {
    /// TX/ack timeout timer (300 ms in the engine).
    pub tx_ack_ms: u16,
    /// Idle/retry timer (100 ms in the engine).
    pub idle_ms: u16,
}

/// One WF message-pool entry (fw74 decode §8.6): 0x50 B in firmware, the
/// decoded fields modelled here. Pool base `SCIF_MSG_POOL`, 20 entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScifMsgEntry {
    /// u16 in-use flag at entry `+0` (0 = free).
    pub in_use: u16,
    /// u16 at `+2` — packet size for intake (max [`SCIF_RX_MAX_SIZE`]).
    pub w2: u16,
    /// u16 at `+4` — intake requires `< 2` (else "cache full").
    pub w4: u16,
    /// u32 at `+8` — message type; `2` triggers the wf_dispatch special
    /// path (free + RX-buffer clear).
    pub w8: u32,
    /// u16 at `+12` — read on the type-2 dispatch path.
    pub w12: u16,
}

/// Outcome of the message-intake handler `0xe0022718` (feature API-2 under
/// the RX-side init).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScifIntakeOutcome {
    /// Queue state was 5 ("resetting") — entry flag cleared, dropped.
    DroppedResetting,
    /// `w2` above [`SCIF_RX_MAX_SIZE`] (`[W] pkt size %d, > %d`).
    RejectedSize,
    /// `w4 >= 2` (`[W] drop due to cache full:%d`).
    RejectedCache,
    /// Accepted; the `0xe00264f4+4` "current" counter was bumped.
    Accepted,
}

/// Result of [`ScifResponder::wf_dispatch`] on a type-2 message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScifDispatchResult {
    /// u16 read from entry `+4`.
    pub w4: u16,
    /// u16 read from entry `+12`.
    pub w12: u16,
}

/// Host-side model of the patch SCIF responder (TX queue, wake/sleep state
/// machine, TX engine/callback, RX validation/seq accounting).
///
/// This mirrors the decoded behavior in `docs/protocol.md` §8 (TX half from
/// fw71/fw73, RX half from the fw74 dump) and is meant to drive offline
/// tests and the future wm0 bring-up. It does not touch hardware; the RX
/// FIFO register roles (`0x7c08f070/074/078`) are inferred, not proven.
#[derive(Debug, Clone)]
pub struct ScifResponder {
    state: u32,
    seq_seed: i16,
    wake_arg: u8,
    tx_idx: u8,
    enqueue_idx: u8,
    slots: [ScifSlotModel; SCIF_QUEUE_DEPTH as usize],
    seq_counter: u16,
    expected_rx_seq: u16,
    ctl_state: u32,
    free_space: u16,
    mcr: u32,
    status: u32,
    ctrl: u32,
    wake_reg_a: u32,
    wake_reg_b: u32,
    aux: [u8; 10],
    tx_fifo: Vec<u8>,
    timers: ScifTimers,
    // --- RX side (fw74 decode) ---
    rx_buf: [u8; SCIF_RX_BUF_LEN],
    msg_pool: [ScifMsgEntry; SCIF_MSG_POOL_ENTRIES as usize],
    alloc_count: u16,
    current_count: u16,
    api2_intake: Option<u32>,
    rx_regs: [u32; 6],
}

impl Default for ScifResponder {
    fn default() -> Self {
        Self::new()
    }
}

impl ScifResponder {
    /// Fresh, uninitialized responder (queue state 0, TX callback disabled).
    pub fn new() -> Self {
        Self {
            state: SCIF_STATE_UNINIT,
            seq_seed: 0,
            wake_arg: 0,
            tx_idx: 0,
            enqueue_idx: 0,
            slots: core::array::from_fn(|_| ScifSlotModel::default()),
            seq_counter: 0,
            expected_rx_seq: 0,
            ctl_state: 0,
            free_space: 0xffff,
            mcr: 0,
            status: 0x20,
            ctrl: 1 << 30,
            wake_reg_a: 0,
            wake_reg_b: 0,
            aux: [0; 10],
            tx_fifo: Vec::new(),
            timers: ScifTimers::default(),
            rx_buf: [0; SCIF_RX_BUF_LEN],
            msg_pool: core::array::from_fn(|_| ScifMsgEntry::default()),
            alloc_count: 0,
            current_count: 0,
            api2_intake: None,
            rx_regs: [0; 6],
        }
    }

    /// Replicate `_scif_init_internal` (`0xe002099c`): only when the queue
    /// is uninitialized, set state 1, indices/counters to zero, install the
    /// gp hook table (returned as [`SCIF_INIT_HOOKS`]), and clear control
    /// bit 30. Returns true when this call performed initialization.
    pub fn init_internal(&mut self) -> bool {
        if self.state != SCIF_STATE_UNINIT {
            return false;
        }
        self.state = 1;
        self.tx_idx = 0;
        self.enqueue_idx = 0;
        self.seq_counter = 0;
        self.expected_rx_seq = 0;
        self.seq_seed = 0;
        self.wake_arg = 0;
        self.aux = [0; 10];
        for s in &mut self.slots {
            *s = ScifSlotModel::default();
        }
        self.ctrl &= !(1 << 30);
        true
    }

    /// Queue state word.
    pub fn state(&self) -> u32 {
        self.state
    }
    /// Current TX (consumer) index.
    pub fn tx_index(&self) -> u8 {
        self.tx_idx
    }
    /// Current RX/enqueue (producer) index.
    pub fn enqueue_index(&self) -> u8 {
        self.enqueue_idx
    }
    /// Shared incrementing sequence counter.
    pub fn seq_counter(&self) -> u16 {
        self.seq_counter
    }
    /// Expected inbound RX sequence number.
    pub fn expected_rx_seq(&self) -> u16 {
        self.expected_rx_seq
    }
    /// Set ctl_state (2 enables the TX callback and normal engine path).
    pub fn set_ctl_state(&mut self, v: u32) {
        self.ctl_state = v;
    }
    /// Set the FIFO free-space field (used by the workaround condition).
    pub fn set_free_space(&mut self, v: u16) {
        self.free_space = v;
    }
    /// Set MCR (used by the workaround condition).
    pub fn set_mcr(&mut self, v: u32) {
        self.mcr = v;
    }
    /// Set the signed `+0x18` sequence seed used by APIs 2/4/6.
    pub fn set_seq_seed(&mut self, v: i16) {
        self.seq_seed = v;
    }
    /// Set the wake-arg byte at `+0x20`.
    pub fn set_wake_arg(&mut self, v: u8) {
        self.wake_arg = v;
    }
    /// Access a slot's pending flag.
    pub fn slot_pending(&self, idx: u8) -> bool {
        self.slots[idx as usize].pending != 0
    }
    /// Access a slot's byte progress.
    pub fn slot_progress(&self, idx: u8) -> u16 {
        self.slots[idx as usize].progress
    }
    /// Decode a slot's stored header (if it has one).
    pub fn slot_header(&self, idx: u8) -> Option<ScifHeader> {
        ScifHeader::decode(&self.slots[idx as usize].header)
    }
    /// Currently armed timers.
    pub fn timers(&self) -> ScifTimers {
        self.timers
    }
    /// Wake register A value after wake setup.
    pub fn wake_reg_a(&self) -> u32 {
        self.wake_reg_a
    }
    /// Wake register B value after wake setup.
    pub fn wake_reg_b(&self) -> u32 {
        self.wake_reg_b
    }
    /// Drain bytes pushed to the modeled TX FIFO.
    pub fn take_tx_bytes(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.tx_fifo)
    }

    /// Enqueue one packet (`0xe00213c2`). Returns the slot index.
    ///
    /// APIs 0/1/3/5/7 take and post-increment `+0x270`; APIs 2/4/6 use the
    /// signed halfword at `+0x18` as-is. API 1 sets queue state 2. API 5
    /// stores the optional payload bytes for chunked TX after the 16-byte
    /// header.
    pub fn enqueue(
        &mut self,
        api: u8,
        time: u16,
        payload: Option<&[u8]>,
    ) -> Result<u8, ScifEnqueueError> {
        if api > SCIF_APID_MAX {
            return Err(ScifEnqueueError::InvalidApi(api));
        }
        let idx = self.enqueue_idx;
        if self.slots[idx as usize].pending != 0 {
            self.expected_rx_seq = 0;
            return Err(ScifEnqueueError::QueueFull);
        }
        let seq = if uses_counter_seq(api) {
            let s = self.seq_counter;
            self.seq_counter = self.seq_counter.wrapping_add(1);
            s
        } else {
            self.seq_seed as u16
        };
        let hdr = ScifHeader::new(time, api as u16, seq, 0, 0, 0);
        self.slots[idx as usize] = ScifSlotModel {
            pending: 1,
            progress: 0,
            header: hdr.encode(),
            payload: payload.map(|p| p.to_vec()),
        };
        if api == SCIF_APID_1 {
            self.state = SCIF_STATE_WAKE_READY;
        }
        self.enqueue_idx = next_slot_index(idx);
        Ok(idx)
    }

    /// State-machine wake step (`0xe00215ac` arg 1): allowed in states 1/2;
    /// ORs `0xff00` into both wake registers, enqueues API 2 (`cmd_wake`),
    /// moves state to 3, clears bit 5 of the status register and the
    /// 10-byte aux block.
    pub fn wake(&mut self, time: u16) -> Result<u8, ScifWakeError> {
        if self.state != 1 && self.state != SCIF_STATE_WAKE_READY {
            return Err(ScifWakeError::Ignored { state: self.state });
        }
        let _ = self.wake_arg; // passed to ROM hook 0x80c61c in firmware
        self.wake_reg_a |= 0xff00;
        self.wake_reg_b |= 0xff00;
        self.status &= !(1 << 5);
        let idx = self
            .enqueue(SCIF_APID_2, time, None)
            .map_err(|_| ScifWakeError::QueueFull)?;
        self.state = SCIF_STATE_SLEEP_ARMED;
        self.aux = [0; 10];
        Ok(idx)
    }

    /// State-machine sleep/ack step (`0xe00215ac` arg 3): requires state 3
    /// and an empty slot at the TX index, then enqueues API 4 (SLP ack),
    /// moves state to 6 and resets the expected RX sequence to zero.
    pub fn sleep(&mut self, time: u16) -> Result<u8, ScifSleepError> {
        if self.state != SCIF_STATE_SLEEP_ARMED {
            return Err(ScifSleepError::NotArmed { state: self.state });
        }
        if self.slots[self.tx_idx as usize].pending != 0 {
            return Err(ScifSleepError::TxBusy { slot: self.tx_idx });
        }
        let idx = self
            .enqueue(SCIF_APID_4, time, None)
            .map_err(|_| ScifSleepError::QueueFull)?;
        self.state = SCIF_STATE_ACK_SENT;
        self.expected_rx_seq = 0;
        Ok(idx)
    }

    /// One TX-engine step (`0xe0020f04`). Pushes a 12-byte header (16 bytes
    /// for API 5) and, for API 5, at most `0xdc` payload bytes per call.
    pub fn tx_engine(&mut self) -> ScifTxOutcome {
        let idx = self.tx_idx;
        if self.slots[idx as usize].pending == 0 {
            return ScifTxOutcome::Empty;
        }
        let hdr = self.slots[idx as usize].header;
        let Some(hdr) = ScifHeader::decode(&hdr) else {
            return ScifTxOutcome::Empty;
        };
        let cmd = hdr.cmd;
        if self.ctl_state != 2
            && self.state != SCIF_STATE_SLEEP_ARMED
            && cmd != SCIF_APID_1 as u16
            && cmd != SCIF_APID_4 as u16
        {
            return ScifTxOutcome::PendingCtlState {
                ctl_state: self.ctl_state,
            };
        }
        let progress = self.slots[idx as usize].progress;
        if (cmd == SCIF_APID_2 as u16 || cmd == SCIF_APID_6 as u16)
            && progress == 12
            && self.free_space == 0
            && self.mcr != 0
        {
            self.slots[idx as usize] = ScifSlotModel::default();
            self.tx_idx = next_slot_index(idx);
            self.timers.tx_ack_ms = 0;
            return ScifTxOutcome::Workaround { slot: idx, cmd };
        }
        let mut pushed = 0usize;
        if progress == 0 {
            let hdr_len = if cmd == SCIF_APID_5 as u16 {
                SCIF_HDR_LEN
            } else {
                12
            };
            self.tx_fifo
                .extend_from_slice(&self.slots[idx as usize].header[..hdr_len]);
            self.slots[idx as usize].progress = self.slots[idx as usize]
                .progress
                .wrapping_add(hdr_len as u16);
            pushed += hdr_len;
        }
        if cmd == SCIF_APID_5 as u16 {
            let cur = self.slots[idx as usize].progress;
            if cur >= 16 {
                if let Some(payload) = self.slots[idx as usize].payload.clone() {
                    let off = (cur - 16) as usize;
                    if off < payload.len() {
                        let chunk = (payload.len() - off).min(0xdc);
                        self.tx_fifo.extend_from_slice(&payload[off..off + chunk]);
                        self.slots[idx as usize].progress = cur.wrapping_add(chunk as u16);
                        pushed += chunk;
                    }
                }
            }
        }
        self.free_space = self.free_space.saturating_sub(pushed as u16);
        self.timers.tx_ack_ms = 300;
        self.timers.idle_ms = 100;
        ScifTxOutcome::Sent {
            slot: idx,
            cmd,
            seq: hdr.seq,
            bytes: pushed,
            progress: self.slots[idx as usize].progress,
        }
    }

    /// One TX-callback step (`0xe00211aa`): requires ctl_state 2; completes
    /// the slot when progress reached `header.len + 4`, clears it, advances
    /// the TX index and reports whether the next slot is already pending.
    pub fn tx_callback(&mut self) -> ScifTxCallbackOutcome {
        if self.ctl_state != 2 {
            return ScifTxCallbackOutcome::WrongCtlState(self.ctl_state);
        }
        let idx = self.tx_idx;
        if self.slots[idx as usize].pending == 0 {
            return ScifTxCallbackOutcome::Empty;
        }
        let hdr_bytes = self.slots[idx as usize].header;
        let hdr =
            ScifHeader::decode(&hdr_bytes).unwrap_or_else(|| ScifHeader::new(0, 0, 0, 0, 0, 0));
        let threshold = hdr.len.wrapping_add(4);
        let progress = self.slots[idx as usize].progress;
        if progress < threshold {
            return ScifTxCallbackOutcome::Pending {
                progress,
                threshold,
            };
        }
        self.slots[idx as usize] = ScifSlotModel::default();
        self.tx_idx = next_slot_index(idx);
        let next_pending = self.slots[self.tx_idx as usize].pending != 0;
        if !next_pending {
            self.timers.idle_ms = 100;
        }
        ScifTxCallbackOutcome::Completed {
            slot: idx,
            cmd: hdr.cmd,
            seq: hdr.seq,
            next_pending,
        }
    }

    /// Validate an inbound frame and advance the expected RX sequence on
    /// success. A valid `cmd_wake` (cmd 2) is ignored unless queue state is
    /// 1 or 2 (mirrors `[scif][w] ignore cmd_wake. sta:0x%x`).
    pub fn rx_frame(&mut self, buf: &[u8]) -> Result<ScifRxDisposition, ScifRxError> {
        let hdr = validate_rx(buf, self.expected_rx_seq)?;
        self.expected_rx_seq = self.expected_rx_seq.wrapping_add(1);
        if hdr.cmd == SCIF_APID_2 as u16 && self.state != 1 && self.state != 2 {
            return Ok(ScifRxDisposition::IgnoredWake { state: self.state });
        }
        Ok(ScifRxDisposition::Accepted(hdr))
    }

    // -------------------------------------------------------------------------
    // RX side (fw74 decode, docs/protocol.md §8.6)
    // -------------------------------------------------------------------------

    /// Replicate the RX-side init `0xe00227fc`: clear the 20-entry message
    /// pool, zero the allocation counter (`0xe00264f8+8`), and repoint the
    /// feature API-2 gp slot to the message-intake handler
    /// [`SCIF_MSG_INTAKE_ADDR`]. Returns the installed handler address.
    pub fn rx_init(&mut self) -> u32 {
        self.msg_pool = core::array::from_fn(|_| ScifMsgEntry::default());
        self.alloc_count = 0;
        self.current_count = 0;
        self.api2_intake = Some(SCIF_MSG_INTAKE_ADDR);
        SCIF_MSG_INTAKE_ADDR
    }

    /// Address installed into the feature API-2 slot by [`Self::rx_init`]
    /// (None before the RX init runs).
    pub fn api2_handler(&self) -> Option<u32> {
        self.api2_intake
    }

    /// Message-pool allocation scan `0xe0022680`: first entry with a zero
    /// in-use flag, bumping the allocation counter; None when all 20 are
    /// taken.
    pub fn msg_alloc(&mut self) -> Option<u32> {
        for (i, e) in self.msg_pool.iter().enumerate() {
            if e.in_use == 0 {
                self.msg_pool[i].in_use = 1;
                self.alloc_count = self.alloc_count.wrapping_add(1);
                return Some(i as u32);
            }
        }
        None
    }

    /// Direct pool access (test/inspection).
    pub fn msg_entry(&self, idx: u32) -> Option<&ScifMsgEntry> {
        self.msg_pool.get(idx as usize)
    }

    /// Overwrite a pool entry (test/inspection).
    pub fn msg_pool_set(&mut self, idx: u32, e: ScifMsgEntry) -> bool {
        match self.msg_pool.get_mut(idx as usize) {
            Some(slot) => {
                *slot = e;
                true
            }
            None => false,
        }
    }

    /// Allocation counter (`0xe00264f8+8`).
    pub fn alloc_count(&self) -> u16 {
        self.alloc_count
    }
    /// "current" counter (`0xe00264f4+4`), logged by `current/total[%d/%d]`.
    pub fn current_count(&self) -> u16 {
        self.current_count
    }

    /// Message intake `0xe0022718` on pool entry `idx`: queue state 5
    /// ("resetting") drops everything; otherwise the size check applies
    /// (`w2 <= 0x40`, `w4 < 2`).
    pub fn msg_intake(&mut self, idx: u32) -> Option<ScifIntakeOutcome> {
        let e = self.msg_pool.get_mut(idx as usize)?;
        if self.state == SCIF_STATE_RESETTING {
            e.in_use = 0;
            return Some(ScifIntakeOutcome::DroppedResetting);
        }
        if e.w2 > SCIF_RX_MAX_SIZE {
            return Some(ScifIntakeOutcome::RejectedSize);
        }
        if e.w4 >= 2 {
            return Some(ScifIntakeOutcome::RejectedCache);
        }
        self.current_count = self.current_count.wrapping_add(1);
        Some(ScifIntakeOutcome::Accepted)
    }

    /// Force the queue state (test hook for state 5 / "resetting", which
    /// the firmware sets during reset — the wake/sleep steps never reach
    /// it).
    pub fn force_state(&mut self, v: u32) {
        self.state = v;
    }

    /// `scif_uart_wf_dispatch_scif_msg` `0xe00225de`: on a type-2 message
    /// (`w8 == 2`) read `w4`/`w12`, free the entry, and clear the RX
    /// staging buffer; other types only clear the staging buffer.
    pub fn wf_dispatch(&mut self, idx: u32) -> Option<ScifDispatchResult> {
        let e = self.msg_pool.get_mut(idx as usize)?;
        let out = if e.w8 == 2 {
            let r = ScifDispatchResult {
                w4: e.w4,
                w12: e.w12,
            };
            e.in_use = 0;
            Some(r)
        } else {
            None
        };
        self.rx_clear_buf();
        out
    }

    /// Stage an inbound packet into the RX buffer model (`0xe0026774`):
    /// u16 size at `+2`, body from `+4`, ready flag (`+0`) set to 1.
    /// Returns false when the body exceeds [`SCIF_RX_MAX_SIZE`].
    pub fn rx_push(&mut self, body: &[u8]) -> bool {
        if body.len() > SCIF_RX_MAX_SIZE as usize {
            return false;
        }
        self.rx_buf = [0; SCIF_RX_BUF_LEN];
        self.rx_buf[0..2].copy_from_slice(&1u16.to_le_bytes());
        self.rx_buf[2..4].copy_from_slice(&(body.len() as u16).to_le_bytes());
        self.rx_buf[4..4 + body.len()].copy_from_slice(body);
        true
    }

    /// RX staging-buffer ready flag (u16 at `SCIF_RX_BUF+0`).
    pub fn rx_flag(&self) -> u16 {
        u16::from_le_bytes([self.rx_buf[0], self.rx_buf[1]])
    }
    /// RX staging-buffer size (u16 at `SCIF_RX_BUF+2`).
    pub fn rx_size(&self) -> u16 {
        u16::from_le_bytes([self.rx_buf[2], self.rx_buf[3]])
    }
    /// RX staging-buffer body view (from `+4`, `rx_size()` bytes).
    pub fn rx_body(&self) -> &[u8] {
        let n = self.rx_size() as usize;
        &self.rx_buf[4..4 + n.min(SCIF_RX_BUF_LEN - 4)]
    }

    /// Clear the RX staging buffer (the wf_dispatch tail loop).
    pub fn rx_clear_buf(&mut self) {
        self.rx_buf = [0; SCIF_RX_BUF_LEN];
    }

    /// Mirror of one of the six RX-table registers
    /// (`0x7c08f070/074/078`, `0x7c08f018`, `0x7c08e068/06c`); roles are
    /// inferred (RX FIFO portal/status/control family), so this is a
    /// plain read/write mirror for future live comparison.
    pub fn rx_reg(&self, addr: u32) -> Option<u32> {
        let i = rx_reg_index(addr)?;
        Some(self.rx_regs[i])
    }
    /// See [`Self::rx_reg`].
    pub fn set_rx_reg(&mut self, addr: u32, v: u32) -> bool {
        match rx_reg_index(addr) {
            Some(i) => {
                self.rx_regs[i] = v;
                true
            }
            None => false,
        }
    }
}

/// Index of an RX-table register address within the modelled set.
fn rx_reg_index(addr: u32) -> Option<usize> {
    match addr {
        SCIF_REG_RX_A => Some(0),
        SCIF_REG_RX_B => Some(1),
        SCIF_REG_RX_C => Some(2),
        SCIF_REG_RX_CTL => Some(3),
        SCIF_REG_MCR_ALT_A => Some(4),
        SCIF_REG_MCR_ALT_B => Some(5),
        _ => None,
    }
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
    fn responder_init_and_hooks() {
        let mut r = ScifResponder::new();
        assert_eq!(r.state(), SCIF_STATE_UNINIT);
        assert_eq!(r.tx_index(), 0);
        assert_eq!(r.enqueue_index(), 0);
        assert!(r.init_internal());
        assert_eq!(r.state(), 1);
        assert!(!r.init_internal(), "second init must be a no-op");
        assert_eq!(r.seq_counter(), 0);
        assert_eq!(r.expected_rx_seq(), 0);
        // gp hook table installed by _scif_init_internal.
        assert_eq!(SCIF_INIT_HOOKS.len(), 4);
        assert_eq!(
            SCIF_INIT_HOOKS[0],
            (SCIF_GP_API3_HANDLER_OFF, SCIF_API3_HANDLER_ADDR)
        );
        assert_eq!(
            SCIF_INIT_HOOKS[1],
            (SCIF_GP_API2_HANDLER_OFF, SCIF_API2_HANDLER_ADDR)
        );
        assert_eq!(
            SCIF_INIT_HOOKS[2],
            (SCIF_GP_FIFO_WRITER_OFF, SCIF_FIFO_WRITER_ADDR)
        );
        assert_eq!(
            SCIF_INIT_HOOKS[3],
            (SCIF_GP_LISR_LOGGER_OFF, SCIF_LISR_LOGGER_ADDR)
        );
    }

    #[test]
    fn responder_enqueue_seq_sources_and_queue_full() {
        let mut r = ScifResponder::new();
        r.init_internal();
        r.set_seq_seed(-1234);

        // Counter APIs consume and post-increment +0x270.
        assert_eq!(r.enqueue(SCIF_APID_0, 0x11, None).unwrap(), 0);
        assert_eq!(r.enqueue(SCIF_APID_1, 0x12, None).unwrap(), 1);
        assert_eq!(r.state(), SCIF_STATE_WAKE_READY);
        assert_eq!(r.enqueue(SCIF_APID_3, 0x13, None).unwrap(), 2);
        assert_eq!(r.enqueue(SCIF_APID_5, 0x14, None).unwrap(), 3);
        assert_eq!(r.enqueue(SCIF_APID_7, 0x15, None).unwrap(), 4);
        assert_eq!(r.seq_counter(), 5);
        assert_eq!(r.slot_header(0).unwrap().seq, 0);
        assert_eq!(r.slot_header(1).unwrap().seq, 1);
        assert_eq!(r.slot_header(3).unwrap().seq, 3);
        assert_eq!(r.slot_header(4).unwrap().seq, 4);

        // Signed-seq APIs reuse +0x18 without touching the counter.
        assert_eq!(r.enqueue(SCIF_APID_2, 0x16, None).unwrap(), 5);
        assert_eq!(r.enqueue(SCIF_APID_4, 0x17, None).unwrap(), 6);
        assert_eq!(r.enqueue(SCIF_APID_6, 0x18, None).unwrap(), 7);
        let seed = (-1234i16) as u16;
        assert_eq!(r.slot_header(5).unwrap().seq, seed);
        assert_eq!(r.slot_header(6).unwrap().seq, seed);
        assert_eq!(r.slot_header(7).unwrap().seq, seed);
        assert_eq!(r.seq_counter(), 5);

        assert_eq!(r.enqueue(8, 0, None), Err(ScifEnqueueError::InvalidApi(8)));

        // Fill the remaining 13 slots; the 22nd enqueue is queue-full and
        // resets the expected RX seq.
        for i in 8..SCIF_QUEUE_DEPTH as u32 {
            assert_eq!(
                r.enqueue(SCIF_APID_0, 0x20 + i as u16, None).unwrap(),
                i as u8
            );
        }
        assert_eq!(r.enqueue_index(), 0);
        assert_eq!(r.expected_rx_seq(), 0);
        assert_eq!(
            r.enqueue(SCIF_APID_0, 0x99, None),
            Err(ScifEnqueueError::QueueFull)
        );
        assert!(r.slot_pending(0));
        assert!(r.slot_pending(20));
    }

    #[test]
    fn responder_wake_tx_sleep_flow() {
        let mut r = ScifResponder::new();
        r.init_internal();
        r.set_seq_seed(0x0042);
        r.set_ctl_state(2);

        // Wake from state 1: registers |= 0xff00, status bit5 cleared,
        // API 2 enqueued, state -> 3.
        let wake_slot = r.wake(0x100).unwrap();
        assert_eq!(wake_slot, 0);
        assert_eq!(r.state(), SCIF_STATE_SLEEP_ARMED);
        assert_eq!(r.wake_reg_a(), 0xff00);
        assert_eq!(r.wake_reg_b(), 0xff00);
        assert_eq!(r.slot_header(0).unwrap().cmd, SCIF_APID_2 as u16);
        assert_eq!(r.slot_header(0).unwrap().seq, 0x0042);
        // A second wake is ignored outside state 1/2.
        assert_eq!(r.wake(0x101), Err(ScifWakeError::Ignored { state: 3 }));

        // Engine pushes the first 12 header bytes; callback completes the
        // slot (progress 12 >= len+4 = 11) and advances the TX index.
        assert_eq!(
            r.tx_engine(),
            ScifTxOutcome::Sent {
                slot: 0,
                cmd: 2,
                seq: 0x0042,
                bytes: 12,
                progress: 12
            }
        );
        assert_eq!(r.slot_progress(0), 12);
        assert_eq!(r.timers().tx_ack_ms, 300);
        assert_eq!(r.timers().idle_ms, 100);
        let wire = r.take_tx_bytes();
        assert_eq!(wire.len(), 12);
        let hdr = r.slot_header(0).unwrap();
        assert_eq!(wire[..], hdr.encode()[..12]);
        let mut full = [0u8; SCIF_HDR_LEN];
        full[..SCIF_CRC_LEN].copy_from_slice(&wire);
        assert!(scif_crc_valid(&full));
        assert_eq!((hdr.cmd, hdr.seq, hdr.time), (2, 0x0042, 0x100));
        assert!(r.take_tx_bytes().is_empty());

        assert_eq!(
            r.tx_callback(),
            ScifTxCallbackOutcome::Completed {
                slot: 0,
                cmd: 2,
                seq: 0x0042,
                next_pending: false
            }
        );
        assert_eq!(r.tx_index(), 1);
        assert!(!r.slot_pending(0));
        assert_eq!(r.tx_engine(), ScifTxOutcome::Empty);

        // Sleep step requires state 3 and a free TX slot; enqueues API 4,
        // moves to state 6 and zeroes expected RX seq.
        // Advance expected RX seq with one valid frame before sleep.
        let frame = ScifHeader::new(1, SCIF_APID_0 as u16, 0, 0, 0, 0).encode();
        r.rx_frame(&frame).unwrap();
        assert_eq!(r.expected_rx_seq(), 1);
        let slp_slot = r.sleep(0x102).unwrap();
        assert_eq!(slp_slot, 1);
        assert_eq!(r.state(), SCIF_STATE_ACK_SENT);
        assert_eq!(r.expected_rx_seq(), 0);
        assert_eq!(r.slot_header(1).unwrap().cmd, SCIF_APID_4 as u16);
        assert_eq!(r.slot_header(1).unwrap().seq, 0x0042);
        assert_eq!(r.sleep(0x103), Err(ScifSleepError::NotArmed { state: 6 }));
    }

    #[test]
    fn responder_sleep_tx_busy_and_ctl_gate() {
        let mut r = ScifResponder::new();
        r.init_internal();
        // Enqueue an API 0 packet while not initialized for ctl_state 2.
        r.enqueue(SCIF_APID_0, 0x20, None).unwrap();
        assert_eq!(r.state(), 1);
        assert_eq!(
            r.tx_engine(),
            ScifTxOutcome::PendingCtlState { ctl_state: 0 }
        );
        // Move to state 3 (wake) while slot 0 is pending at tx_idx 0.
        r.set_ctl_state(2);
        assert_eq!(r.wake(0x21).unwrap(), 1);
        assert_eq!(r.state(), SCIF_STATE_SLEEP_ARMED);
        assert_eq!(r.sleep(0x22), Err(ScifSleepError::TxBusy { slot: 0 }));
        // TX callback requires ctl_state == 2.
        r.set_ctl_state(1);
        assert_eq!(r.tx_callback(), ScifTxCallbackOutcome::WrongCtlState(1));
        // And engine still runs in state 3 even with ctl_state != 2.
        let out = r.tx_engine();
        assert!(matches!(
            out,
            ScifTxOutcome::Sent {
                slot: 0,
                cmd: 0,
                bytes: 12,
                ..
            }
        ));
    }

    #[test]
    fn responder_workaround_and_api5_payload() {
        // cmd 2/6 zero-length/FIFO-empty/MCR workaround completes the slot.
        let mut r = ScifResponder::new();
        r.init_internal();
        r.set_ctl_state(2);
        r.enqueue(SCIF_APID_2, 0x30, None).unwrap();
        r.set_free_space(0);
        r.set_mcr(0x1);
        // First engine call writes the 12-byte header (progress 12).
        assert!(matches!(
            r.tx_engine(),
            ScifTxOutcome::Sent { bytes: 12, .. }
        ));
        // Second call hits the workaround condition.
        assert_eq!(r.tx_engine(), ScifTxOutcome::Workaround { slot: 0, cmd: 2 });
        assert_eq!(r.tx_index(), 1);
        assert!(!r.slot_pending(0));
        assert_eq!(r.timers().tx_ack_ms, 0);

        // API 5 pushes the 16-byte header plus at most 0xdc payload bytes
        // per engine call.
        let mut r = ScifResponder::new();
        r.init_internal();
        r.set_ctl_state(2);
        let payload = vec![0xabu8; 0x100];
        r.enqueue(SCIF_APID_5, 0x40, Some(&payload)).unwrap();
        assert_eq!(
            r.tx_engine(),
            ScifTxOutcome::Sent {
                slot: 0,
                cmd: 5,
                seq: 0,
                bytes: 16 + 0xdc,
                progress: 16 + 0xdc_u16
            }
        );
        let first = r.take_tx_bytes();
        assert_eq!(first.len(), 16 + 0xdc);
        assert_eq!(&first[..16], &r.slot_header(0).unwrap().encode());
        assert!(first[16..].iter().all(|&b| b == 0xab));
        assert_eq!(
            r.tx_engine(),
            ScifTxOutcome::Sent {
                slot: 0,
                cmd: 5,
                seq: 0,
                bytes: 0x24,
                progress: 16 + 0x100
            }
        );
        assert_eq!(r.take_tx_bytes().len(), 0x24);
        // Exhausted payload: no more bytes, progress unchanged.
        assert_eq!(
            r.tx_engine(),
            ScifTxOutcome::Sent {
                slot: 0,
                cmd: 5,
                seq: 0,
                bytes: 0,
                progress: 16 + 0x100
            }
        );
    }

    #[test]
    fn responder_rx_validation_and_wake_disposition() {
        let mut r = ScifResponder::new();
        r.init_internal();
        r.set_seq_seed(0);

        let frame = ScifHeader::new(0x55, SCIF_APID_0 as u16, 0, 0, 0, 0).encode();
        assert_eq!(
            r.rx_frame(&frame),
            Ok(ScifRxDisposition::Accepted(
                ScifHeader::decode(&frame).unwrap()
            ))
        );
        assert_eq!(r.expected_rx_seq(), 1);
        // Duplicate/misordered seq is rejected without advancing.
        assert_eq!(
            r.rx_frame(&frame),
            Err(ScifRxError::BadSeq {
                expected: 1,
                received: 0
            })
        );
        assert_eq!(r.expected_rx_seq(), 1);
        // Corrupt frame rejected.
        let mut bad = frame;
        bad[1] ^= 0x10;
        assert_eq!(r.rx_frame(&bad), Err(ScifRxError::BadCrc));
        assert_eq!(r.expected_rx_seq(), 1);

        // cmd_wake while state == 1 is accepted and advances seq.
        let wake = ScifHeader::new(0x56, SCIF_APID_2 as u16, 1, 0, 0, 0).encode();
        assert!(matches!(
            r.rx_frame(&wake),
            Ok(ScifRxDisposition::Accepted(_))
        ));
        assert_eq!(r.expected_rx_seq(), 2);

        // Move to state 6: a valid cmd_wake is ignored (seq still advances,
        // per the RX parser order to be confirmed by the fw74 dump).
        r.wake(0x57).unwrap(); // state 3
        r.set_ctl_state(2);
        r.tx_engine();
        r.tx_callback();
        r.sleep(0x58).unwrap(); // state 6
                                // sleep() zeroed expected_rx_seq, so the next valid frame is seq 0.
        let wake2 = ScifHeader::new(0x59, SCIF_APID_2 as u16, 0, 0, 0, 0).encode();
        assert_eq!(
            r.rx_frame(&wake2),
            Ok(ScifRxDisposition::IgnoredWake { state: 6 })
        );
        assert_eq!(r.expected_rx_seq(), 1);
    }

    #[test]
    fn responder_rx_init_and_pool() {
        let mut r = ScifResponder::new();
        assert_eq!(r.api2_handler(), None);
        let handler = r.rx_init();
        assert_eq!(handler, SCIF_MSG_INTAKE_ADDR);
        assert_eq!(r.api2_handler(), Some(SCIF_MSG_INTAKE_ADDR));
        assert_eq!(r.alloc_count(), 0);
        assert_eq!(r.current_count(), 0);
        // 20 allocations fill the pool; the 21st fails.
        for i in 0..SCIF_MSG_POOL_ENTRIES {
            assert_eq!(r.msg_alloc(), Some(i));
        }
        assert_eq!(r.alloc_count(), SCIF_MSG_POOL_ENTRIES as u16);
        assert_eq!(r.msg_alloc(), None);
        // Freeing one slot (wf_dispatch type != 2 keeps in_use; intake in
        // state 5 clears it) makes the scan reuse it.
        r.force_state(SCIF_STATE_RESETTING);
        let e0 = r.msg_entry(0).unwrap();
        assert_eq!(e0.in_use, 1);
        assert_eq!(r.msg_intake(0), Some(ScifIntakeOutcome::DroppedResetting));
        assert_eq!(r.msg_entry(0).unwrap().in_use, 0);
        assert_eq!(r.msg_alloc(), Some(0));
    }

    #[test]
    fn responder_intake_size_checks() {
        let mut r = ScifResponder::new();
        r.init_internal(); // state 1
        let idx = r.msg_alloc().unwrap();
        // valid: w2 <= 0x40, w4 < 2
        {
            let e = r.msg_entry(idx).unwrap();
            assert_eq!(e.w2, 0);
            assert_eq!(e.w4, 0);
        }
        assert_eq!(r.msg_intake(idx), Some(ScifIntakeOutcome::Accepted));
        assert_eq!(r.current_count(), 1);
        // oversized
        let idx2 = r.msg_alloc().unwrap();
        r.msg_pool_set(
            idx2,
            ScifMsgEntry {
                in_use: 1,
                w2: SCIF_RX_MAX_SIZE + 1,
                w4: 0,
                w8: 0,
                w12: 0,
            },
        );
        assert_eq!(r.msg_intake(idx2), Some(ScifIntakeOutcome::RejectedSize));
        assert_eq!(r.current_count(), 1);
        // cache-full branch
        let idx3 = r.msg_alloc().unwrap();
        r.msg_pool_set(
            idx3,
            ScifMsgEntry {
                in_use: 1,
                w2: 0x10,
                w4: 2,
                w8: 0,
                w12: 0,
            },
        );
        assert_eq!(r.msg_intake(idx3), Some(ScifIntakeOutcome::RejectedCache));
        assert_eq!(r.current_count(), 1);
        // boundary: w2 == 0x40 exactly is accepted
        let idx4 = r.msg_alloc().unwrap();
        r.msg_pool_set(
            idx4,
            ScifMsgEntry {
                in_use: 1,
                w2: SCIF_RX_MAX_SIZE,
                w4: 1,
                w8: 0,
                w12: 0,
            },
        );
        assert_eq!(r.msg_intake(idx4), Some(ScifIntakeOutcome::Accepted));
        assert_eq!(r.current_count(), 2);
        // bad slot index
        assert_eq!(r.msg_intake(99), None);
    }

    #[test]
    fn responder_rx_staging_and_dispatch() {
        let mut r = ScifResponder::new();
        r.init_internal();
        // staging: flag/size/body roundtrip
        let body = [0x44u8, 1, 2, 3, 0xee];
        assert!(r.rx_push(&body));
        assert_eq!(r.rx_flag(), 1);
        assert_eq!(r.rx_size(), body.len() as u16);
        assert_eq!(r.rx_body(), &body);
        assert!(!r.rx_push(&[0u8; SCIF_RX_MAX_SIZE as usize + 1]));
        r.rx_clear_buf();
        assert_eq!(r.rx_flag(), 0);
        assert_eq!(r.rx_size(), 0);

        // pool entry type 2: dispatch frees it and clears staging
        let idx = r.msg_alloc().unwrap();
        r.msg_pool_set(
            idx,
            ScifMsgEntry {
                in_use: 1,
                w2: 0,
                w4: 0xbeef,
                w8: 2,
                w12: 0xcafe,
            },
        );
        r.rx_push(&body);
        let d = r.wf_dispatch(idx).unwrap();
        assert_eq!((d.w4, d.w12), (0xbeef, 0xcafe));
        assert_eq!(r.msg_entry(idx).unwrap().in_use, 0);
        assert_eq!(r.rx_flag(), 0);
        // the freed slot is reused by the next allocation
        let idx2 = r.msg_alloc().unwrap();
        assert_eq!(idx2, idx);
        // type != 2: no fields returned, entry stays, staging still cleared
        r.msg_pool_set(
            idx2,
            ScifMsgEntry {
                in_use: 1,
                w2: 0,
                w4: 1,
                w8: 7,
                w12: 2,
            },
        );
        r.rx_push(&body);
        assert_eq!(r.wf_dispatch(idx2), None);
        assert_eq!(r.msg_entry(idx2).unwrap().in_use, 1);
        assert_eq!(r.rx_flag(), 0);
        assert_eq!(r.msg_alloc().unwrap(), idx + 1); // next free slot
    }

    #[test]
    fn responder_rx_reg_mirror() {
        let mut r = ScifResponder::new();
        let regs = [
            SCIF_REG_RX_A,
            SCIF_REG_RX_B,
            SCIF_REG_RX_C,
            SCIF_REG_RX_CTL,
            SCIF_REG_MCR_ALT_A,
            SCIF_REG_MCR_ALT_B,
        ];
        for (i, &a) in regs.iter().enumerate() {
            assert_eq!(r.rx_reg(a), Some(0));
            assert!(r.set_rx_reg(a, 0x1111_0000 + i as u32));
            assert_eq!(r.rx_reg(a), Some(0x1111_0000 + i as u32));
        }
        assert_eq!(r.rx_reg(SCIF_REG_TX_FIFO), None);
        assert!(!r.set_rx_reg(0x1234_5678, 1));
    }

    #[test]
    fn tx_frame_builder_matches_header_codec() {
        let b = scif_build_tx_frame(0x1234, SCIF_APID_0 as u16, 7, 0, 0, 0);
        let h = ScifHeader::decode(&b).unwrap();
        assert_eq!(
            (h.time, h.cmd, h.seq, h.src, h.dst, h.msg),
            (0x1234, 0, 7, 0, 0, 0)
        );
        assert!(scif_crc_valid(&b));
        // The first 12 bytes are exactly what the TX engine pushes.
        let expect: [u8; 12] = [
            0x44, 0x34, 0x12, 0x07, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, b[10], b[11],
        ];
        assert_eq!(&b[..12], &expect);
        assert_eq!(
            u16::from_le_bytes([b[10], b[11]]),
            scif_crc16(&{
                let mut t = [0u8; 12];
                t.copy_from_slice(&b[..12]);
                t[10] = 0;
                t[11] = 0;
                t
            })
        );
        // Same construction as ScifHeader::encode for identical fields.
        let h2 = ScifHeader::new(0x1234, SCIF_APID_0 as u16, 7, 0, 0, 0);
        assert_eq!(b, h2.encode());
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
