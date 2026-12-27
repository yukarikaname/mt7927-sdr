# Firmware formats, ISA and ROM security

Vendor blobs are analysis inputs kept in gitignored `research/`; no vendor
machine code is committed. Parsers: `tools/parse_fw_image.py`,
`tools/parse_patch_image.py`, `tools/parse_bt_image.py`.

## Inputs

| File | Size | Build | SHA-256 (first 16) |
|:--|:--|:--|:--|
| `WIFI_RAM_CODE_MT6639_2_1.bin` | 1,596,792 | 2026-04-14 | `e841f5ed4fe547ff` |
| `WIFI_MT6639_PATCH_MCU_2_1_hdr.bin` | 297,120 | 2026-04-14 | `7a5aacf68ed8526c` |
| `BT_RAM_CODE_MT6639_2_1_hdr.bin` | 688,341 | 2025-06-06 | `669c5c99a0c59c85` |

Newer Windows-package builds (2026-10-21) have the same region layout and
section addresses with different payload ciphertexts. Region addresses,
sizes, order and feature flags were identical across three MT6639 builds
(2025-06, 2026-04, 2026-10); that layout is the download contract.

## RAM image (connac2 region format, little-endian)

```
[payload 0][payload 1]...[payload N-1]   contiguous from offset 0
[region entry 0]...[region entry N-1]    40 bytes each
[trailer]                                36 bytes at EOF
```

- Region entry: `decomp_crc, decomp_len, decomp_blk_sz, rsv[4], addr, len,
  feature_set, type, rsv1[14]` (LE).
- Trailer: `chip_id, eco_code, n_region, format_ver, format_flag, rsv[2],
  fw_ver[10], build_date[15], crc` (LE). MT6639: `chip_id=0x15`,
  `n_region=6`, `format_ver=0x02`, `format_flag=0x01`.
- MT6639 regions:

| # | addr | len | feature_set | flags |
|:--|:--|:--|:--|:--|
| 0 | `0x0091c000` | `0x3d10` | `0x21` | ENCRYPT, OVERRIDE_ADDR |
| 1 | `0x02212800` | `0x55fd0` | `0x01` | ENCRYPT |
| 2 | `0x00404000` | `0x7fd0` | `0x01` | ENCRYPT |
| 3 | `0xe0140000` | `0x4ffd0` | `0x01` | ENCRYPT |
| 4 | `0xe006c000` | `0xa87d0` | `0x01` | ENCRYPT |
| 5 | `0xe0114800` | `0x2b7d0` | `0x01` | ENCRYPT |

- Between payloads and region table sits a `#`-delimited plaintext
  metadata/release block (`CMD_VER:0001.0000.0000.0000`, 68 bytes for
  this build; build branch name `neptune`). The driver parses it at
  load time as release-info (`mt792x_get_offload_capability`), walking
  TLVs at `offset+16`; an image without a well-formed block can make the
  driver read past the buffer and oops (observed with early probe images).
- Every region payload ends in a PDA compensating word so the word LFSR
  (`state = (state>>1) ^ ((parity(state & 0x10921111))<<31) ^ word`)
  over the region returns 0. The loader rejects regions that fail this.
- Region 4 (`type=0x02`, `feature_set=0x40`, NON_DL) in MT7925 blobs is
  plaintext CLC (country/location) data; MT6639's six regions are all
  ENCRYPT.

## Patch image (connac2 patch format, big-endian headers)

```
[patch_hdr 96 B][sec 0 desc 64 B][sec 1 desc 64 B][section payloads at desc.offs]
```

- `hdr`: `build_date[16], platform[4], be32 hw_sw_ver, be32 patch_ver,
  be16 checksum, u16 rsv, desc{ be32 patch_ver, subsys, feature,
  n_region, crc; rsv[11] }`.
- `sec`: `be32 type, offs, size`, `info{ be32 addr, len, sec_key_idx,
  align_len; rsv[9] }`, `(type & 0xffff) == 2` (PATCH_SEC_TYPE_INFO).
- Vendor: sec0 at `0x00900000` len `0x11b80`, sec1 at `0xe0020000` len
  `0x36c40`, both `sec_key_idx = 0x01000000` (AES, key 0).
- Driver download mode comes from `sec_key_idx` bits 31:24:
  `0x00` = PLAIN (loaded as-is), `0x01` = AES, `0x02` = scramble.
- **Chip ack quirk:** `init_download` sends `PATCH_START_REQ` (`0x05`)
  only for addresses `0x900000` / `0xe0002800`; any other section address
  goes out as `TARGET_ADDRESS_LEN_REQ` (`0x01`), which the chip **never
  acknowledges** → timeout → init failure. Everything custom must ride
  at `0x900000` inside section 0.
- The driver does no payload validation on the patch (only the type
  check) and sends `check_crc=0` at `PATCH_FINISH_REQ`.

### Our rebuilt patch image

`tools/build_patch_image2.py --mode runtimepump`:

- Section 0 is changed to **PLAIN** (`sec_key_idx` bits 31:24 = 0) and
  carries the full vendor section-0 plaintext (`research/mt6639_patch_mcu_dec.bin`,
  runtime dump checksum-verified against the chip's decryption) with:
  - the registration triple at `0x2be4` re-encoded to point
    `[gp-0xa3a0]` at the stub (`0x913870`), using Andes `swgp`/`lwgp`
    custom instructions (see `tools/andesdec.py`),
  - section 0 length extended from `0x11b80` to cover the ULM gap
    (`0x911b80..0x91c000`, verified free): the pump blob at `0x911b80`,
    its stack/bss in the same gap, the stub at `0x913870`, zero padding.
  - descriptor 1 offset shifted accordingly; header/desc types retained;
    section 1 payload byte-identical to vendor.
- The stub (`build_gated_stub`, 56 instructions) is position-relative
  (branch offsets are `(target - pc)` in bytes; see quirks) and tail-jumps
  to `0x903d5e`. The pump (`pump-fw/`) executes the ops blob and returns
  via `a0=0`, restoring the caller's registers/CSRs.
- Selftest decodes the patched windows with `tools/rom_disasm.py --gp`
  and checks payload identity outside patched regions, card header
  fields, and stub branch targets.

## ISA

The MT7927 / MT6639 WiFi MCU is **RISC-V** (Andes AndeStar V5, core reported
as "N45"), not NDS32. The `FW_N9_RDY` register name is legacy. Evidence:
Black Hat Asia 2026 "Overkill" (CSR read `mvendorid` → AndesTech),
Nullcon Berlin 2025 per-generation taxonomy, mt7922-sdr NDS32 precedent
ends at the previous generation. We build `riscv32imac-unknown-none-elf`
(Rust, `no_std`) or assemble small encoders by hand. Andes custom-1
instructions used by the vendor patch: `lwgp` / `swgp` (GP-relative load/
store, 19-bit signed offset, opcode `0x2b`), `lbgp/lhgp` etc., and
2-byte `EXEC.IT` CoDense markers. `tools/andesdec.py` decodes them;
Ghidra's RISC-V decoder mislabels them as `saes32.*`.

## ROM security

- The ROM (0x800000..0x920000, executed bank 0; bank 1 near-mirror) is
  RISC-V AndeStar V5 code. It loads firmware blobs via WFDMA/FW_SCATTER;
  payloads are AES-encrypted at rest.
- **The FWDL decryption key is not software-reachable.** Exhaustive ROM
  scan, OTP slot dump/crack battery, and engine state show the decryption
  happens in the WFDMA/bus_sec hardware data path with a hardware-bound
  family key. The software-visible bus_sec engine (key window FIFO,
  commands `0x1c/0x1d/0x1e` at `0x80083xxx`) serves runtime session crypto
  used by vendor RAM firmware, not download. Consequence: vendor blobs
  cannot be decrypted offline; open images simply declare PLAIN (no
  `FW_FEATURE_SET_ENCRYPT`) and the ROM loads them unencrypted.
- OTP/eFuse controller `0x7c087000` has 16 slots, read-trigger semantics;
  none of the slots decrypt the vendor blobs.
- `tools/rom_disasm.py` disassembles RISC-V + Andes custom words (needs
  capstone); `tools/andesdec.py` implements the custom GP-load/store
  field extraction used by the patch builder.

## Bluetooth blob

Different container (see [bt.md](bt.md)): `BT_RAM_CODE_MT6639_2_1_hdr.bin`,
9 sections, only five downloaded to the BT core (`dlmodecrctype` byte 0 ==
`0x01`), all AES-type key 0. Build id: `t-neptune-trunk-PC_CE_NB_FALCON_FWDRV-…`.
