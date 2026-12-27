# Host↔MCU protocol

Transcribed from the open mt76 driver (Linux mainline; the local
analysis copy lives in the gitignored `research/` tree), plus
live observations. Chip context: MT7927 is connac3 (architecturally close
to MT7925); firmware blobs are named MT6639.

## 1. Transport: DMA rings

| Ring | Direction | Purpose | Prefetch |
|:--|:--|:--|:--|
| TX0 | host→MCU | WiFi data TX | `(0x0280, 4)` |
| TX15 | host→MCU | MCU WM commands | `(0x0180, 0x10)` |
| TX16 | host→MCU | firmware download | `(0x0140, 4)` |
| RX4 | MCU→host | WiFi data RX | `(0x0000, 8)` |
| RX6 | MCU→host | MCU WM responses/events | `(0x0080, 8)` |
| RX7 | MCU→host | management RX | `(0x0100, 4)` |

`MCU_CMD(FW_SCATTER)` goes to the FWDL ring (TX16), all other commands to
TX15. `FW_SCATTER` chunks are ≤ 4096 B on PCIe. Ring choice/MCU_CMD bits:
`id[7:0]`, `ext_id[15:8]`, `QUERY bit16`, `UNI bit17`, `CE bit18`,
`WA bit19`, `WM bit20`. Sequence numbers wrap 1..15 (skip 0).

## 2. Host→MCU framing

Every framed command starts with an 8-word hardware descriptor; only
DW0/DW1 are programmed:

- `txd[0]`: `bytes[15:0] | (pkt_fmt=2)<<23 | (q_idx=0x20)<<25`
- `txd[1]`: `0x00010000` on PCIe (header format CMD).

### UNI commands (48-byte header)

```
off  size  field
0    32    txd[8]
32   2     len = total_skb_len - 32
34   2     cid
36   1     rsv
37   1     pkt_type = 0xa0
38   1     frag_n
39   1     seq
40   2     checksum = 0
42   1     s2d_index = 0 (H2N)
43   1     option
44   4     rsv1
```

`option`: query → `0x3` (ACK|UNI), set → `0x7` (ACK|UNI|SET). `HIF_CTRL`
and `CHIP_CONFIG` clear ACK (`0x2`/`0x6`) yet still expect an event.
TESTMODE uses raw `0x2`/`0x6`.

### Plain MCU commands (64-byte header)

```
off  size  field
0    32    txd[8]
32   2     len
34   2     pq_id = (port<<15)|(q<<10)  (port=1, q=0x20 -> 0x8000)
36   1     cid
37   1     pkt_type = 0xa0
38   1     set_query (QUERY / SET / NA)
39   1     seq
40   1     uc_d2b0_rev
41   1     ext_cid
42   1     s2d_index (0 H2N, 2 H2C)
43   1     ext_cid_ack
44   20    rsv[5]
```

`FW_SCATTER` (`0xee`) has no header; raw payload goes straight to TX16.

## 3. MCU→host framing (MT7925 rxd, 44-byte header)

```
off  size  field
0    32    rxd[8]
32   2     len
34   2     pkt_type_id
36   1     eid          (command/event id, equals cid for responses)
37   1     seq
38   1     option
39   1     rsv
40   1     ext_eid
41   2     rsv1
43   1     s2d_index
44    ...   TLV payload
```

- Response matching: `seq` must match; mismatches are retried (up to
  `max_retry`), timeout 3 s (20 s during fill) triggers `mt792x_reset`.
- `PATCH_SEM_CONTROL` / `PATCH_FINISH_REQ` responses carry an enum byte
  at `offset 40` (since the driver skips `sizeof(rxd)-4`):
  `0 = NOT_DL_SEM_FAIL, 1 = IS_DL, 2 = NOT_DL_SEM_SUCCESS, 3 = REL_SEM_SUCCESS`.
- TLV area starts at 44: `{le16 tag, le16 len}` where len includes the
  4-byte header.
- NIC capability events: first TLV is `{le16 n_element, rsv[2]}` then
  elements (PHY/MAC/6G etc.; `n_element` = header tag on the wire).

## 4. Boot / firmware load sequence

1. `NIC_POWER_CTRL` (`0x04`) `{power_mode=1}`.
2. Poll `MT_CONN_ON_MISC` (`0x7c0600f0`) `FW_STATE[2:0] == PWR_ON` (1 s).
3. Patch load (`WIFI_MT6639_PATCH_MCU_2_1_hdr.bin`):
   - `PATCH_SEM_CONTROL` (`0x10`, op `PATCH_SEM_GET=1`), expect byte 2.
   - per section: `get_data_mode(sec_key_idx)`: PLAIN `0x00` →
     `NEED_RSP`; AES `0x01` → `NEED_RSP|ENCRYPT|RESET_SEC_IV|KEY_IDX`;
     then `init_download(addr, len, mode)`: `addr==0x900000` or
     `0xe0002800` → `PATCH_START_REQ` (`0x05`); otherwise
     `TARGET_ADDRESS_LEN_REQ` (`0x01`, never acked by this chip);
     stream payload via `FW_SCATTER`.
   - `PATCH_FINISH_REQ` (`0x07`) `{check_crc=0}`, expect byte 3.
   - `PATCH_SEM_CONTROL` op `0` (release), expect byte 3.
4. RAM load (`WIFI_RAM_CODE_MT6639_2_1.bin`): per region
   `gen_dl_mode(feature_set)` (encrypt/key idx; always `NEED_RSP`) →
   `init_download` (all region addresses take `0x01`) + `FW_SCATTER`.
   Then `FW_START_REQ` (`0x02`) `{option, addr}` with `option |= 1`
   (OVERRIDE) if any region has `FW_FEATURE_OVERRIDE_ADDR` (region 0,
   addr `0x0091c000`).
5. Poll `MT_TOP_MISC2_FW_N9_RDY` (`bits 1:0 == 3`) up to 1500 ms.
6. Post-load: `CHIP_CONFIG` (`0x0e`) tag `NIC_CAPA=3`; scan for NON_DL
   CLC region; `WSYS_CONFIG` (`0x0b`) tag `FW_LOG_CTRL=0`, ctrl=1.

## 5. Command ID tables

Plain `MCU_CMD_*`:

| ID | Command | ID | Command |
|:--|:--|:--|:--|
| 0x01 | TARGET_ADDRESS_LEN_REQ | 0x30 | CB_PATCH_SEM_CONTROL |
| 0x02 | FW_START_REQ | 0x31 | CB_PATCH_START_REQ |
| 0x03 | INIT_ACCESS_REG | 0x32 | CB_PATCH_FINISH_REQ |
| 0x04 | NIC_POWER_CTRL | 0xc4 | WA_PARAM |
| 0x05 | PATCH_START_REQ | 0xed | EXT_CID |
| 0x07 | PATCH_FINISH_REQ | 0xee | FW_SCATTER |
| 0x10 | PATCH_SEM_CONTROL | 0xef | RESTART_DL_REQ |

Selected UNI: `CHIP_CONFIG 0x0e`, `WSYS_CONFIG 0x0b`, `BAND_CONFIG 0x08`,
`SCAN 0x16`, `DOMAIN 0x15`, `POWER 0x2c`, `EFUSE 0x2d`, `BSS_INFO_UPDATE 0x02`,
DEV/STA/BSS 0x01/0x03/0x02 etc. Events: `NIC_CAPAB 0x43`,
`FW_LOG_2_HOST`. `s2d_index`: 0 H2N, 1 C2N, 2 H2C, 3 H2N+H2C;
`MCU_PKT_ID = 0xa0`.

## 6. RAM image file format (decoded 2026-12-27)

Decoded from the vendor `WIFI_RAM_CODE_MT6639_2_1.bin` and the mt76
`mt76_connac2_fw_trailer`/`_fw_region` structs; implemented and
golden-vector tested in `firmware/proto/` (`image.rs`).

```
[region data — contiguous, in table order]
[marker block — opaque to the driver, never streamed (68 B MT6639,
                172 B MT7925; '#' padding + version string)]
[region table — n_region × 40 B; region[0] first (farthest from trailer)]
[trailer — 36 B at EOF: chip, eco, n_region, fmt_ver, fmt_flag, rsv2,
           fw_ver[10], build_date[15], crc32]
```

Region entry (40 B LE): `decomp_crc, decomp_len, decomp_blk_sz, rsv[4],
addr, len, feature_set, type, rsv1[14]`. Feature bits: `BIT(0)`
ENCRYPT, `GENMASK(2,1)` key idx, `BIT(4)` ENCRY_MODE, `BIT(5)`
OVERRIDE_ADDR, `BIT(6)` NON_DL. `gen_dl_mode`: ENCRYPT →
`DL_MODE_ENCRYPT|RESET_SEC_IV`; key idx copied; `DL_MODE_NEED_RSP`
always. MT6639 trailer: chip `0x15`, 6 regions, format v2, flag `0x1`:

| region | addr | len | feature |
|:--|--:|--:|:--|
| 0 (WM entry) | `0x0091c000` | `0x3d10` | ENCRYPT\|OVERRIDE |
| 1 | `0x02212800` | `0x55fd0` | ENCRYPT |
| 2 | `0x00404000` | `0x7fd0` | ENCRYPT |
| 3 | `0xe0140000` | `0x4ffd0` | ENCRYPT |
| 4 | `0xe006c000` | `0xa87d0` | ENCRYPT |
| 5 | `0xe0114800` | `0x2b7d0` | ENCRYPT |

No NON_DL region on MT6639 (MT7925 has one, type 2 = CLC) — no CLC scan
to satisfy. The driver reads only the trailer + table (data streamed
from offset 0 in table order); it never checks the trailer CRC. A PLAIN
replacement region 0 (feature = OVERRIDE only) makes the loader store
the payload unencrypted — the wm0 open-firmware path
(`firmware/README.md`).

Two loader/driver requirements for replacement images (both fire-proven,
see [firmware-format.md](firmware-format.md)):

- **PDA compensating word**: every region payload ends in a 16-byte
  trailer whose last word makes the region's word-LFSR
  (`poly 0x10921111`) return 0. The on-chip loader REJECTS regions that
  fail this — a PDA-less region downloads "successfully" (driver side)
  but never executes (fw0 attempt 1: N9_RDY timeout; attempt 2 with the
  trailer: wm0 boots, heartbeat ticks).
- **Vendor-identical marker block**: the 68-byte `#`-delimited
  `CMD_VER:...` release-info block between payloads and table is parsed
  by the driver at load time; a malformed block can make it read past
  the buffer (observed with early probe images).

## 7. Minimal responder command subset

A minimal open responder must implement: `NIC_POWER_CTRL`,
`PATCH_SEM_CONTROL` get/release, `PATCH_START_REQ` /
`TARGET_ADDRESS_LEN_REQ`, `FW_SCATTER` ingest, `PATCH_FINISH_REQ`,
`FW_START_REQ` (honor OVERRIDE), `CHIP_CONFIG` + `NIC_CAPA` tag, and
`WSYS_CONFIG` fw-log tag. Everything else can be tolerated through
capability bits. A responder that ships its own plaintext image can omit
CLC and declare PLAIN regions.
