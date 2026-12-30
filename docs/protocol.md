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

## 8. SCIF UART command channel (patch sec-1, decoded 2026-12-30)

The WM↔patch command transport is a SCIF UART in register space, not a
DMA ring. Its firmware module is patch section 1 (`0xe0020000`, 224
KiB, `sys_patch_common_scif_uart.c`). The decoded TX half lives in
`0xe0020000-0xe00217ff` (the RX parser starts at `0xe0021800` and was
not in the dumped page). Host-side codec:
`firmware/proto/src/scif.rs`.

### 8.1 Transport registers and callbacks

| Register | Role |
|:--|:--|
| `0x7c08f02c` | irqmsk |
| `0x7c08f048[23:16]` | TX FIFO free-space field (read before writing) |
| `0x7c08f054` | TX FIFO portal (32-bit words) |
| `0x7c08f05c` | status; bit 5 cleared during wake setup (`&~0x20`) |
| `0x7c08e010` | MCR (workaround probe: ack packet + empty FIFO) |
| `0x7c05b150` | ctl_state; TX callback returns unless it equals 2 |
| `0x70013014` bit 9 | `otherOn` (link peer powered) |
| `0x7c08f014` / `0x7c08f044` | `|= 0xff00` during wake setup |

Wake setup (`api 1`) also asserts `(1<<30)` in `0x7c08f040` handling
and starts the `cmd_wake` exchange (see 8.4). The gp-relative FIFO-write hook at `0x813d84` (gp-`0x122fc`) has
stock ROM default `0x813c6a` and is redirected by patch init to the
patch's own writer `0xe00200b0`; both read the free-space field at
`0x7c08f048[23:16]` and push words to `0x7c08f054` (the patch writer
uses a signed free-count at `0xe00264c0`).

### 8.2 Software queue at `0xe00264fc`

The patch keeps a 21-slot ring in its own SRAM (`SCIF_RAM_BASE`):

```
+0x00 u32 state        (0 uninit, 2 wake ready, 3 sleep armed, 6 ack sent)
+0x14 u32              (power/control scratch)
+0x18 i16 seq seed     (used directly by APIs 2/4/6; not incremented here)
+0x20 u8  wake arg     (passed to ROM 0x80c61c in the wake step)
+0x21 u8  TX index     (consumer; read by TX engine, TX callback, states 3/6)
+0x22 u8  RX/enqueue index (producer; advanced mod 21 after enqueue)
+0x24 ... 21 slots × 28 bytes
+0x270 u16 seq counter (post-incremented by APIs 0/1/3/5/7)
+0x272 u16 expected RX seq (reset on reset/wake/ack transitions)
```

Each 28-byte slot (`SCIF_SLOT_BASE + idx*0x1c`):

```
+0x00 u32 pending/tick  (set from tick getter; queue_full when non-zero)
+0x04 u32 reserved
+0x06 u16 progress      (bytes pushed to TX FIFO; zeroed at enqueue)
+0x08 16B packet header (below)
+0x18 u32 payload ptr   (cmd 5 out-of-band payload descriptor; zeroed at enqueue)
```

### 8.3 Packet header (16 bytes, LE)

```
off  size  field
0    1     magic = 0x44
1    2     time  (low 16 bits of tick getter; header bytes 1..3)
3    2     len   (constant 7 on every enqueue-path packet; bytes 3..5)
5    1     zero
6    2     cmd   (API id 0..7)
8    2     seq
10   2     crc   (CRC16 over bytes 0..12 with crc field zero)
12   1     src   (0 from enqueue path; outside CRC)
13   1     dst   (0 from enqueue path; outside CRC)
14   2     msg   (0 from enqueue path; outside CRC)
```

The CRC routine at `0xe0021318(ptr, len, seed=0xffff)` is
non-reflected and not a standard named CRC:

```
x = ((crc >> 8) ^ byte) & 0xff
x ^= x >> 4
crc = ((crc << 8) ^ x ^ ((x << 5) & 0xff)) & 0xffff
```

Check value: `crc("123456789") = 0x7584`.

The TX engine writes only the first 12 bytes for APIs other than 5,
and 16 header bytes plus appended payload (up to `0xdc` bytes per TX
FIFO chunk) for API 5. The TX engine also packs a 32-bit sideband
"command word" for ROM hook `0x81d412` (arg `0x50012`): high 16 bits =
header bytes 0..2 (magic+time low), low 16 bits = `cmd<<12 | src<<8 |
dst<<4 | (msg & 0xf)`.

### 8.4 API ids and enqueue rules (`0xe00213c2`)

| API | Meaning | Seq source | Side effects |
|:--|:--|:--|:--|
| 0 | generic command | `+0x270` counter | — |
| 1 | wake setup | `+0x270` counter | sets queue state 2 |
| 2 | `cmd_wake` | signed `+0x18` | caller sets state 3 after enqueue; `0x7c08f014/044 |= 0xff00` |
| 3 | generic command | `+0x270` counter | — |
| 4 | SLP/ack reply (arg 1) | signed `+0x18` | state 3 enqueues it when TX slot empty, then state 6 |
| 5 | command + payload | `+0x270` counter | 16-byte header + up to `0xdc` bytes from payload descriptor |
| 6 | signed-seq command | signed `+0x18` | — |
| 7 | generic command | `+0x270` counter | — |

Enqueue rejects `api > 7`; if the slot at `+0x22` is non-zero it logs
`[W] tx_queue_full. reset:%d`, calls reset (`0xe002048e`), zeroes
expected RX seq, and calls `0xe002074e(1)`. Otherwise it zeroes the
header, fills magic/time/len/cmd/seq, computes the CRC over 12 bytes,
clears progress and payload pointer, optionally notifies the callback
(when arg is non-zero), logs the enqueue, and advances `+0x22` mod 21.

Sequence rules: APIs 0/1/3/5/7 post-increment the shared counter at
`+0x270`; APIs 2/4/6 use the signed halfword at `+0x18` as-is.

### 8.5 TX state machine (`0xe00215ac`) and engine (`0xe0020f04`)

- state step arg 1 (`wake`): allowed only when queue state is 1 or 2
  (otherwise logs `[scif][w] ignore cmd_wake. sta:0x%x`); passes
  `+0x20` to ROM `0x80c61c(0, arg)`, ORs `0xff00` into `0x7c08f014` and
  `0x7c08f044`, enqueues API 2 (arg 1), sets state 3, zeroes 10 bytes
  at `0xe00264f0`, clears bit 5 of `0x7c08f05c`.
- arg 2: resets state to 2, zeroes `0xe00264f0` (10 bytes), falls into
  state 6 handling.
- arg 3 (`sleep/ack`): if state != 3 logs `dropping slp cmd, stat:%d`;
  if the slot at TX index has a non-zero pending/tick field logs
  `dropping slp cmd, stat:%d, txEmpty:%d`. When slot is empty it
  enqueues API 4 (arg 1), sets state 6, zeroes expected RX seq.
- arg 6: if state == 3, takes ctl_state, advances TX index mod 21 via
  `0xe0020dbc`, and calls the TX engine.

TX engine `0xe0020f04`: returns if ctl_state != 2 (except when queue
state == 3 or slot cmd is 1/4); logs `[scif][w] Tx pending...` or
`Buffer busy`; special workaround when cmd 2/6 has total length 0xc and
`0x7c08f048` free-space field is zero and MCR `0x7c08e010` is set —
logs `[workaround] MCR:0x%x, ack packet & tx fifo is empty. assume tx
done and tx next packet`, advances TX index and treats the packet as
sent. Normal path acquires the lock, logs `[scif] Tx: time len cmd seq
crc src dst msg, i[..]`, invokes the command-word hook, writes the
12/16-byte header (and cmd 5 payload chunks) to the TX FIFO portal,
accumulates progress in slot `+0x06`, then arms a 300 ms timer and a
100 ms timer (`0x81cc9a` / `0x81cc52`).

TX callback `0xe00211aa`: requires `ctl_state == 2` (else logs
`[scif][w] state: %d != INIT, return`); checks the slot at TX index,
logs `[scif]Tx callback: cmd[%d] seq[%x] i/t[%x/%x]`, completes the
slot when `progress >= header_len + 4`, advances TX index, and pumps
the next slot. Alert `api 1`/`api 4` handling behaves the same way.

### 8.6 RX parser (fw74 dump `0xe0021800-0xe00237ff`, decoded 2026-12-30)

The fw74 fire (wm0 v69, readback-verified, 0 mismatches) dumped the RX
page; artifacts: `build/fire/sec1_e0021800.bin` (+ `dump_fw74.txt` /
`lb_fw74.txt`). Decoded structure:

**Wire-level expectations (unchanged, strings at `0xe0021700-0xe00217ff`
plus this page)**: the RX parser logs `[scif] Rx: time/len/cmd/seq/crc`,
rejects bad sizes (`invalid size of packet`), checks `seq: exp/rel`,
validates the checksum (`[scif][w]checksum fail: real:0x%x` at
`0xe0021848`, plus a bare `checksum check fail` variant at `0xe0021828`),
enforces a retry limit, rejects `cmd_wake` outside states 1/2, and logs
`%s(), dropping: msg_size:%d` (`0xe0021808`), `DROPPING, bytes to drop:%d`
(`0xe002186c`) and `current/total[%d/%d]` (`0xe0021888`).

**RX staging buffer `0xe0026774` (0x110 B)** — sits immediately after the
TX queue structure (which ends at `0xe0026773`):

| Offset | Field | Evidence |
|:--|:--|:--|
| `+0x00` | u16 flag; `1` = packet ready | `0xe0021e38`: `lhu a5,0x774(a5)`; `bnec a5,#1` |
| `+0x02` | u16 packet size (max 0x40) | written at `0xe0021b62` via `bfoz #15,#0` + `sh`; read at `0xe0021c5e` and `0xe00226c6` |
| `+0x04` | packet body start | — |

The parser main loop lives at `0xe0021900-0xe0021f73` (flag checks at
`0xe002191a` / `0xe0021e38`, size write at `0xe0021b62`).

**Message pool `0xe0027368`** — 20 entries × 0x50 B (end `0xe00279a8`).
Allocation scan `0xe0022680`: walks entries testing the u16 in-use flag
at `+0`, bumps the counter at `0xe00264f8+8` on allocation, returns 0
when 19 entries are taken. `0xe00264f4+4` is the "current" counter
logged by `current/total[%d/%d]`.

**RX-side init `0xe00227fc`** — memsets the whole pool to 0, zeroes the
u16 counter at `0xe00264f8`, then **`gp[-0x12464] = 0xe0022718`**: it
REPOINTS the feature-API-2 handler slot (the one `_scif_init_internal`
sets to `0xe00201a0`) to the message-intake handler. It then calls the
hook installer `0xe0022636`.

**Message intake `0xe0022718`** (feature API-2 handler under this init):
queue state `== 5` → drop (`sh zero,0(a0)`, return 1; state 5 =
"resetting", matching `[scif][w] message enqueue during resetting. drop.`
at `0xe0021f74`); otherwise size-checks the message (u16 `+2` ≤ 0x40,
word `+4` < 2 via helper `0xe00226c2`), logs `[W] pkt size %d, > %d`
(`0xe00226e0`) / `[W] drop due to cache full:%d` (`0xe00226f8`), and
bumps the pool counters.

**Hook installer `0xe0022636`** — copies gp slots `[-0xa57c/-0xa578/
-0xa574]` into the timer words `0xe00264e4/0xe00264e8/0xe00264ec`
(the idle / tx-ack / read-state timers), then installs three 16-byte
blocks at `0xe00225a4/0xe00225b4/0xe00225c4` (high-entropy data,
varying in two bytes: `c7/87/47` + `e5/e4/e3` — role TBD, likely
link sync/whitening templates) into gp slots `[-0x12578/-0x1257c/
-0x12580]`.

**`scif_uart_wf_dispatch_scif_msg` `0xe00225de`** — logs its own name
via `%s(),%d`, reads the message word at `+8`; when it equals 2: reads
u16 `+4` and u16 `+12`, clears u16 `+0`, calls `0xe002234a`; finally
clears the RX staging buffer `0xe0026774` (0x110 B) in a loop.

**Function-name table `0xe002248c-0xe0022560`** (debug/registration
registry): `scif_uart_hif_dbg_handler`, `scif_uart_ccif_callback`,
`scif_uart_close`, `scif_uart_scif_notify_msg_handler`,
`scif_uart_scif_send_msg_handler`, `scif_uart_parse_next_packet`,
`_scif_api_dispatcher_internal`, `scif_uart_timeout_handler`.

**Register table `0xe002256c-0xe00225a0`** (13 absolute addresses,
data): `0x7c08f070`, `0x7c08f074`, `0x7c08f078` (new — likely RX FIFO
portal/status/control), `0x7c08f018` (new), `0x7c08f048` (TX free
space), `0x7c08f02c` (irqmsk), `0x7c08f05c` (status), `0x7c08e068`,
`0x7c08e06c` (new — MCR neighbours), `0x7c08e010` (MCR), `0x7c08f014`,
`0x7c08f044` (wake registers).

**Queue state machine extended**: states are now `{0 uninit, 1 init,
2 wake-ready, 3 sleep-armed, 5 resetting, 6 ack-sent}` — state 5 makes
the intake handler drop everything ("enqueue during resetting").

### 8.7 Init, feature API hooks, timers

The patch exports one feature-API dispatcher at `0xe0020a9e`:
`api 0` → `_scif_init_internal` (`0xe002099c`); `api 2` → gp-`0x12464`
(default `0xe00201a0`) with arg `a1`; `api 3` → gp-`0x12460` (default
`0xe0020182`); anything else logs `[W]%s(): invalid api:%d`.
`_scif_init_internal` logs its name, installs four gp hooks and, only
when queue state is 0, initializes the ring:

| gp slot | Patched target | Role |
|:--|:--|:--|
| gp-`0x12460` | `0xe0020182` | feature api 3 handler (queues/logs reports, then returns) |
| gp-`0x12464` | `0xe00201a0` | feature api 2 handler (takes arg) |
| gp-`0x122fc` | `0xe00200b0` | SCIF FIFO writer (space `0x7c08f048[23:16]`, portal `0x7c08f054`) |
| gp-`0x122e4` | `0xe002015e` | LISR logger: reads `0x7c08f02c` and `0x7c08f05c`, logs `[scif]lisr(): irqmsk 0x%x, 0x%x` |

After init the queue is state 1, TX/RX indices 0, seq counters 0,
`+0x274` zeroed, `0xe00264c8..0xe00264d7` zeroed, and
`0x7c08f040 &= ~(1<<30)`. Under wm0 the patch init is not executed
(fw71 snapshot B4 `0xe00264c0` all zero, gp slots still stock), which
is why the SCIF link stays silent while the WM side is wm0. FW-1 can
either call this init or speak the register protocol directly.

Reset helpers: `0xe002048e` copies 14 u32 words from the pointer table
at `0xe002256c` into `0xe0026480`, logging `(0x%x):0x%x, ` per word;
`0xe0020530` is the reset state switch (`ctl_state == 4` logs
`already resetting`; failure logs `unable to switch state, return
state:%d`); `0xe002058c` logs its `%s()` name, cancels the three timers
(handles at `0xe00264ec`/`0x4e8`/`0x4e4`) and resets the ring.
`0xe0020dbc(idx)` clears a slot's pending/tick word (`slot+0x00`) and
releases an optional payload descriptor (`slot+0x18`, zeroing its u16
header word).

The timer callback at `0xe0020c08` dispatches on the timer handle:

| Handle | Log | Behavior |
|:--|:--|:--|
| `0xe00264ec` | `[%d]%s(): read sta:%d` | read-state/retry tick |
| `0xe00264e8` | `[%d]%s(): tx/ack timeout sta:%d` | on FIFO not empty logs `Buffer busy:%d`; if `0x7c08f048[23:16] == 0` resets (`0xe002048e`) |
| `0xe00264e4` | `[%d]%s(): idle timeout sta:%d` | re-arms timer via hook `0x81d412`, checks ctl_state 3/queue state 1 |

The RX parser and its per-API dispatch live beyond the dumped sec-1
page (`0xe0021800-0xe00224ff`); `validate_rx()` in
`firmware/proto/src/scif.rs` implements the header validation those
strings imply (size, magic, CRC over bytes 0..12, expected seq).

### 8.8 fw74 RX dump and first SCIF TX experiment (prepared offline)

The fw73 decode covers `0xe0020000-0xe00217ff`; the RX parser starts at
`0xe0021800`. **fw74 (wm0 v69)** replaces the fw71 snapshot block with a
readback-verified 8 KiB dump of **`0xe0021800-0xe00237ff`** (2048
words; fw69 already read sec-1 clean through `0xe0037fff`) to
`0x00414000` (host `0x094000`). Header magic `0xDE793100`, gen marker
`0x00430069`, then start `0xE0021800`, word count `0x800`, three zeros,
and done magic. Living-block progress: `st[96]=70` dumping / `74` done,
`st[100]` source word index, `st[107]` readback mismatch count,
`st[121]` done magic. No SCIF registers are written in this fire.

After decoding the RX slot layout from that dump, the first TX
experiment is staged in two independent legs (one variable per fire):

1. **Init leg** — call the patch feature dispatcher `0xe0020a9e` with
   api 0 (or reproduce `_scif_init_internal` at `0xe002099c`: gp hooks
   gp-0x122fc → `0xe00200b0`, gp-0x122e4 → `0xe002015e`, and queue
   state 0 → 1) and read back `0xe00264fc` state/TX/RX indices, the
   gp slots, and `0x7c08f040` bit30. Expected: state 1, counters zero.
2. **Wake/TX leg** — drive the wake path from the state machine
   (`0x7c08f014/044 |= 0xff00`, API 2 `cmd_wake`) or write one packet
   built with `firmware/proto/src/scif.rs` through the TX FIFO portal
   (`0x7c08f054`, free space `0x7c08f048[23:16]`, MCR `0x7c08e010`
   workaround, `ctl_state 0x7c05b150 == 2`), snapshotting the queue
   state, timers and any inbound RX frame for validation with
   `validate_rx()`.

Both legs require an explicit fire window before any live test.


### 8.9 Host-side SCIF responder model (`firmware/proto/src/scif.rs`)

`ScifResponder` is a pure host-side model of the decoded patch responder,
written so the init/hook sequence, wake/sleep state machine, TX engine
and callback, and RX validation can be exercised offline before the
fw74 RX dump and a fire window:

- `init_internal()` mirrors `0xe002099c` (only from state 0 -> state 1,
  zero indices/counters/slots, clear control bit 30) and exports the four
  gp hook targets as `SCIF_INIT_HOOKS`.
- `enqueue(api, time, payload)` mirrors `0xe00213c2`: APIs 0/1/3/5/7
  consume/post-increment the `+0x270` counter, APIs 2/4/6 reuse the
  signed `+0x18` seed, API 1 moves state to 2, API 5 stores payload bytes,
  and a pending slot at the enqueue index returns `QueueFull` (resetting
  the expected RX seq as the firmware does).
- `wake(time)` mirrors the wake step: states 1/2 only, OR `0xff00` into
  both wake registers, clear status bit 5, enqueue API 2, state -> 3.
- `sleep(time)` mirrors the SLP/ack step: requires state 3 and a free TX
  slot, enqueues API 4, state -> 6, clears expected RX seq.
- `tx_engine()` mirrors `0xe0020f04`: ctl_state gate (bypassed for state 3
  or cmd 1/4), 12-byte header (16 for API 5) + up to `0xdc` payload bytes
  per call, and the cmd 2/6 zero-FIFO/MCR workaround. `tx_callback()`
  mirrors `0xe00211aa`: requires ctl_state 2, completes at progress >=
  `len + 4` (11), advances the TX index.
- `rx_frame(buf)` validates with `validate_rx()` against the expected RX
  seq, advances it on success, and reports `IgnoredWake` for cmd 2 outside
  states 1/2 (the exact advance-on-ignore order still needs the fw74 RX
  dump to confirm).

26 proto unit tests pass, covering the init/hook table, sequence-source
split and 21-slot queue-full path, wake/TX/sleep flow, sleep busy/ctl
gating, workaround and API 5 chunking, and RX error/wake dispositions.
The model is not yet wired into wm0; the first live use is the staged
fw74 RX dump followed by the two-leg TX experiment in §8.8.


### 8.10 fw75 SCIF transport experiment (wm0 v70, staged)

The host HIF L2 dance is dead on MT6639 (docs/quirks.md), and the only
proven path to the SCIF registers/queue is wm0 itself — so the first TX
experiment is a wm0 v70 firmware run (`build/fire/fw75.sh`, image packed
with `tools/build_fw_image.py`; **never fire a raw ELF**). Five legs in
one fire, everything logged readback-verified to `0x00414000`
(magic `0xDE793200`, gen `0x00470070`, 624 words):

1. **Baseline** — snapshot `0x7c08f000+0..63` (0x50-0x57 skipped:
   RX-pop/TX-portal read hazard), 8 misc registers (ctl_state, peer
   power, `0x7c08f040`, MCR, irqmsk, free space, status, **RX-A
   `0x7c08f070`** — first-ever read of the new RX-family register),
   the 160-word queue block at `0xe00264fc`, and the 68-word RX staging
   buffer at `0xe0026774`.
2. **Init replication** — `_scif_init_internal` reproduced with pure
   SRAM writes (no patch code runs under wm0): queue state 0→1, seed/
   indices/counters zeroed, 21 slots cleared; state readback logged.
3. **Wake setup** — `0x7c08f014 |= 0xff00`, `0x7c08f044 |= 0xff00`,
   `0x7c08f05c &= ~0x20`; readbacks logged.
4. **TX probe** — one 16-byte API-0 frame (time `0x1234`, seq 0, CRC16
   computed in firmware with the `0xe0021318` algorithm — expected words
   `07123444 00000000 28ea0000 00000000`) pushed through the TX FIFO
   portal `0x7c08f054`, with the free-space field `0x7c08f048[23:16]`
   logged before/after.
5. **Post** — the same snapshot again; the host diffs baseline vs post
   to see what the dormant-MCU hardware did with the frame.

Success criteria: `st[96]=80`, `st[107]=0` mismatches, state readback
= 1, and a interpretable free-space/status delta. No patch code executes
in this fire (the MCU is dormant under wm0), so no protocol reply is
expected — this proves the WM-side hardware path only. The protocol-
level leg (patch alive, RX parser responding) needs the vendor-WM path
and is a separate future experiment.

**fw75 RESULT (fired 2026-12-30, 0 mismatches, `st[96]=80`).** All
criteria met; 12 baseline→post diffs, and the `0x7c08f000` block turned
out to be **four SCIF channel sub-blocks, stride 0x40, two types**:

| Sub-block | Type | Decoded fields (baseline values) |
|:--|:--|:--|
| `0xf000` | A | `+0x00=0x34`, `+0x04=1`, `+0x10=0x003f003f`, `+0x14=0x23f` (wake A), `+0x18=0x10001000`, `+0x1c=0x100`, `+0x34=0x401` |
| `0xf040` | B | `+0x00=0x3f003f`, `+0x04=0x23f` (wake B), `+0x08=0x10001000`, `+0x0c=0x100`, `+0x24=0x4441`, `+0x30=0x00ff00ff`, `+0x34=0x00ff0000`, `+0x38=0x00ff0000` |
| `0xf080` | A | identical to `0xf000` |
| `0xf0c0` | B | identical to `0xf040` |

The patch register table maps onto **type B ch1** (`0x7c08f044` wake B,
`0x7c08f054` TX portal, `0x7c08f048` free-space, `0x7c08f070/74/78` RX
status) and **type A ch0** (`0x7c08f014` wake A). Observed reactions:

- TX portal accepted the 4 frame words; the **word counter at
  `0x7c08f058` went 0 → 4** (type B `+0x18`).
- Wake RMW on ch0/ch1 (`0x23f | 0xff00 = 0xff3f`) — and the wake fields
  of **ch2/ch3 (`0x7c08f094/0xc4`) flipped identically without being
  written**: the four channels are hardware-coupled on the wake line.
- Type B `+0x30/+0x38` RX-status registers reacted to the TX activity:
  `0x7c08f070: 0x00ff00ff → 0x000000ff` and `0x7c08f078: 0x00ff0000 →
  0x00000004` (same for `0x7c08f0f0/f8`). `0x7c08f070` is therefore a
  **status/latch register, not a data portal** (first observation of the
  fw74-table RX-A register).
- Free-space `0x7c08f048` stayed `0x10001000` ([23:16] = 0) before and
  after: the field does not count words the way the TX engine's
  workaround assumes (MCR was 0 anyway, so the workaround could not
  fire).
- `0x70013014 = 0x300`: **otherOn (bit 9) is set** — the link peer is
  powered. Queue init replication verified (state readback = 1). The
  firmware CRC16 (`0x28ea`) matches the host computation exactly.

Next probe candidates (one variable per fire): read the type A/B
sub-blocks before/after each individual leg to isolate which action
causes the `+0x30/+0x38` reactions; write the RX-side registers
(`0x7c08f074/078`) read-only first; then attempt a wake→portal→wait→
poll-`0x7c08f078` loop for an MCU-less RX echo.

The host model side is ready: `firmware/proto/src/scif.rs` has
`scif_build_tx_frame()` (same CRC/field construction, 31 tests) and the
RX-side `ScifResponder` extensions (pool/intake/wf_dispatch/staging/
register mirror, §8.6 constants).


### 8.11 fw76 per-leg isolation + RX probing (wm0 v71, staged)

fw75 left two hardware unknowns: which leg causes the `+0x30/+0x38`
(`0x7c08f070/f8`) status reactions, and whether the ch2/ch3 wake flip
comes from the wake RMW or the portal write. **wm0 v71/fw76** answers
both with one variable per leg: the full `0x7c08f000` block (64 words,
four channels) is snapshotted after **each** individual action —
S0 baseline, S1 post init-replication (pure SRAM writes, no SCIF
register touched), S2 post wake RMW (`0x7c08f014/044 |= 0xff00`,
`0x7c08f05c &= ~0x20`), S3 post portal TX (the same API-0 frame as
fw75, expected words `07123444 00000000 28ea0000 00000000`). Then:

- **Read-only probes**: `0x7c08f070/074/078/058/048` read twice with
  delays (latch vs steady behavior; `0x7c08f074` is read for the first
  time ever).
- **RX echo poll**: `0x7c08f078` ×32 then `0x7c08f070` ×32 with spin
  delays — hunting for any MCU-less hardware echo of the TX frame.
- **Final state**: queue state, RX-buffer flag|size, TX counter
  `0x7c08f058`, free space, status, both wake registers.

384 words at `0x00414000` (host `0x094000`, magic `0xDE793300`, gen
`0x00480071`); `st[96]`: 81 start / 82 S0 / 83 S1 / 84 S2 / 85 S3 /
86 probe / 87 poll / 88 done; `st[100]` = word index in the current
phase; `st[107]` = mismatches. `build/fire/fw76.sh` prints per-leg diff
counts (S0→S1, S1→S2, S2→S3 of 64 words each). Packed image 3272 B
(code 2908 B < `0x3d10` budget).

**fw76 RESULT (fired 2026-12-30, 0 mismatches, `st[96]=88`).** Per-leg
diffs: **S0→S1 (init) = 0, S1→S2 (wake) = 0, S2→S3 (tx) = 4**. The four
TX-leg changes (type B ch1, mirrored on ch3):

| Register | S0-S2 | S3 (post-TX) | Note |
|:--|:--|:--|:--|
| `0x7c08f058` / `0x7c08f0d8` | `0x00000000` | `0x0000000c` | 12 = the SCIF **header length** — hypothesis: the hardware parser latched the parsed packet size |
| `0x7c08f078` / `0x7c08f0f8` | `0x00000004` | `0x44000014` | `0x44` = the SCIF **magic byte** (our frame's first byte) — the RX-side status reacted to transmitted bytes: hardware TX→RX loopback or an RX latch; `0x14` (20) unexplained |

Read-only probes (2 rounds, identical — latched, not fluctuating):
`0x7c08f070=0x000000ff`, **`0x7c08f074=0x00ff0000` (first-ever read,
steady)**, `0x7c08f078=0x44000014`, `0x7c08f058=0x0000000c`,
`0x7c08f048=0x10001000`. RX echo poll: `0x7c08f078` ×32 and
`0x7c08f070` ×32 both **constant** — the reaction is a one-shot latch,
no ongoing MCU-less echo. Final: queue state 1, RX buffer untouched
(`0xe0026774=0`), wake registers `0x0000ff3f` — MCU dormant as
expected.

**Two corrections to fw75:**

1. **SCIF register state persists across fires** (the chip is not
   power-cycled across rmmod/modprobe): fw76's S0 baseline already
   contained fw75's writes (`0x14/044/094/0c4=0x0000ff3f`,
   `0x70/0f0=0x000000ff`, `0x78/0f8=0x00000004`). Experiments must
   snapshot-then-act and account for residual state.
2. **The fw75 "wake coupling ch0→ch3" conclusion is UNSUBSTANTIATED.**
   fw76's wake RMW (same values) changed nothing — but that is
   confounded: ch2/ch3 were already `0xff3f` from fw75, so no write can
   show a diff. fw75's ch2/ch3 flip was either real coupling or
   boot-time initialization by the driver/ROM in that boot; fw76 cannot
   distinguish. A clean coupling test needs a single-channel write with
   a *different* value (e.g. write only `0x7c08f094` and watch ch0/1) —
   a candidate for the next fire.

Next probe candidates (one variable per fire): (a) single-channel wake
write to test coupling direction; (b) vary the TX frame (12 bytes
instead of 16; different magic) and watch `0x7c08f058/078` to confirm
the parser/loopback hypotheses; (c) try clearing the wake registers to
restore a pristine baseline.

**fw77 RESULT (fired 2026-12-30, wm0 v72, 0 mismatches, `st[96]=96`).**
All three candidates answered in one fire:

1. **Wake registers are plain RW** — writing `0x3f` to ch2 (`0x7c08f094`)
   stuck (readback `0x3f`), and the restore write (`0xff3f`) stuck.
2. **Coupling is type-internal (fw75 corrected & substantiated).** The
   ch2-only strip moved exactly TWO words: `0x7c08f014` and
   `0x7c08f094` (the type-A group {`0x14`,`0x94`}); the type-B pair
   (`0x44/0xc4`) did not budge. Combined with fw75 (writing `0x14`+`0x44`
   flipped all four), the wake state is shared **within type**: A↔A,
   B↔B. Most likely the four sub-blocks are mirrored views of TWO
   physical SCIF ports (type A = `0xf000/0xf080`, type B =
   `0xf040/0xf0c0`); the patch register table uses the type-B port
   (`0x44` wake, `0x54` portal, `0x70/74/78` RX status) and type A
   contributes `0x14` (fw73's "wake A").
3. **`0x7c08f078` decoded**: low byte = **cumulative TX byte counter**
   (fw76: 4→20, fw77: 20→36, exactly +16 per 4-word frame, persists
   across fires); high byte `0x44` = **magic latch set by the first
   0x44 frame — the 0x45-magic frame did NOT update it** (either
   first-value-latch or 0x45 fails a magic check while the byte counter
   still counts raw portal bytes).
4. `0x7c08f058/0xd8` = TX counter that **resets per boot** (fw76 left
   `0x0c`, fw77's S0 saw 0, post-TX = 4 = the 4 portal words). fw76's
   `0x0c` after an identical 4-word write remains unexplained (possibly
   snapshot-read side effects); treat as "words-ish, per-boot".
5. **Patch SRAM is fresh every boot, the register domain persists**:
   fw76's queue-state write (`0xe00264fc` = 1) did not survive into
   fw77 (final read 0), while `0x7c08f070/078` and the wake registers
   did. Experiments must re-init the queue every fire.
6. `0x7c08f074 = 0x00ff0000` steady (two reads, two fires) — a static
   config/status word, not activity-driven. Probes stable across
   rounds; no RX echo without a live peer, as expected.


### 8.12 RX pipeline + link lifecycle (offline decode, fw74 page + fw56 ULM2 table)

Decode of the fw74 RX page (`build/fire/sec1_e0021800.asm`) plus the
fw56 ULM2 dump, anchored on the function-name registry at
`0xe002248c-0xe0022560` (name strings are loaded by the logging calls
at each function's entry — `%s(),%d` / `%s():%d` patterns):

**Function map (all confirmed by name-string references):**

| Function | Address | Evidence |
|:--|:--|:--|
| `scif_uart_close` | ~`0xe002058c` | name ref at `0xe0020592` |
| `_scif_api_dispatcher_internal` | `0xe0020a9e` | name ref at `0xe0020ac8`; api 0 → `jal 0xe002099c` (init_internal), api 2 → `lwgp gp-0x12464` + `jalr a0=a1` (tail call), api 3 → `lwgp gp-0x12460`, else logs unknown-api |
| `scif_uart_ccif_callback` | `0xe0020ae6` | name ref at `0xe0020af4` |
| `scif_uart_reset` (notify) | `0xe002074e` | logs `[scif] reset(): notify:%d ctl_state:%d state:%d otherOn:%d` (fmt at `0xe002069c`); reads peer power `0x70013014 & 0x200` (bit 9 otherOn); when queue state == **4** calls the `gp-0x12190` hook with (0x5000, 0x6f1) |
| `scif_uart_parse_next_packet` | main loop `0xe0021900-0xe0021f73` | name ref at `0xe0021c14` |
| `scif_uart_scif_send_msg_handler` | ~`0xe00221bc` region | name ref at `0xe002220c` |
| `scif_uart_scif_notify_msg_handler` | ~`0xe002242e` region | name ref at `0xe002242e` |
| `scif_uart_wf_dispatch_scif_msg` | `0xe00225de` | name ref at `0xe0022840` usage (§8.6) |
| (unlocated: `hif_dbg_handler`, `timeout_handler`) | — | no refs in 0xe0020000-0xe00237ff; likely registered from sec-0 or an undumped page |

**The link-lifecycle trigger (fw71 B4 mystery solved).**
`scif_uart_ccif_callback` is the CCIF link-state callback:

- `ctl_state == 3` (link down/reset) → calls `scif_uart_reset(1)`.
- `ctl_state == 2` (link up) → **writes queue state = 1 at
  `0xe00264fc`** (`sw a4, 0x4fc(a5)` at `0xe0020b22`) — this is the
  patch SCIF init trigger. Under wm0 nothing ever calls it, so the
  queue stays at 0 and the SCIF link is silent (fw71's all-zero B4
  snapshot). wm0's init replication (fw75+) reproduces exactly this
  one write.
- Any other ctl_state → return.

**RX packet pipeline (`parse_next_packet` CRC stage, `0xe0021bd4`).**
The RX context struct (s11): `+4` = RX state, `+0x13/+0x14` = received
CRC u16 (LE), `+0x1a` = scratch, `+0xc` = delta scratch. In RX state 3:
CRC16 (the `0xe0021318` routine) is computed over the first **12 bytes**
of the RX buffer (`s9+0x50c`) and compared against the received u16 —
exactly symmetric to the TX header's "CRC covers bytes 0..12". On
match: RX state → 6, `*(u16*)s3 = 1` (**this is what sets the staging
flag at `0xe0026774+0`**), and `ctx+0xc = u16@ctx+0x13 - 7 - received`.
On mismatch: logs `checksum check fail: real:0x%x` (fmt `0xe0021828`)
and branches to the error path. The staging buffer + pool + intake
machinery then follow §8.6.

**Queue state 4** appears for the first time here (`scif_uart_reset`
checks `queue state == 4` before the gp-0x12190 hook call) — the full
state set is now {0 uninit, 1 init, 2 wake-ready, 3 sleep-armed, 4
close/reset, 5 resetting, 6 ack-sent}.

**MCU functions are registered for WM-side dispatch.** The fw56 ULM2
dump (window `0x094200-0x09421c`) shows a mixed pointer table:
WM-side code (`0x00904388/0x00904306`), four MCU sec-1 code pointers
(`0xe002904c`, `0xe002902e`, `0xe0022ab4`, `0xe002a140`), a ULM2
pointer, and a count (3). `0xe0022ab4` is a confirmed function entry
(3-arg handler: `mv s0,a1; mv s1,a2; mv s2,a3` + an event-id constant
set 0x14/0x17/0x1b/0x1e/0x20/0x23/0x29/0x2b/0xf1-0xf7). So the platform
already has a mechanism for the WM side to dispatch into MCU sec-1
code — the FW-1 responder does not have to guess: the registration
table (and its writer) is the next RE target, along with the three
undumped MCU pointers.

**Open items for FW-1**: (a) who calls `ccif_callback` and with what
arguments (no pointer refs found in any dumped region — likely ROM or
the ULM2 mixed table); (b) the `gp-0x12190` hook identity; (c) RX FIFO
feed path (the `0x7c08f050-0x57` read-hazard range); (d) `irqmsk
0x7c08f02c` reads 0 in every snapshot — interrupt enable is part of
the missing init; (e) undumped sec-1 pages holding `0xe002902e/
0xe002904c/0xe002a140`.


### 8.13 fw78 trust-the-MCU probe (FIRED 2026-12-30, wm0 v73, 0 mismatches)

Five legs with 72-word snapshots (f000 block + misc 8) between each;
per-leg diffs: **S0→S1 (init) = 0, S1→S2 (irqmsk) = 0, S2→S3 (bit30)
= 0, S3→S4 (tx) = 4**. Results:

1. **The hazard range `0x7c08f050-0x57` is read-safe** (two identical
   rounds): `0x50-0x54, 0x56, 0x57` read 0; **`0x7c08f055` = `0x00004441`
   — a hard constant** (same value at type-B `+0x24` = `0x7c08f064`,
   stable across every fire since fw75; likely a die/ID tag, `0x44 0x41`
   = "DA"). No loopback residue sits in the RX FIFO.
2. **irqmsk (`0x7c08f02c`) is plain RW** — write 1 read back 1 (then
   restored to 0). SCIF interrupts CAN be enabled by wm0; the bit
   meanings remain unknown (all snapshots read 0 — the patch's real
   init would set them).
3. **`0x7c08f040` bit 30 is NOT settable** — wrote `0x403f003f`, read
   back `0x003f003f`. The fw73-decoded "assert bit 30 during wake
   setup" does not apply in this register state (RO or conditionally
   writable); fw75-77's wake RMWs (0x14/044/05c) were the complete
   writable wake sequence.
4. **TX behavior unchanged under every state tried**: the per-boot word
   counter (`0x58/0xd8`) went 0→4 and the cumulative byte counter
   (`0x78/0xf8` low byte) 36→52 (+16 = the frame), magic latch stayed
   `0x44`.
5. **Nothing consumes the TX without the patch code running**: RX
   staging buffer `0xe0026774` stayed 0, the queue never moved on its
   own. Portal writes alone do not wake any consumer.

**Reframe for FW-1**: the fw56 ULM2 mixed pointer table (WM `0x009xxxxx`
+ MCU sec-1 `0xe002xxxx` entries, §8.12) plus the single address space
suggest the "patch MCU" code is CALLED (not a separate halted core
waiting on SCIF IRQs) — the vendor WM invokes `ccif_callback`/dispatcher
functions directly. If so, wm0 does not need to "wake" anything: it can
**call the patch functions itself** — the open question is the gp base
the patch code expects for its `lwgp/swgp` hook slots (gp-0x121c0
logger, gp-0x122fc FIFO writer, gp-0x12460/64 API handlers, gp-0x12578-c/d
RX hooks). Next RE target: the three live ULM2 IRQ handlers
(`0x00901da4/0x00901280/0x00901f0e`, inside the decrypted sec-0 dump
`research/mt6639_patch_mcu_dec.bin`) — they call into sec-1 and should
reveal the gp setup/call convention.


### 8.14 The gp base is SOLVED: gp = 0x02212800 (fw57 ULM2 dump cross-anchor)

The fw57 fire (wm0 v58) copied three ULM2 pages into the window
(header sources `0x02208000` / `0x0220f000` / `0x02200000`, 1024 words
each; page 2 = ULM2 `0x02200000-0x02200fff` → window `0x096020+`).
Window `0x096524` holds **`0x00813c6a` — the stock SCIF TX FIFO writer**
(ROM `0x813c6a` is a function entry referencing `0x7c08f...` registers,
confirmed by disassembly). The FIFO-writer hook slot is `gp-0x122fc`
(§8.7), so:

    gp = 0x02200504 + 0x122fc = 0x02212800

**`0x02212800` is the vendor RAM image's region-1 base** (the region
table in `tools/build_fw_image.py` / firmware-format: region 1 @
`0x02212800`) — the patch's global-pointer base is the data-region
base. Every known slot cross-checks against the fw57 page-2 copy:

| Slot (gp offset) | Absolute | fw57 window | Value (stock, under wm0) |
|:--|:--|:--|:--|
| `gp-0x122fc` FIFO writer | `0x02200504` | `0x096524` | `0x00813c6a` ✓ |
| `gp-0x122e0/e8/ec/f0/f4` SCIF thunks | `0x0220050c-0520` | `0x09652c-096548` | `0x813b66-b9e`, `0x813a7a/a8a`, `0x813bcc` — the SCIF ROM cluster |
| `gp-0x122e4` LISR logger | `0x0220051c` | `0x09653c` | `0x00813a8a` |
| `gp-0x121c0` logger | `0x02200640` | `0x096660` | `0x0081b672` |
| `gp-0x12190` notify hook | `0x02200670` | `0x096690` | `0x0081d412` |
| `gp-0x12460/0x12464` API3/API2 | `0x022003a0/039c` | `0x0963c0/0963bc` | `0x0080ceb0` / `0x0080ceb8` |
| `gp-0x12578/c/d` RX hooks | `0x02200288/284/280` | `0x0962a8/2a4/2a0` | `0x0080bc5e/5c/5a` (consecutive stubs) |
| `gp-0x1244c` sec-0 tail-call | `0x022003b4` | `0x0963d4` | `0x0080dcae` |

The "49 patch-code pointers" in the ULM2 base structures
(`0x02200000-0x02203fff`, fw52-58 addendum) ARE this hook-slot field —
under vendor fw the patch init overwrites several with sec-1 addresses
(e.g. `gp-0x122fc` → `0xe00200b0`); under wm0 they hold the ROM stock
defaults, which is exactly what fw57 captured. The IRQ ctx strings also
re-verified from the fw58 page dump: `0x0090e1c4` = "CONN OWNERSHIP
ISR", `0x0090e020` = "...light handler".

**Consequences for FW-1:** the patch code shares the WM core's address
space and is invoked as plain functions (ULM2 mixed pointer table,
ROM thunks tail-calling gp slots). wm0 can now call patch functions
directly: set `gp = 0x02212800`, then `jalr` to the dispatcher
(`0xe0020a9e`) or any sec-1 entry. The fw79 experiment (wm0 v74) does
exactly that — call the dispatcher with api 0 (`_scif_init_internal`)
and read back the hook slots: stock ROM values overwritten with
`0xe00200b0/0xe00201a0/0xe0020182/0xe002015e` + queue state 1 would
prove patch execution on the WM core.


### 8.15 fw79 RESULT: the patch code EXECUTES on the WM core (gp = 0x02212800 confirmed live)

Fired 2026-12-30 (wm0 v74, `st[96]=109`, clean vendor restore). wm0 set
`gp = 0x02212800`, saved ra/gp/s0-s11, and called the feature dispatcher
`0xe0020a9e` with api 0. Results:

| Item | Before | After | Verdict |
|:--|:--|:--|:--|
| FIFO-writer slot `0x02200504` | `0x00813c6a` | **`0x00e00200b0`→`0xe00200b0`** | overwritten ✓ (prediction exact) |
| LISR slot `0x0220051c` | `0x00813a8a` | **`0xe002015e`** | overwritten ✓ |
| API3 slot `0x022003a0` | `0x0080ceb0` | **`0xe0020182`** | overwritten ✓ |
| API2 slot `0x0220039c` | `0x0080ceb8` | **`0xe0022718`** | overwritten — but with the **RX message-intake handler** (§8.6), NOT fw73's predicted `0xe00201a0`; the init installs the RX-side API-2 target live |
| Queue state `0xe00264fc` | 0 | `0x3fda3fd0` | **corrupted** (expected 1) |
| Logger slot `0x02200640` | `0x0081b672` | `0x3fd23fca` | **corrupted** (init should not touch it) |
| `st[121]` / `st[7]` HB | — | `0xe0027958` / 1 | **wm0 died right after the call** (HB frozen at 1; the garbage words smell like trap diagnostics / frame data) |

The BEFORE values matching the fw57 stock predictions at the derived
absolute addresses is the live confirmation of **gp = 0x02212800**.
Three of four hook slots overwritten with exactly the predicted sec-1
addresses proves:

1. Patch sec-1 code is **executable by the WM core** (shared address
   space, plain function calls — no separate-core mystery).
2. `_scif_init_internal` ran to at least the hook-install stage.
3. The API-2 slot lands on the RX intake handler — the RX-side init
   (§8.6) is chained into (or merged with) the feature init.

**Side effects to harden before chaining further calls (fw80 plan):**
the queue state, logger slot, and wm0's own living block were corrupted
by values resembling frame data / diagnostics (`0x3fxx3fxx`,
`0xe0027958`), and wm0 trapped immediately after the call returned.
Candidate causes, in order: (a) the patch code enabled an SCIF/timer
IRQ that fired the moment wm0 resumed (no handler → trap); (b) the
patch code's stack frames overflowed wm0's stack region into the
window/living-block area (`0x0041401c`/`0x00417924`/`0x0041775c` are
all within ~15 KiB of each other); (c) the RX-init hook installer read
uninitialized gp slots (`gp-0xa574/78/7c` timer handles) under wm0 and
wrote garbage onward. fw80 should: run the call on a **dedicated large
stack** (far from 0x0041xxxx), **mask/disable IRQs around the call**,
pre-zero the gp slots the installer reads, and re-check whether queue
state 1 then sticks and wm0 survives (HB increments).


### 8.16 fw80 RESULT: the init call NOTIFIES (wakes) the MCU — and the notify mechanism is found

Fired 2026-12-30 (wm0 v75, hardened: CR9 heartbeat reads removed, gp
timer slots pre-zeroed, IRQs masked, extended stack `0x0091fd08`).
Results:

1. **wm0 SURVIVED** — HB incremented 0xe14 → 0x10d1 across 3 s
   (~235 passes/s, the heartbeat's designed rate). The fw79 killer
   (CR9 re-read trapping forever after the patch init gated the 0x8002
   ICAP space) is fixed by removing those reads.
2. **The before-state was pristine** (slots = fw57 stock values, queue/
   timers/logger all zero/clean) — gp = 0x02212800 and the slot map
   re-confirmed.
3. **After the call, everything is 0x3fcx3fxx-pattern garbage — and it
   EVOLVES** (queue after `0x3fcf3fd3` vs delayed re-read `0x3fd83fc6`):
   an ACTIVE WRITER is running. With WM-core IRQs masked and wm0's own
   heartbeat verifiably ticking, the writer is the **MCU core — woken
   by the init call**.
4. **wm0's post-call flow derailed**: st[96] stuck at 112 (calling),
   no trap recorded (st[8]/st[9] = 0), the after-reads/delayed writes
   never landed as wm0 wrote them. The patch code's return path jumped
   elsewhere (heartbeat loop still runs — consistent with a handoff, or
   a corrupted indirect jump; the same uninitialized-pointer theme
   below).

**The notify (wake doorbell) mechanism, decoded:**

- `_scif_init_internal` (`0xe002099c`) FIRST logs, then calls the
  **gp-0x12190 hook with (a0=0x5014, a1=0x11111111)** at `0xe00209c6`.
  Under wm0 that hook = ROM `0x81d412` — a **12-byte-record ring
  enqueuer** using gp slots: ring base `gp-0xa2b8` = `0x02208548`
  (value `0x0220baf4`, valid ULM2, ROM-initialized), ring index
  `gp-0xa2a4` = `0x0220855c` (value 0x23), flag `gp-0xa2bc` = 0. The
  notify record landed at `0x0220baf4 + 35*12` = `0x0220bc80` — this is
  the MCU wake/notify doorbell.
- init then checks queue state (skip if != 0), calls a ROM function
  near the `0x813dxx` thunks, installs the four hook slots, **calls
  `0xe0022838` (the RX-page hook installer — why API2 ends up at the RX
  intake `0xe0022718`)**, zeroes the queue fields, sets **state = 1**,
  clears `0xe00264c4/c8+0..0xc`.
- **Hazard found**: at `0xe0020a58` init loads a pointer from
  **`0xe0024038`** (sec-1 data, never dumped, uninitialized under wm0 =
  power-on random) and does `sh zero, 0(a5)` — a **2-byte zero write to
  a random address**. More uninitialized-pointer writes of the same
  family explain the corruption spray.

**Strategic consequence for FW-1**: the patch code is callable as a
LIBRARY from wm0 (fw79 proved execution; the hook slots install
correctly). The MCU core does NOT need to be woken for wm0 to drive the
SCIF hardware — waking it (via the notify doorbell) only unleashes
patch code running without vendor-WM context. The controlled next
experiment (fw81): **pre-set gp-0x12190 to the ROM no-op `0x80eb6e`
(silent init) and pre-set `0xe0024038` to a safe scratch pointer**, then
call api 0 — expected: clean queue state 1, slots installed, no spray,
wm0 fully alive through st[96]=115. With that baseline, the responder
transactions (enqueue → TX engine → RX registers) can be driven by
calling the patch functions directly, MCU dormant.


### 8.17 fw81/fw82 RESULT: silent init WORKS — and the window "garbage" is the ICAP capture engine

**fw81 (wm0 v76, silent pre-sets + fw80 hardening):** the call did not
return (sentinel absent, st[96] stuck at "calling", no trap record)
while the heartbeat ran — the fw80 hardening itself derails the call
(the gp-timer pre-zero is the prime suspect: the RX-init installer
writes zero timer handles, and a later timer op with handle 0 likely
bus-hangs/resets without a trap record). The window's after-region
held 0x3fcx3fxx-pattern data the call never wrote.

**fw82 (wm0 v77 = fw79's returning context + the two silent pre-sets):**
decisive success —

- `st[96]=127` (done), **the call RETURNED**; slots after =
  `e00200b0 / e002015e / e0020182 / e0022718` — **all four predicted
  sec-1 addresses, exact**; queue state after = **1, clean**; ring idx
  before = `0x23` (doorbell record count intact).
- The window's after-region ([32..)) still held the 0x3fcx3fxx pattern,
  but the **double host read 10 s apart was byte-identical (STATIC)** —
  not an active writer. Reinterpretation: **the patch-init chain
  re-triggers the ICAP capture engine, whose DMA writes IQ samples
  (I/Q u16 pairs near mid-rail DC ≈ 0x3fc0-0x3fe9) into the capture
  window region `0x00414000`** — the same region wm0 uses as its dump
  channel. The engine ran to completion (fixed sample count) before the
  host read, hence static. st[93]/st[95]/st[121] overwrites (0x100 /
  0x003f003f / 0xe0027958 — the last identical in fw79 and fw82) are
  the same DMA's collateral into the living-block page.
- fw79's dst[28] "corruption" (done magic overwritten) and fw80's
  "evolving spray" get the same explanation; the fw80 "MCU wake spray"
  theory is retired (the notify record WAS enqueued in fw80, but no
  evolving writer was ever demonstrated — the capture DMA explains all
  the data).

**Strategic consequence**: the init chain can TRIGGER the capture
engine — the very mechanism the IQ SDR goal needs. wm0 + silent init +
a deliberate capture trigger = the first potential open-FW IQ capture
path (samples DMA into the window, host reads them via rawbar). The
sample values seen so far are DC-near-mid-rail (idle RF path); gating
the RF path properly is the follow-on.

**fw83 plan (wm0 v78)**: after the call returns, immediately
**disarm the engine** (`ICAP_CR0 = ICAP_IDLE`, 0x80023090 ← 0x400, the
boot recipe) before the after-reads, so the dump lands clean; log CR0
readbacks; keep the sentinel + boot counter (now DMA-free, st[93]
becomes trustworthy); phase tags make a faulting CR0 write visible
(st[96] stuck at "disarming" = 0x8002 writes gated post-init).


### 8.18 fw83 RESULT: silent init fully verified — the SCIF responder foundation is live

Fired 2026-12-30 (wm0 v78, `st[96]=135`, zero traps, clean vendor
restore). The post-call disarm (`ICAP_CR0 = IDLE` — the write does NOT
fault post-init, unlike reads) stopped the capture DMA before the
after-reads, and the dump came back clean:

| Item | Value | Verdict |
|:--|:--|:--|
| Hook slots after | `0xe00200b0 / 0xe002015e / 0xe0020182 / 0xe0022718` | all four predicted ✓ |
| Queue state `0xe00264fc` | **1** (delayed re-read: still 1) | clean init ✓ |
| Queue `+0x20` word | 2 | (wake_arg/idx region — benign) |
| ctl_state `0x7c05b150` | **2** | the init helper's link-up write ✓ (TX-engine gate open) |
| Logger slot | `0x0081b672` unchanged | no corruption ✓ |
| Notify slot | `0x0080eb6e` (the no-op) | init left it ✓ |
| Pointer slot `0xe0024038` | `0xe0027368` (our scratch) | init only reads it ✓ |
| RX staging / tx counter | 0 / 0 | dormant, as designed ✓ |
| Notify ring idx/base after | **0 / 0** (was 0x23 / `0x0220baf4`) | **the SCIF hardware-init hook chain (ROM `0x813dac` -> gp-0x1230c/...) RESETS the notify ring** — new knowledge, benign |
| Window double-read (t, t+10 s) | identical | DMA stopped ✓ |

Residual: the call-period DMA burst still landed its tail on four
late-written words (`dst[50]`/`st[121]` = `0xe00279a8` = msg-pool END,
`st[95]` = `0x003f003f` = the f040 value, `st[93]` = `0x100`) — the
engine completed its fixed sample count during the call; everything
read after the disarm is stable.

**What this proves**: with the MCU dormant, wm0 can bring the patch
SCIF subsystem fully up by calling `_scif_init_internal` — queue state
1, ctl_state 2 (the TX engine's gate), all hook slots installed, RX
staging clean. The SCIF protocol stack (enqueue → TX engine → FIFO
portal → RX parser) is now callable as a library from open firmware.
**fw84 plan (wm0 v79)**: the first responder transaction — manually
write one queue slot (28 B layout decoded: pending/progress/header at
slot+8), call the TX engine `0xe0020f04` (ctl_state==2 gate now
satisfied), observe the portal counters (`0x7c08f058` word counter,
`0x7c08f078` byte counter, `0x7c08f048` free space, `0x7c08f05c`
status) and the slot's progress accumulation. Keep fw83's disarm and
pre-sets; expect the same clean-dump behavior.


### 8.19 fw84/fw85 RESULT: the engine call completes — but the post-engine readback is corrupted (fw86 probe designed)

**fw84 (wm0 v79)**: the TX-engine call `0xe0020f04` **completed without
trapping** (`st[96]=144`, zero trap records, wm0 alive, HB ticking);
silent init re-verified (4/4 slots, queue state 1); the manual slot
write logged correctly. But every readback from word [32) on came back
as the 0x3fcx3fxx pattern.

**fw85 (wm0 v80, DMA-hardened: post-engine re-disarm + second-pass
rewrite + first-pass copy)**: same story — `st[96]=147` (full sequence
including the re-disarm), no traps, wm0 alive, but:

- Pre-init reads ([20..24): logger/rxbuf/f058/irqmsk) — **clean**.
- Post-init ULM2+patch-SRAM reads ([24..32): slots, queue) — **clean**
  (4/4 predicted, state 1).
- Post-init REGISTER reads ([32..36): ctl/irqmsk/free/sta) — **garbage
  — including `0x7c08f02c` which read clean (0) 3 phases earlier at
  [23]**. Same address, clean then garbage.
- Everything from [43) on (pre/post-engine counters, queue, slot
  readbacks, hook slot, done magic) — garbage; the first-pass copy
  [57..67) is **word-for-word identical** to the second-pass values.
- All garbage words are f32s in [1.4, 1.9] (u16 halves confined to
  0x3fb8-0x3ff3, just under 2^14) — formatted data, not random SRAM.

Three candidate explanations remain, and fw86 separates them:

1. **Broken read path**: reads return the same garbage for every
   address after some phase (the identical first/second passes fit);
   something in the init/engine sequence changes how loads behave.
2. **Active writer**: an MCU-like consumer woke on the slot pending=1
   or the FIFO push and rewrites the queue/registers/slots with its own
   state (the f32-range pattern would be its data); both passes read
   the same stabilized values.
3. **Window DMA sweep**: the capture engine's sample DMA clobbers the
   dump words written before the sweep passes (monotonic frontier fits
   the clean/garbage boundaries); the identical copies would then
   require the sweep to write identical data to both regions (ring
   wrap of a static DC buffer — possible but strained).

**fw86 probe (wm0 v81) design**: interleaved stability reads — read
{queue state, irqmsk, f058, slot w0} three times each with delays at
FOUR checkpoints: (a) after init+disarm, (b) after the slot write,
(c) after the engine call, (d) after a final re-disarm+delay. If the
same-address values evolve across repetitions within a checkpoint →
active writer; if garbage appears identically at every repetition →
broken read path; if only the WINDOW words are garbage while the same
reads into a second offset region stay clean → DMA sweep. Also read
back the slot words immediately after writing (store verification) and
log CR9/CR0 write-only states around each checkpoint.


### 8.20 fw86 RESULT: gentle probing is CLEAN — the garbage was transient; the engine early-returned

Fired 2026-12-30 (wm0 v81, `st[96]=158`, zero traps, wm0 alive). The
four-checkpoint stability probe came back **completely clean**:

- Queue state = 1, 3x stable at ALL four checkpoints (A post-init,
  B post-slot-write, C post-engine, D post-re-disarm); irqmsk = 0 3x;
  ring idx = 0x23 stable; verdict (queue==1) = 1 everywhere.
- Living-block self-test (st[91] = 0xA5A5A5A5) and .bss self-test
  (0x5A5AA5A5) read back correct at every checkpoint — wm0's own
  read/write paths are intact.
- CP-B slot readback = the written words verbatim, mismatch count 0
  (mirrored to st[107] = 0) — **the manual queue slot store landed and
  reads back clean**.
- The done magic (window [120]) is INTACT — **no DMA sweep this fire**.
- st[95] (sentinel) was clobbered to 0xFFFFFAFE by the known
  deterministic patch-code garbage-pointer writes (fw82-85's
  st[93]/st[121] pattern); st[121]/st[107]/window all intact.

**Resolutions:**

1. **The fw84/85 garbage was a TRANSIENT disturbance** (the capture
   engine's DMA sweep — timing-dependent per fire), not a broken read
   path or a persistent active writer: identical operations under
   gentle delayed probing (3x reads, ~8 ms delays) produce clean,
   stable values everywhere. The fw85 "identical first/second passes"
   is explained by the sweep writing the same sample data over both
   regions (ring re-write of a static DC buffer) or by both passes
   landing inside the disturbance window.
2. **The dump protocol must use gentle probing**: delayed repeated
   reads + in-register verdicts + a done-magic integrity check.
   Immediate tight read bursts (fw84/85 style) land inside the
   disturbance window.
3. **The TX engine EARLY-RETURNED in fw86**: f058 = 0 at every
   checkpoint — the engine call completed (no trap) but pushed nothing
   to the FIFO. Preconditions to verify (fw87): ctl_state (fw83 saw 2
   post-init; fw86 did not read it), TX idx (queue+0x21), slot pending
   semantics (w0 = 1 confirmed landed), free space (f048 = 0x10001000,
   [23:16] = 0 — the engine's "FIFO empty" workaround condition), and
   the engine's lock. Next step: offline RE of the engine's exact
   early-return checks at `0xe0020f04` (disassembly on hand), then a
   targeted fw87 with the preconditions read gently before/after the
   call.

Note: fw86's ring idx read 0x23 (unchanged) where fw83's post-init
read saw 0x0/0x0 — the hw-init hook chain's ring reset is
non-deterministic or fw83's read landed in the disturbance window;
re-verify in fw87.


### 8.21 fw88/fw89 RESULT: the wm0-driven SCIF TX primitive is LIVE (counted frame on the wire)

**fw88 (wm0 v83, direct portal write, no wake RMW):** the dump was
completely clean (no sweep, double-read SAME, done magic intact, zero
traps) and silent init fine (ctl=2, q=1, ring=0x23) — but the SCIF
block had been **reset by fw87's hang-induced driver reload storm**
(the quirks-documented 00020008/16 timeout -> "Loading firmware patch"
cycles): f048/f070/f078 all read 0 (fw87's residual 0x44000034 gone).
The 3-word portal write was NOT counted in-fire.

**fw89 (wm0 v84, + wake RMW):** PRE showed a healthy block again —
f048=0x10001000, wake registers already 0xff3f (the vendor-fw restore
at the end of fw88 re-initialized the SCIF block; the wake RMW was a
no-op), and **f078=0x44000040: fw88's held 12 bytes had been counted
late (52 residual + 12) with the 0x44 magic latch set** — the writes
were held while the block's TX path was disabled (f048=0) and flushed
once the vendor restore re-enabled it. fw89's own 3-word write then
counted immediately:

| Counter | PRE | POST | Delta |
|:--|:--|:--|:--|
| `0x7c08f058` word counter | 0 | **4** | +4 for 3 words (counting quirk — see below) |
| `0x7c08f078` [magic \| bytes] | `0x44000040` | **`0x4400004c`** | **+12 bytes = the frame** ✓ |

Verdict v2 (f078+12) = 1, st[107] mirror = 0x2. v1 (f058+3) read 0 —
a false negative from the over-strict expectation: the word counter
moved +4 for a 3-word write (fw75/77 saw 1:1 on 4-word writes; the
+1 overhead quirk is unresolved — possibly a status/padding entry or
a flush artifact of the held fw88 bytes).

**Established facts:**

1. **wm0 pushes real SCIF frames the hardware counts** — the TX
   primitive is live (direct portal write, bypassing the engine).
2. **The SCIF block can be in a TX-disabled state** (f048=0 after a
   reload storm): writes are HELD (not dropped) and flush when the
   block re-enables (vendor-fw boot does the re-init). Counters can
   lag a fire boundary.
3. The engine main path (fw87) still hangs on flow control — the
   direct write is the responder's TX path for now; the engine's
   value-add (progress/timers/completion callback) stays parked until
   the peer drains or the MCR workaround path is exercised.
4. Wake registers persisted 0xff3f across the fw88 reset (they are
   outside the reset domain that zeroed f048/f070/f078).

**Next:** RX-side observation (poll `0x7c08f070/078` + the RX FIFO
hazard range after a write, looking for any loopback/peer activity),
then the responder contract proper: what the peer of the type-B port
actually is (dormant MCU vs external), and whether the held-write
flush behavior can be leveraged for a queue-free TX ring.


### 8.22 fw90 RESULT: RX side is static, the TX FIFO HOLDS the frame, and the registered MCU functions are PHY/config accessors

Fired 2026-12-30 (wm0 v85, `st[96]=187`, page readback 0 mismatches,
sentinel 0xCAFE intact, zero traps, wm0 alive, double-read SAME).

**TX counted again, immediately**: f078 `0x4400004c → 0x44000058`
(+12 bytes — fw89's +12 persisted in PRE, so the counters survive
across fires and the write counted in-fire this time); f058 0 → 4 —
**the +4-for-3-words quirk reproduced exactly** (fw89 also +4), so it
is systematic, not a fluke (likely a status/padding entry or a
flush artifact — parked).

**The hazard-range readout is the star**: `0x7c08f054` (TX portal)
reads back **`0x28ea0000` — our frame's last word**. The TX FIFO
**HOLDS the frame** (no peer drains it) and the portal is readable.
`0x64 = 0x4441` (the known constant); everything else in
`0x50-0x6c` reads 0.

**RX side: completely static.** Three observation time points (~1 s
apart) word-for-word identical: f070 = 0xff, f078 = 0x44000058,
f05c = 0, rxbuf = 0, queue state = 1. No loopback, no peer activity —
the type-B port's peer does not respond (dormant MCU or unwired).

**Done-magic collateral lesson**: dst[2108] = `0x004150f0` (inside
the `0x00415000` MCU-heartbeat/capture area) and st[121] both read
0 — clobbered by the known collateral writers (capture-area ticks +
the patch garbage-pointer writes that target st[93]/st[95]/st[121]).
wm0's flow completed (st[96]=187, st[107]=0 stuck). **Rule: place the
done magic away from `0x004150xx` and st[121].**

**The two dumped pages (0xe0029000 / 0xe002a000, both 100% nonzero,
no strings — pure code) identify the ULM2-registered MCU functions:**

- `0xe002902e` — tiny accessor stubs: `lbugp a0,[gp-0x258c]` (get a
  byte) / `sbgp a1,[gp-0x2596]` guarded by a state==5 check.
- `0xe002904c` — a **5-entry config table reader**: indexes a table
  at **`0xe0043c18`** (a NEW region — 0xe004xxxx, outside sec-1's
  0xe0020000-0xe0037fff) and copies bytes out per arg a1 ∈ {3,4,5}.
  The WM side can call it to read MCU config/version data.
- `0xe002a140` — **hardware status readout + DFE/PHY poke**: reads
  bytes from the **`0xe0055xxx` status block** (+0x29, +0x2b, -0x65,
  -0x90 — another new region), logs them via the logger hook with a
  format at `0xe0043a38`, writes flag 1 to `0xe0054b6e`, then writes
  `0x95` to **`0x830ad400`** — the `0x83xxxxxx` DFE/PHY register
  space (the space whose host reads are gated, quirks).

**Interpretation**: the ULM2 mixed pointer table registers the MCU's
**PHY/DFE control and config-query accessors** — the WM→MCU handoff
for RF work. For the IQ SDR goal this is the command surface: whatever
drives the DFE/PHY (0x83xxxxxx) and the 0xe0055xxx status block goes
through MCU code reachable by calling these registered functions with
gp set. Next RE targets: the `0xe0043c18` table contents, the
`0xe0055xxx` status block layout, and the `0x830ad400` register's
role (one new page-dump fire covers 0xe0043000/0xe0055000; 0x83xxxxxx
needs the HIF path or an MCU-side reader).


### 8.23 fw91/fw92 RESULT: the patch area is the MT6639 PHY CALIBRATION subsystem

**fw91 (wm0 v86)** dumped all three pages readback-verified (0
mismatches — `0xe004xxxx`/`0xe005xxxx` ARE WM-core readable) but its
st[96]/st[100]/st[121] showed fw90's values: a **fw90 block leftover
tail** (the v85→v86 cut matched an earlier duplicate `stw(96, 187)`
anchor, leaving fw90's final-state writes executing after the fw91
block) clobbered the three st words and 9 words of page 3. Removed in
v87.

**fw92 (wm0 v87, refire) — fully clean**: st[96]=192, st[101]=2,
st[100]=3080, st[107]=0, double done magic (st[121] + word[5])
intact, zero traps, HB ticking, double-read SAME.

**Page analysis (the payoff):**

- **`0xe0043000` = the PHY calibration (CAL) module**, with vendor
  source paths leaked in the string table:
  `nonopen_patch/wf_wm/cal/6639/hal_cal_flow_rom_patch.c` and
  `hal_cal_manu_rom_patch.c`. Strings cover: eFuse processing
  (`Efuse Proc Efuse(%x)WF(%d)Reg(%x)...`, `phyCalRfAdieEfuseSetting`
  `ce Bypass!`), `CAL_VER Check Fail/Pass`, backup calibration data
  (`g_fgPhyCalUseBackupData`), calibration pause/skip flags
  (`g_fgCalPause`, the format at `0xe0043a38` that `0xe002a140`
  logs), **DPD/EPA gain mode** (`Cal:DPDEpaGainMode Rom %x %x %x`),
  **trace loss** (`Cal: Trace Loss rom ...`), **TX downlink
  protection** (`TxDnlProtectionEnable`,
  `CAL_PROTECTION_LOG_HIGH: RFANT[%d] PGP[%d] BW[%d] ...`), RC-start
  register values (`RC start: 0xe51/0xE59`), and the calibration
  function names `Patch_hal_cal_flow_Init`,
  `Patch_phyCalPwrOnRomCal`, `phyCalDo`, `Patch_halPhyCalFlowInit`.
- The "5-entry config table" at `0xe0043c18` (read by the ULM2-
  registered `0xe002904c`) = **{4 ULM2 pointers `0x02210271-74`, the
  status-block pointer `0xe0054f70`}** followed by the
  `Patch_hal_cal_...` string — calibration context handles, not a
  byte table.
- **`0xe0055000` = calibration status**: 19 nonzero words — sync-like
  `0x00115577` ×2, `0xf0007300` ×2, and a structured 12-record table
  `0x08{0c..10}22{02..05}` (bank/index records), plus `0x00850000`.
  The status bytes `0xe002a140` reads (+0x29/+0x2b) are currently 0;
  the flag at `0xe0054b6e` reads **1**.
- `0xe0054000` is mostly empty (two stray strings).

**Strategic significance**: the registered "MCU functions" are the
**PHY calibration accessors** — the RF tuning/calibration surface
(eFuse, gain modes, DPD/EPA, antenna/power/bandwidth protection,
per-bank calibration records). For the IQ SDR goal this is exactly
the control plane the RF front-end needs: RF tuning commands go
through the calibration flow (hal_cal_*), whose state lives in the
0xe0055xxx status block and whose context handles the WM side can
read via the registered `0xe002904c`. Next: map the 4 ULM2 pointers
(`0x02210271-74`) and the calibration record table semantics, then
the responder RX/response leg can command calibration states.


### 8.24 fw93 RESULT: the ULM2 CAL context = a ROM/sec-0/wm0 callback registry + the four status bytes

Fired 2026-12-30 (wm0 v88, `st[96]=200`, 1544 words, 0 mismatches,
double magic intact, zero traps, double-read SAME). ULM2
`0x02210000-0x022105ff` is dense active memory (170-198/256 nonzero
per page). Findings:

- **The four CAL status bytes read {0x00, 0x01, 0x00, 0x01}**
  (`0x02210271-74`; word `0x02210270` = `0x00010001`, word
  `0x02210274` = `0x00000001`). These are what the ULM2-registered
  reader `0xe002904c` returns to the WM side. Candidate semantics
  from the CAL string set (`g_fgCalPause`, `g_fgPhyCalUseBackupData`,
  `SkipCal`, `bCalComplete`) — mapping needs the writer-side code
  (disassemble the 0xe0043000-page CAL code for stores to
  0x02210271-74).
- **A callback-registry pointer table sits at `0x02210240-0x02210250`
  and repeats at `0x02210540-0x02210550`** (same five ROM pointers
  `0x00845ebc/fb8/f24/f48/eea` + `0xffffffff` in both copies).
- **The `0x02210500-0x0221053c` block is a mixed pointer table**:
  sec-0 code pointers (`0x009041d0`, `0x0090423c`, `0x00904cc2`,
  `0x00904464`, `0x0090494e`), ROM pointers (`0x0084471c`,
  `0x00844a62`, `0x008453a6`, `0x008456da`, `0x00845406`,
  `0x00845398`, `0x0084026c`, `0x00845cee`) — **and `0x0091c000`,
  wm0's own entry address**, at `0x02210524`. The platform's handler
  registry already knows about the FW_START override slot.
- Flag-byte runs (`0x00000101`, `0x01010000`, `0x01010101`) precede
  the CAL bytes; `0x02210290` holds a ULM2 pointer (`0x02211130`)
  with `0x14` at `+4`; `0x022102ac` = `0x00036c40` (a size? 224320).

**Next**: disassemble the CAL module code on the fw92 pages
(0xe0043000) for writes to 0x02210271-74 to pin the four bytes'
semantics; then the responder RX/response leg experiment (fw94).


### 8.25 fw94 RESULT: the CAL data pages — PhyAction command dispatch + record tables

Fired 2026-12-30/31 (wm0 v89; first run read only 1544 words — a
fire-script escape mismatch; refire with the 3080-word read: all
three pages clean, st[96]=205, st[107]=0, double magic, zero traps).

- **`0xe0044000` (649/1024 nonzero) = the TxFlatness/PhyAction CAL
  module.** Strings: `Enter/Exit TxFlatness Cal`,
  `BB1_Log SX[%d] Freq[%d] Ddie-WF[%d] Adie-WF[%d] Group[%d] BW[%d]
  TBL[%d] RfAntIdx...`, `LinkBudget Now is: DPC[0x%x] RFGC_A[0x%x]
  RFGC_G[0x%x]`, `(EPA) Vdet Slope (u1.6)`, `Flatness Cal Result ...
  Main Tap ~ 0x200 ?`, antenna enable (`ANT:%s,No:%x,En:%x,TSSI:%x,
  D0..D3:%x`), FEM control (`u1LnaEn_G/A u1PaEn_G/A FemIdx FemG...`),
  eFuse FEM gain (`eFuse read fail, eFEM number not get`), and the
  PhyAction command surface:
  `PhyAction: prPhyCalCmd->ucCmd(0x%x), NVRAM_Len(%d), Cal_Len(%d),
  Connfem_Len...`, `HAL_PHY_ACTION_MAGIC_NUM error`,
  `g_ucCalSaveResult`, `g_ucSkipCal`, `Enter BK/RS` (backup/restore),
  `HAL_PHY_ACTION_TAG_FEM only`, plus function names
  `Patch_hal_phy_Init`, `Patch_halphyHandleRomCmd`,
  `_halPhyHandleRomCmdComFem`, `halPhyHandleEfuse`,
  `_halPhyHandleNvram`, `halPhySendRomEvent`, `_PhyRomdumpMemory8`.
- **`0xe0045000` = all zero at this point** (runtime scratch the CAL
  code references; populated only during an active cal run).
- **`0xe004b000` (797/1024 nonzero, no strings) = the PhyAction
  command dispatch + record storage**:
  - `+0x048..0x06c`: **10 handler pointers into the 0xe0029xxx page**
    (0xe002a2d0, 0xe0029d78, 0xe0029b96, 0xe0029bec, 0xe0029c22,
    0xe0029c58, 0xe0029c8e, 0xe0029d0c, 0xe0029d42, 0xe0029cc4).
    All ten share a prologue: `lw/twi 0xe0054f9c` counter **increment
    (a command counter)**, then dispatch on the first byte of the
    argument struct (`lbu a1, 0(a0)`): commands 0..2 direct, or
    `(ucCmd-7)&0xff` in 1..N — matching `prPhyCalCmd->ucCmd`.
  - `+0x0bc..0x0d8`: 8 record descriptors `0x000102{08,07,01,02}` /
    `0x000103{08,07,01,02}` (the bytes `0xe00290ac` reads).
  - The big runs (+0x15c..0x77c, +0x7dc..0xc00) are **u16-field
    record streams**: stride-4 offset chains (0x78d0, 0x78d4, ...
    0x7ab0, 0x7ac0, ...) tagged `0x0e00`/`0x0e10`, plus stride-8
    index lists (0x11, 0x19, 0x21, ...) — per-channel/per-band cal
    record tables (offsets point past the page = into a wider NVRAM/
    cal-result area).
  - `+0x000` = 0x006c42d8 (7095000 — a length/checksum-like word).

**Strategic significance**: the WM-side registered functions
(`0xe0029000` reader, `0xe0029050/5c/66/ac` status accessors) and
this dispatch table complete the **PhyAction control loop**: a caller
passes a `prPhyCalCmd` struct (ucCmd + NVRAM/Cal/Connfem lengths) and
the handlers run cal commands (TxFlatness, antenna/FEM, eFuse,
backup/restore) recording results in the 0xe004b000/0xe0055xxx
tables. For IQ SDR this is the RF-front-end command interface:
antenna select, PA/LNA enable, gain (FEM/RFGC), TxFlatness/link
budget — exactly the knobs an external RF capture chain needs.
Next: the responder RX/response leg (fw95) can now carry PhyAction
commands over SCIF; and the cal record offsets (0x78d0+...) suggest
dumping the wider NVRAM/cal-result area they index.


### 8.26 fw95/fw96 RESULT: the live RX-infrastructure baseline + the loopback verdict is final

**fw95 (wm0 v90) — the race it lost.** The silent-init call chain
RE-TRIGGERED the ICAP capture engine: its sample DMA (IQ u16 pairs
~0x3fcx3fxx, mid-rail DC) swept the whole 0x00414000 window AND
clobbered the living block (st[3..5] random, st[100]=0x10703875,
st[107]=0xDE7927AA, HB frozen at garbage). st[96] froze at 211 while
the sentinel st[95]=0xCAFE proves the init HAD returned — the single
post-init CR0=IDLE write lost the race (fw89/90's identical sequence
won it; the trigger is timing/state-dependent, not deterministic).

**fw96 (wm0 v91) — hardened, fully clean.** CR0=IDLE re-written at
8 phase boundaries (pre-init, post-sentinel, post-settle, 5 section
starts) + a post-settle header self-heal. Result: st[96]=227, 480
words, st[107]=0 mismatches, zero traps, HB ticking, double-read
SAME — no sweep. Findings:

1. **The RX-side init chain RUNS under the silent init**: the API-2
   hook slot (gp-0x12464 = 0x0220039c) reads back **0xe0022718** —
   `_scif_init_internal` sets 0xe00201a0, and only the RX-side init
   `0xe00227fc` repoints it to the message-intake handler. Live
   confirmation of the §8.6 decode.
2. **Full live baseline** (first time): queue 0xe00264fc has exactly
   TWO nonzero words in 64 — `+0x00 = 1` (state init) and `+0x20 = 2`
   (byte field; tx_idx/rx_idx at +0x21/+0x22 = 0, seed +0x18 = 0,
   timers/counters 0xe00264e4..f8 all 0). ctl_state = 2. Hooks:
   api3 = 0xe0020182, FIFO-writer = 0xe00200b0, LISR = 0xe002015e
   (all as predicted), notify = our planted ROM no-op 0x80eb6e
   (NOT reset by the hw-init hooks this fire), logger = ROM 0x81b672,
   notify ring base/idx = 0x0220baf4/0x23 (the fw57-era values —
   the ring was reset by the init chain). Staging (0x110 B) and pool
   entries 0-4: ALL ZERO (the RX-side init memsets the pool). The
   init pointer slot 0xe0024038 still reads our planted 0xe0027368.
   Registers: f048 = 0x10001000 ([23:16] = 0), f054 portal holds
   0x28ea0000 (fw95's last frame — SCIF regs persist across fires),
   f078 = 0x44000058 (the fw90-era cumulative byte count 0x58 —
   fw95 died before its portal write, fw91-94 write nothing),
   f070 = 0xff, f074 = 0x00ff0000, irqmsk = 0, peer = 0x300.
3. **The planted test message SURVIVES idle** — engine gated (queue
   state 1 ≠ 3, PUMP off): entry 0 keeps `0x00200001` (in_use=1,
   size=0x20) and type=2 through settle + portal write + settle.
   alloc/cur counters stay 0 (nothing was consumed or allocated).
   BUT: the entry's `+12` word (the w12 marker field) was
   overwritten with **0xe00279a8 = the pool END pointer** within
   microseconds of the plant (between the write and the immediate
   readback) — a pool-walk/link routine in the init's async tail ran.
   The same collateral class hit the st page: st[95] = 0xe0027a55
   and st[121] = window word [5] = **0xe0027958 = pool entry 19's
   base** — all three are pool-region pointers, so the done-magic
   detection must rely on st[96]=227 + st[100]=480 + st[107]=0
   (which held), with the double-placed magic as best-effort.
4. **Loopback verdict FINAL**: after the gentle portal write
   (f058 +4 words — the 3-word-write quirk reproduced; f078 0x58 →
   0x64 = +12 bytes), f070/f074 stay static, staging stays zero,
   the portal reads back the last word (FIFO holds), the planted
   entry is untouched, and the peer (0x300 otherOn) shows zero
   activity across both settles. **Own TX never loops back; the peer
   neither drains nor answers.** The RX/response leg needs an
   external peer OR a direct intake call (fw97: call the API-2
   handler with a0 = &entry0 — the live slot now holds 0xe0022718,
   and the fw7x-era dump's first word at that address (0x69379240)
   suggests re-dumping 0xe0022700-0xe0022740 live first, since the
   region may differ post-init).


### 8.27 fw97-fw100 RESULT: the intake call chain and the M-mode service boundary

Four fires (2026-12-31) mapped the patch-side RX consumption path up
to a hard architectural boundary.

**fw97 (wm0 v92) — the race diagnosis.** The init call's async tail
(pool memset → counters → api2 slot write → hook installer) races the
experiment sections: fw97 read the hook slot = 0, its planted message
was WIPED by the tail's pool memset before the post-plant readback,
and the call went to address 0 (hang; the re-armed capture engine
then swept the window — post-call sections 90%+ IQ-score). The live
region 0xe0022700 = the `" due to cache full:%d\n"` string tail
(ending 0xe0022717) + fw7x-identical bytes: the invalid halfword
0x9240 at the hook value 0xe0022718 and the real intake prologue
`lui s2, 0xe0026` (0xe0026937) at 0xe002271a — the region is stable
code+string data, not re-patched.

**fw98 (wm0 v93) — the tail poll works, the call traps.** Polling the
api2 hook slot until in-range confirmed the tail (hook0 = 0xe0022718
at poll 0; runtime target choice picked 0xe002271a correctly). The
call TRAPPED: st[8]=0x2000000b (cause 0xb = ECALL-FROM-M),
st[9]=0x30807092 (mepc = ROM 0x00807092) — the handler PARKED
(exception policy). The plant was wiped AGAIN despite polls=0 (a
second wipe source beyond the tail's memset).

**fw99 (wm0 v94) — ecall skip-resume.** The trap_handler gained an
ecall path (cause 0xb: record context, mepc+4, resume instead of
park). Result: **5 ecall skips counted (st[66]=5)** — the intake call
chain executes and reaches ROM service trampolines. But it still
froze at the call: the skips ran with mie=0 (the handler masks all
interrupts before the cause check) and the chain hung after the
skips.

**fw100 (wm0 v95) — the full autopsy.** mie banked at trap entry +
restored on the skip path; an 8-deep trap ring (st[40..47]=epc,
st[48..55]=a0) + three ROM window dumps (0x807000/0x809400/
0x813D00). The ring:

| # | epc | a0 | meaning |
|---|----------|------------|---------|
| 1 | 0x807092 | 0x00000001 | first service (pre-loop) |
| 2 | 0x8094a6 | 0x0080a0d8 | dispatcher service (ROM ptr arg) |
| 3-5 | 0x8094a6 | 0x0220039c ×3 | **retry loop**: a0 = the api2 hook slot |

Last context: a1=0, a2=0x114 (276), a3=0x02201ef0 (ULM2 pointer).

**ROM disassembly (from the fw100 dumps).** 0x807092 and 0x8094a6
are both true 32-bit `ecall` (0x00000073) preceded by `c.li a7, 0` —
**a7 = service number, a0-a3 = arguments: an M-mode monitor service
convention**. The 0x809400-region function is a message-dispatch
loop: it walks a struct chain (`c.lw a5,0xc(s1)` / `jalr` per-node
callbacks), calls the delivery service per pending item, with a
retry counter loop (`c.addi s1,-1` / `c.bnez`) around the ecall at
0x8094a6; the post-ecall `c.li a0,1` is the FAILURE return (the
retry loop confirms: non-delivery → retry ×3 → exhaustion). At
0x8094a2 a `c.beqz a5` branch skips the service entirely when a5==0
(a no-delivery path exists inside the dispatcher). After 0x8094b0 a
result==0 path dispatches command codes 0x4e7/0x4e8/0x4e9 via a ROM
helper at 0x81FDC-ish.

**The boundary (strategic).** In the vendor system the WM firmware's
own M-mode ecall handler IMPLEMENTED service a7=0 (the MCU
doorbell/notify delivery — the ring/ULM2-IPC mechanism). wm0 does not
implement it, so every delivery-requiring path blocks after retry
exhaustion. **The responder's RX consumption leg sits behind that
service boundary** — the intake call chain is proven to execute patch
code correctly (5 services attempted, args recorded) but cannot
complete without either (a) wm0 emulating service a7=0 (needs the
vendor handler's semantics — RE the sec-0 MCU dump / vendor RAM
code), or (b) finding a delivery-free path (the a5==0 branch).

Also pinned: the plant-wipe has TWO sources (the tail's memset AND a
second writer hitting pool entry 0 between plant and readback in
fw97-99 — value signature: full-entry zeroing); the f078 byte counter
persisted at 0x44000070 across fw99/fw100 (no portal writes in
either — the +0x0C vs fw96's 0x64 remains unexplained; counter
persists across fires per the known SCIF-register persistence).


### 8.28 fw101/fw102 RESULT: the vendor-service delegation works — and the MCU-ACK boundary is real

**Offline RE closed the handler chain first.** The ROM dump
(`research/mt6639_rom_800000.bin`) + `tools/rom_disasm.py` (the ROM is
**AndeStar V5 / RISC-V mixed** — the LBGP/LWGP/SWGP/addigp custom
family and the EXEC.IT/UITB codense halfwords decode only with this
tool) plus the fw57 live ULM2 dump gave the full trap-handler
contract:

- ROM trap entry **0x80AA00**: clears MIE, saves x1-x31 to ULM2
  **0x022086AC** (offsets: t0@4, t1@8, t2@0xc, s0@0x10 ... ra@0x78,
  gp@0x74, tp@0x70, sp@0x7c) and mstatus/mepc/mcause/mtval to
  **0x02208698**, then dispatches via slot **[0x0220025C]** with
  a0/a1 = trapped values, **a2-a5 = 0**, original t0/t1 in
  registers; on return it restores everything and mrets.
- **[0x0220025C] = 0x80B93A** (fw57 live) = a ROM **trampoline
  stub**: `lwgp a6, [gp-0x12598]` + `c.jalr a6` -> **[0x02200268]
  = 0x00901966** = the **sec-0 handler** (patch-MCU firmware, in
  `research/mt6639_patch_mcu_dec.bin`).
- The sec-0 handler (0x901966) runs the **ecall-a7=0 service**:
  guard helper (ROM 0x81D4AE, lock slot [gp-0x124ac]=0x02200354,
  live 0 = no-op), pointer helper (ROM 0x80DE1A), a 0x3c size check
  with a 0x14-byte record copy, then the service proper (ROM
  **0x80E0CC**): RMWs **[0x89050100]/[0x89050200]** (clear bit 1 —
  the 0x89xxxxxx capture/debug space!), calls **[0x022003E4](1)** =
  ROM 0x80D802, stores results to [gp-0xa474]=0x0220838C and
  [gp-0xa110c...]=0x02200DF4, sets [0x02209E4C]=1, and **builds
  byte records {0x20,0x23},{0x20,0x2D,0x20,...} at the 0x02209F85
  area** — the MCU delivery/wake payload. The stock ROM API2/API3
  handlers (0x80CEB0/8) are bare `c.li a0,0; c.jr ra` stubs.

**fw101 (wm0 v96) — delegation proven, first-ecall fault.** The
ecall path now mirrors the ROM entry's contract (full save-area
writes, gp from the trapped context, jalr [0x0220025C], mepc fixup
if the handler left it at the ecall, mie/sp restore) with a
DELEGATING re-entrancy guard. Result: the service was ENTERED — but
the first ecall (0x807092, **a0=1**, a service query, not a pointer)
was delegated too: the sec-0 handler passed a0=1 to the pointer
helper, which dereferenced it -> **LOAD ACCESS FAULT (cause 5) at
0x80DE1C** -> nested trap -> park. (st[8]/st[9] recorded it.)

**fw102 (wm0 v97) — the filter, and the final boundary.** Delegation
only for pointer-like a0 (>= 0x00400000). Result: ecall#1 (a0=1)
skipped cleanly; ecall#2 (0x8094a6, **a0=0x80a0d8**, a1=7,
a3=0x02201ef0) **delegated — and the service call never returned**.
No further traps (count stayed 2), st[96] frozen at 240, the window
swept again (the service's 0x8905xxxx RMW re-arms the capture
engine — the sweep signature returned). The service blocks
internally: it delivers/wakes the MCU and **waits for the MCU's
response — which never comes because the peer is dormant** (0x300
otherOn but not answering, per the §8.26 loopback verdict).

**The boundary, stated precisely**: the patch-side responder's
delivery leg ends at an MCU round-trip. wm0 can now execute the real
vendor service code (delegation works end-to-end), but no wm0-side
trick completes a delivery without either (a) waking/animating the
MCU peer, (b) faking the service's ACK wait (needs the wait-loop
address — post-mortem requires a preemptive probe, e.g. a machine-
timer IRQ recording the stuck PC via the existing IRQ record+resume
path), or (c) pivoting to the host-side HIF path. The intake call
chain itself is fully characterized: init -> tail poll -> target
0xe002271a -> ecall#1 query (a0=1) -> dispatcher retry loop ->
ecall#2..N delivery services (a0 = struct pointers, a3 = 0x02201ef0)
-> MCU ACK wait.
