//! mt7927-fwproto — host-side core of the MT7927/MT6639 open firmware.
//!
//! Three modules:
//!
//! - [`image`]: the connac2 RAM-image file format (region data || marker ||
//!   region table || trailer), decoded from the vendor `WIFI_RAM_CODE_MT6639_2_1.bin`
//!   and the mt76 `mt76_connac2_fw_trailer`/`_fw_region` structs. Parse and
//!   build are exact inverses for everything the driver reads.
//! - [`cmd`]: host<->MCU framing constants and codecs (plain MCU command
//!   headers, MCU->host rxd parsing, download-mode derivation), transcribed
//!   from docs/protocol.md and the vendor driver (local analysis
//!   material in the gitignored `research/` tree).
//! - [`scif`]: the patch-internal SCIF UART command channel (16-byte
//!   header, custom CRC16, API ids, queue/state constants), transcribed
//!   from the decrypted patch sec-1 pages (docs/protocol.md §8).
//!
//! The on-chip responder itself lives in `firmware/wm0/` (no_std,
//! riscv32imac); this crate is plain std so `cargo test` covers it on the
//! host.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod cmd;
pub mod image;
pub mod scif;
