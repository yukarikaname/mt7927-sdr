# Hardware map and interfaces

All addresses are MCU-side unless noted. Host-side BAR0 addresses are the
MCU aperture offset from the PCIe BAR0 mapping used by `mt7927-rawbar`.

## Apertures (host view)

| Block | Host BAR0 | MCU side | Access |
|:--|:--|:--|:--|
| WF_MCU_BUS_CR_REMAP | `0x000000–0x000fff` | `0x830c0000` | host read (rawbar; reads 0 at rest) |
| WFDMA registers | `0x002000+` | `0x54000000+` | host RW (driver) |
| WF_UMAC_SYSRAM (pool) | `0x070000–0x07ffff` | `0x40000000`/MCU `0xe0400000` | host read (rawbar); "64 KiB ICAP0 pool buffer" — FW-3 route target |
| WF_MCU_SYSRAM window | `0x080000–0x08ffff` | `0x00400000` | host read; writes land nowhere |
| WF_MCU_SYSRAM_CFG / ICAP window | `0x090000–0x09ffff` | `0x00410000`; ICAP window at `0x00414000–0x00416fff` | host read (rawbar) |
| **WF_TOP_MISC_OFF (ICAP!)** | `0x0b0000–0x0bffff` | `0x80020000+` | host read (**proven**: CR0 `0x0b3090` = `0x400` reset value — direct host access to the capture engine, no MCU mediation) |
| WF_TOP_MISC_ON | `0x0c0000–0x0cffff` | `0x81020000+` | host read |
| WFDMA MIRROR (CSR) | `0x0d4000+` | — | host RW (driver); ring bases/counters |
| CONN_INFRA MISC | `0x0e0000–0x0e0fff` | `0x7c060000+` | MISC bit0 writable; upper bits ignored |
| CONN_INFRA (bridge?) | `0x0f0000–0x0fffff` | `0x7c000000+` | host read; **no A-die SPI bridge on MT6639** (mt7922's `0x7c004000` → `0x0f4000`: dead zero, radio idle AND under load) |
| PCIe2AP remap / semaphore | `0x021008`, `0x040000`, `0x040400` | — | semaphore remap dance; rawbar RW allowlist |
| HIF remap (L1/L2) | ctrl `0x155024`, L2 addr `0x0120`, window `0x130000–0x130fff` | — | **dead on MT6639**: L1 writes do not stick (readback 0), window is fixed-function (same pattern for every target) |
| ROM / patch / regions | — | `0x00800000–0x009fffff`, `0x02200000+`, `0xe0000000+` | MCU-only (download/execute) |

The host-side register map is the driver's `default_fixed_map`
(mt7925/pci.c — authoritative; rows above marked with fixed-map entries).
**The `0x83xxxxxx` DFE/PHY and `0x88xxxxxx` route space are NOT in the
fixed map and are host-blind by every known path**: not fixed-mapped,
regidx/regval (MCU-mediated) reads 0 for `0x8308xxxx+`, the HIF L2 dance
does not activate, and WM-context reads return 0 (exp254) while WM writes
take effect. **Priming must run from WM context (wm0)** — fw0t–fw0v
prove it works; the host sees the results through the ICAP window.

SYSRAM writes from the host are silently dropped; the only host→MCU
channels are the driver's WFDMA rings. PEER register access through the
debugfs `regidx/regval` interface is MCU-mediated (the MCU reads its own
memory view; `0x7c087000` OTP/eFuse and similar CONN_INFRA blocks work,
WF registers such as `0x8002xxxx` read zero).

## ICAP (capture block)

Base `0x80023000`; register offsets identical to the MT7996 ICAP block
(verified in reset state):

| Register | Addr | Role / reset value |
|:--|:--|:--|
| CR0 | `0x80023090` | control; reset `0x400` (idle). Arm `0x401`, trigger `0x403`; bit1 busy; bit13 ring mode (`0x2000`, not usable, see quirks) |
| CR2 ADDR0_START | `0x80023098` | capture window start (`0x100000` reset) |
| CR3 ADDR0_END | `0x8002309c` | window end (`0x11fffc` reset); 4 KiB capture sets `[0, 0xffc]` |
| CR5 | `0x800230a4` | stop cycle (`0x400`) |
| CR8 | `0x800230b0` | band / AFE select; vendor value `0x0` |
| CR9 | `0x800230b4` | write pointer / beat count (read-only) |
| CR10 | `0x800230b8` | packers (`0xf0000` mask) |
| CR12 PSE_END | `0x800230c0` | `0xa8027fff` reset |

### Capture route and DFE mux

| Block | Addr | Writes used |
|:--|:--|:--|
| capture route | `0x88009000` | GRANT_B `0x88009004 = 0xff000000`; OWNER `…0c`; WINDOW `…24`; WPATH `…28 = 0x400` |
| DFE capture mux | `0x830ad440` | MODE `0x830ad440 = 0x11` (MT7996 domain-0) is the only mode that STROBES on MT6639 (beats land, CR9 correct for every RATE0 m) — but its tap output is a per-tap I==Q DC idle marker (SEL0 0x05→`0x08010801`, 0x14→`0x22042204`, 0x18→`0x3ff83ff8`), even with the radio provably busy (exp256/257). The MT7922-style modes STALL (no beats ever land): `0x13` and `0x80000013`/"dense ADC" (exp258–260; the exp258 "live data" was vendor-WM blob contamination, 100% word overlap with WM writes). `0x80000011` (bit31\|domain-0) strobes, same DC marker (exp261). MUX `0x830ad448 = 0x230014` ONE full write (SEL0=0x14 stock tap \| RATE0=3<<16 (BW20 native m=3) \| ACT0 bit21); MUX2 `…4c = 0`; CTRL `…60 = 0x2` (full write: clears FREEZE/PAIR_HOLD); LANE `…68 = 0x03020100`; C00 `0x830adc00`. **Reads of the `0x83/0x88` space return 0 from the pump while writes take effect (exp254: GRANT_B/LANE/MUX readbacks all 0) — never RMW these; a read-0 RMW clobbers the fields set before it** |
| CAPTRIG | `0x830a1000` | arm = ONE full write `0x04090100` ([26]\|[19]\|[16]\|[8]; the MT7996 armed readback and the MT7922 SDR write — the old 3-RMW arm collapsed to `0x100` under read-0, fixed exp258); CFG `0x830a1004 = 0x10`; EVT `0x830a1008` |
| WF_COMM | `0x830a3008` | capture-clear: retire bits 21/22 (`&= 0xff9fffff`) |
| BN clocks | `0x83080004/8` | `BN_CLK0/1 |= 1<<25` (CAPTURE clock enable) |

The vendor WM must be running: it powers and clocks the RX/ADC/DFE path.
The pump only programs the capture mux, route and trigger; it does not
touch the vendor power/RF bring-up.

## Capture window layout

16 KiB at MCU `0x00414000` = host `0x094000`; beat `b` (0..1023, 16 B
each) occupies two 32-bit words (path 0, w0/w1) at window byte
`(b>>9)*0x2000 + (b&511)*8`, and path 1 (w2/w3) at `+0x1000`. Pages:
`0x0000..0x0fff` beats 0–511 low, `0x1000..0x1fff` beats 0–511 high,
`0x2000..0x2fff` beats 512–1023 low, `0x3000..0x3fff` beats 512–1023
high. Each sample word: `I = bits[29:16]`, `Q = bits[13:0]`, both
signed 14-bit and **not** sign-extended in the hardware word (bits
15:14 are zero).

**4 KiB capture extent (measured, exp254):** `CR2=0, CR3=0x3ff` =
beats 0–255 (CR9 ends at `0x3fc` = 4 units/beat × 255). Live data =
window **words 0–511** (256 beats × 2 path-0 samples, in time order);
words 512–1023 are NOT written (stale within a boot — vendor boot-time
window contents, stable for the session); the path-1 half (words
1024–1535) receives single-chain zeros, which is why the status block
at words 1024–1071 does not survive a capture (see quirks). Window
words 512/513 (`0x00414800/4`, host `0x094800/4`) double as pump sweep
scratch: outside every capture-written range, stable across the session.

## Status block (pump/hook observability)

48 words at MCU `0x00415000` = host `0x095000` (host-readable while the
WM runs). **Reliability (exp254):** the block sits inside the capture
window's path-1 half, so every capture zeroes the words written before
the trigger; only post-capture/stub-written words survive (phase `w2`,
op state `w3–w6`, CR9 `w7`, gate words `w16–w23`, `G_LAST` `w46`).
Treat `w0/w1` and `w24–w45` as unreliable; persistent state belongs in
window scratch words 512/513 instead:

| Word | Host addr | Meaning |
|:--|:--|:--|
| 0 | `0x095000` | magic `0xDE7927A7` once the pump has been entered |
| 1 | `0x095004` | pump version (`1`) |
| 2 | `0x095008` | phase: `0xEE` done / `0xFF` trapped / `0xDD` poll timeout / `0xBB` bad header / `0xF0`/`0xF1` stub phases |
| 3 | `0x09500c` | op index (57 = all 58 ops) |
| 4 | `0x095010` | current op code |
| 5 | `0x095014` | current op address |
| 6 | `0x095018` | current op argument |
| 7 | `0x09501c` | CR9 snapshot (beats written; `0x3fc`) |
| 16 | `0x095040` | stub entry counter (`runs`) |
| 17 | `0x095044` | gate magic `0xC0DEB002` (baseline valid) |
| 18 | `0x095048` | baseline `runs` |
| 19 | `0x09504c` | DONE tag `0xC0DEB003` |
| 20 | `0x095050` | marker word (`0x00B001B2`) |
| 21 | `0x095054` | CR0 log / alive probe word |
| 23 | `0x09505c` | dual alive-probe word |
| 24–43 | `0x095060–` | OP_LOG (op 6) config readback |
| 46 | `0x0950b8` | `G_LAST`: `runs` value at last completed capture (pump min-gap stamp) |

A live session shows `gm17 = 0xC0DEB002`, `w0 = magic`, climbing delta;
a dead/unloaded session shows frozen `runs`, missing magic, garbage `gm17`.
An unidentified vendor actor occasionally zeroes words 0–20 and 21+, so
verdicts use the terminal phase (`w2 = 0xEE`), `w0`, `G_LAST` and the
window signature, not a single word.

## Window-read debugfs interface (lab host)

**Current (rawbar retired):** the patched in-tree mt7925 driver exposes
a `win` node — `/sys/kernel/debug/ieee80211/phy<N>/mt76/win` (phy number
shifts across reloads; glob it):

- write `0x<addr> <count>` (count ≤ 8192) then read `0x<addr>: 0x<value>`
  lines, every word re-checked against the rawbar allowlist; REFUSED
  otherwise. Read-only — no write node (the SDR flow needs none).
- Built from stable 7.3.10 + `kernel/mt7925e-win/debugfs.c.patch`,
  installed persistently on the lab host (distro backups in
  `$HOME/mt7927-fire/distro-kbackup/`).
- **Vendor-mode gate (fw72, 2026-12-30):** the wm0 hooks in
  `mt7925_run_firmware` only fire for the open wm0 image (RAM trailer
  `fw_ver` prefix `___wm`); vendor firmware takes the stock NIC_CAPA →
  CLC → fw_log flow, so the hook driver keeps 6 GHz (Band 4, 50
  channels), the real MAC, and the regulatory CLC table. Details:
  `kernel/mt7925e-wm0/README.md` §fw72.

**Legacy sidecar (kept in tree for reference / write experiments):**
`/sys/kernel/debug/mt7927_rawbar/` (`kernel/mt7927-rawbar/`): `rd`,
`wr` (allowlisted mailbox/ring doorbells), `window`, `physcfg`, `dance`.
The module is debug-only; not loaded in the normal SDR flow.

## WFDMA0 / MCU_DMA0 (event path + host export)

Two faces of the same WFDMA-family block (mcu_dma.h + mt792x_regs.h,
driver-authoritative):

| Side | Address | Host view (rawbar) | Role |
|:--|:--|:--|:--|
| MCU_DMA0 | 0x54000000 | BAR0 0x002000-0x007fff (allowlisted) | WM->host event DMA (TX0 ring feeds host WFDMA0 RX0) + PDA |
| host WFDMA0 | 0x0d4000 | BAR0 0x0d4000-0x0d7fff (allowlisted) | host RX (events in) + host TX (MCU commands out) |

Key registers (family layout, same offsets both sides unless noted):

| Off | Register | Notes |
|:--|:--|:--|
| 0x100 | RST / CONN_HIF_RST | HIF_LOGIC_RST_N bit4, DMASHDL_RST_N bit5 |
| 0x110 (MCU) / 0x200 (host) | INT_STA | MCU side: 0 clean; bits 16/17 = TX/RX timeout (stranded-descriptor wedge). Host side: bit 29 = MCU2HOST_SW_INT |
| 0x114 | INT_ENA | |
| 0x1f0 (host) | **MT_MCU_CMD** | host->MCU command: WAKE_RX_PCIE bit0, STOP_DMA_FW_RELOAD bit1, STOP_DMA bit2, RESET_DONE bit3, RECOVERY_DONE bit4, NORMAL_STATE bit5 |
| 0x1f4 (host) | MCU2HOST_SW_INT_ENA | bit 29 |
| 0x208 | GLO_CFG | bit0 TX_DMA_EN, bit1 TX_BUSY, bit2 RX_DMA_EN, bit3 RX_BUSY, bit6 TX_WB_DDONE, bit24 CSR_SW_RST, bit26 ADDR_EXT_EN, bit30 CLK_GATE_DIS. mt7927_wfdma_setup sets ADDR_EXT_EN + FW_DWLD_BYPASS_DMASHDL(bit9) |
| 0x20c / 0x280 | RST_DTX_PTR / RST_DRX_PTR | one bit per TX ring / RX ring |
| 0x284 | INFO (MCU side, RO) | [7:0] TX rings, [15:8] RX rings, bit31 PDA_EXIST |
| 0x2b0 | GLO_CFG_EXT0 | max prefetch + DMAD prefetch threshold |
| 0x300+0x10n | TX ring n: BASE/CNT/CIDX/DIDX | CNT[11:0]=count, [19:16]=base_ext; DIDX RO |
| 0x500+0x10n | RX ring n: BASE/CNT/CIDX/DIDX | |
| 0x600+4n / 0x680+4n | TX / RX ring EXT_CTRL | [31:16] prefetch base, [7:0] depth |

**TX0 publish recipe (measured on MT7996, mcu_dma.h):** 16-byte
descriptor — w0 = raw 32-bit MCU payload address, w1[29:16] = length
(max 16383 B), w1 bit30 = LS0, bit31 = DDONE (HW). Publish: write w0,
then the w1 halfword with DDONE clear, `fence w,w`, advance CIDX. At
most entries-1 in flight; completion tracked by DIDX (not DDONE).
TX0 reads directly: UMAC pool, WM ULM2, WM patch SRAM (0x0090d000,
0x00910000-0x00915fff), WA DLM; CPU-written cacheable data needs a
D-cache write-back first. Live config on MT7996: 8 descriptors at
ULM2 0x0223fd40; fw33/fw34 saw that area bit-flip between MT6639
boots (the event ring is live in the vendor era).

**Path structure:** host driver -> MT_MCU_CMD + tx_mcu ring (WFDMA0
TX) -> MCU patch -> WM (MSIP + command, location in the encrypted
patch domain). **The return path is NOT the MT7996 model on MT6639:**
fw37-fw50 (14 fires) proved MCU_DMA0 TX publishes consume cleanly but
deliver into NO host WFDMA0 RX ring (full scans, cpu_idx pokes, and a
vendor-format descriptor refill of RX6 all left RX6 DIDX frozen), and
the vendor ground truth shows MCU TX6 idle (CIDX=0) while the vendor
stack delivers 171 live events to host RX6 — **the vendor's MCU->host
path is the patch's internal forwarding (WM -> patch -> RX6), inside
the encrypted domain**. The MT7996 TX0->RX0 delivery (w1700k, 1.4
GB/s) does not transfer to MT6639. MEM_DMA (engine 1, 0x58000000):
local TX0->RX0 transfers measured at 7.2 us for 8 KiB pool->DSP DTCM
without a CPU copy (MT7996); MT6639 reads 0 at 0x58000284 (fw36).

**HAZARDS (mcu_dma.h, measured):** stopping a capture producer before
TX0 drains strands the last descriptor -> TX timeout bits 16/17 -> WM
wedged (REG_ACCESS dead) until firmware reload — always drain first.
A descriptor redirected to a PCIe-unreachable bus address kills the MCU
command path until RESET_MT + reload. PCIe ASPM cuts TX0 throughput
~5x. ROM reclaim hangs on 72-byte (non-16-aligned) frames.

**fw35 (2026-12-29):** host-side survey of both faces (no wm0, no
image) — results in firmware/README.md.

**fw37-fw50 addendum (2026-12-29) — MCU_DMA0 TX publish semantics
(measured on MT6639):**

- **Descriptor w1 bit31 (DDONE) gates consumption**: a publish whose w1
  arrives with DDONE set is SKIPPED (DIDX stays 0, GLO_CFG bit1
  TX_BUSY=1, INT_STA clean — the fw37/fw43-45 stall signature). The
  engine SETS bit15-of-halfword on completion (post-consume readbacks
  0xc040c16a/0xc040c57a). The patch's pre-baked TX6 descriptors
  (0x0226cf00, w1=0xc0400000) are completed-but-never-cleared — that
  ring's CIDX=0 is residue, not an unused template.
- **RST_DTX_PTR (0x20c) bit per ring resets DIDX but NOT CIDX** — a
  same-value CIDX write still fires when DIDX=0. Re-publish after a
  consumed publish works (1->1->1); a single anomalous stall (fw46
  Phase D) did not reproduce in 3x retries.
- **Publish timing**: the MCU patch configures TX6 (BASE=0x0226cf00,
  CNT=0x40) early in boot and leaves it idle; wm0's 1<<26-spin delay
  (~10-20 s at boot clock) reliably lands after patch init. 1<<27
  (~40-50 s) overshoots typical fire read windows.
- **Host RX6 (event ring, qid 6)**: driver-configured at probe
  (BASE/CNT; pointers keep vendor-era residue under wm0 fires — the
  probe never completes: 0x2002d timeout loop, netdev never "ready",
  `ip link up` impossible). Live descriptor format (vendor probe):
  w0 = buffer DMA addr, w1 = 0x06c00000, w2/w3 = 0. The cpu_idx
  doorbell (0x0d4568) is host-writable (rawbar wr allowlist) and
  pokes stick — but delivery ignores them (no host-ring write ever
  observed).
- **Host RX6 MCU view** (0x7c024560-6c): live mirror of the host WFDMA0
  RX6 registers, readable from the WM core — the only WM-side window
  onto host ring state.
- **MCU RX2/RX3** (0x54000520/530): the host command path during fires
  (ULM2 descriptors 0x0226ca00/cc80, CNT=40, ~39 descriptors flow —
  Strategy B's command relay is alive under wm0).
- **TX ring EXT_CTRL** (0x600+4n): all zero at rest; TX6 self-sets
  DEPTH=2 (0x618=0x2) once the engine runs.

**fw52–fw58 addendum (2026-12-30) — ULM2 / patch-SRAM runtime map
(WM-core side; dump channel = the free capture-window region
0x00414000, host 0x094000, readback-verified):**

| Region | Content |
|:--|:--|
| ULM2 0x02200000–0x02203fff | base structures (49 patch-code pointers — jump/callback tables) |
| ULM2 0x02208000–0x02209fff | **IRQ dispatch table**: stride-0x20 {handler, ctx, id} records at 0x02208780+; 3 live patch handlers (0x00901da4/0x00901280/0x00901f0e), rest = ROM stub 0x0080eb6e+ctx 0x0081dfa8 or small ROM helpers; function registry at 0x022080a0–0x02208630 |
| ULM2 0x0220f000 | allocator hub (101 pointers into the adapter table; WFREG config records) |
| ULM2 0x02210000–0x02212fff | **command-buffer allocator**: 64-byte buffer linked lists (head 0x02210510, buffers 0x0226ba00+ ascending), stride-4 pointer arrays, 0x82073194-9c register-config records at the head |
| ULM2 0x02268000–0x0226dfff | ring cluster + payloads: RX2 (0x0226ca00, 40×16B) + RX3 (0x0226cc80, 40×16B) + TX6 (0x0226cf00, 64×16B) CONTIGUOUS; RX entries = payload ptrs + w1=0x40940000 (pre-fill management — the host DMA never writes ULM2 payloads); TX6 = vendor DDONE residue; 0x0226d300–0x0226dffc = entropy residue |
| ULM2 0x0223f000 | entropy residue (vendor-era; the fw33/34 "bit-flip" region) |
| ULM2 0x02280000–0x022fffff | **+0x80000 ADDRESS ALIAS of 0x02200000–0x0227ffff** (16/16 word match; ULM2 effective = 512 KiB) |
| patch SRAM 0x00900000–0x0090bfff | **DECRYPTED patch sec-0 code at runtime** (code-like: ptr 12–38/page) — the static-RE wall (file encryption) does NOT apply to this image |
| patch SRAM 0x0090c000–0x0090ffff | dense data + string tables (debug/log messages: "AHB/ABP Bus Emit", "CONN OWNERSHIP API", "conninfra_bus_debug_monitor", "WIFI Set PIN: %d") |
| patch SRAM 0x00910000–0x00911fff | sparse runtime data (ptr 25/11) |
| patch sec-1 0xe0020000–0xe0037fff | **224 KiB, wm0-readable (fw68); = the SCIF UART feature module (fw70)** — `sys_patch_common_scif_uart.c`; head page = string table (`Feature_Patch_init`, packet format `cmd/seq/crc/src/dst/msg`, TX/RX queues, `slp`/`cmd_wake`, RX callback); dense e00209d4 cluster = gp-relative handler registration; e0030800 page = 256-iteration ROM-API memory-op engine (the only ULM2-base lui, 0xe0030b3c, is one of its calls) |

The three live IRQ handlers RMW-clear 0x89050100/0x89050200 bit0,
call ROM APIs, and read 0x830c1000–0x830c1014 / 0x7c048200/280/284 /
0x7c05ba88 — the WM→patch handoff evidence points register/IRQ-based
(no mailbox found in any mapped region). Dump method: wm0 stores pages
to 0x00414000 with per-word readback verification (mismatch counter →
living block); host reads 0x094000. tools/rom_disasm.py disassembles
the pages (Andes custom ops: lbgp/lwgp/swgp/addigp/sbgp; auipc+jalr =
ROM calls).

**fw68–fw69 addendum (2026-12-30) — footprint + constant-scan verdicts:**
the ULM2 three-page footprint is boot-static (0/3072 words across two
wm0 fires after consecutive vendor boots — no handshake words there;
the vendor's live per-boot state = the SW_DEF block alone). The sec-0
constant scan (47104 words, 18 lui transport constants + CSR words)
decoded the patch's control-register usage: **0x89050100/0x89050200
bit0 = IRQ arm/clear pair** (sec-0 code at 0x00901502 arms right after
reading **HOST_INT_STA 0x7c024200** = MT_UWFDMA0(0x200), the host WFDMA
interrupt status from the MCU view — the patch-side host-ring state
window); **[0x89018108] bit5 = hardware strobe** (set→clear pulse
after three ROM calls, a reset/trigger); **[0x8901810c] mirrors
[0x8105010c]** (mask-all pair, written -1 together); 0x89018 page =
patch control registers, 0x70025/0x74030/0x74031 = additional patch
register blocks poked during init. No mailbox/transport constant
exists in sec-0 code (the patch's gp-relative lwgp/swgp addressing
hides data refs from a lui scan — silence is weak evidence); the
sharp result is sec-1's single ULM2 reference (0xe0030b3c) — the
prime FW-1 command-path candidate. The exp28 research dump = three
passes of runtime 0x00900000-0x00905ffc (host alias 0x0008a000,
runtime = exp28 + 0x876000); 0x00901e00-0x00902000 is
pass-dependent (still-encrypted; one pass shows a register-block
table 0x89018000/0x89050000-300).

**fw70 addendum (2026-12-30) — the SCIF UART link (WM↔patch command
transport).** sec-1's head page identifies the module
(`patch/common/cacheable/sys_patch_common_scif_uart.c`) and its
register map, decoded from the code + strings:

| Register | Role |
|:--|:--|
| 0x7c08f02c | SCIF irqmsk (logged by the lisr path) |
| 0x7c08f054 | **TX FIFO portal** — a 256-iteration loop pushes an array word-by-word to this fixed offset |
| 0x7c08f05c | SCIF status (companion of 0x2c in the same log) |
| 0x7c08e010 | **MCR** (modem control — the tx workaround log names it) |
| 0x7c05b150 | ctl_state (read by scif reset(); same block as the IRQ handlers' 0x7c05ba88) |
| 0x70013014 bit9 | **"otherOn" — the link peer's power state** (scif reset() logs it) |
| 0xe00264fc | local SCIF state word (sec-1 data; reset() logs it) |

Packet protocol (from the format strings): `cmd / seq / crc / src /
dst / msg` fields, TX/RX queues with `queue_full` / `Tx pending`
backpressure, **power coordination (`slp` / `cmd_wake` commands,
`dropping slp cmd`)**, retry/timeout states (`tx/ack timeout`,
`idle timeout`, `rx retry limit exceed`, seq `exp/rel` checks), an RX
callback (`rxcb`), and an `anti-poking timer`. The e0030800 page's
256-loop engine calls ROM API slots through gp-table thunks (ROM
0x843634-0x84363e) with op selectors 0/2/0x10/0x11/0x115/0x116 over
0x80000000 / 0x82000000 / 0x02200000 (ULM2) / 0xC4BEF41C. This
serial register-space link is why the fw62-65 memory monitors saw no
command transport — and FW-1's responder must speak SCIF packets
(fw23's boot MSIP = the signal half of the same mechanism).

**fw71 addendum (2026-12-30) — SCIF snapshots (WM side silent).** v68
reads five SCIF blocks three times (S1 mid-storm, S2/S3 post-storm/idle)
into 0x414000 (host 0x94000; magic 0xDE793000, gen 0x420068, mismatch
0, st[96]=74, st[100]=4). **All blocks are WM-core readable with no
hang; S1/S2/S3 are word-identical (0/256 changes) — the patch's SCIF
state does not advance or time out while the WM side stays silent.**

| Block | Snapshot result |
|:--|:--|
| 0x7c08f000 (64w, skip 0x50–0x5c) | 30 nonzero; **two identical 32-word mirror copies** (+0x00 and +0x80); +0x00=0x34, +0x04=1, +0x10=0x3f003f, +0x18=0x10001000, +0x34=0x401, +0x64=0x4441, +0x70=0x00ff00ff |
| 0x7c08e000 (64w) | 16 nonzero; +0x08=0xc1, +0x14=0x60, +0x18=0xc0, +0x1c=0x5f, +0x28=0x37, +0x40=0xdb, +0x50=0x14, +0x54=0x55, +0x5c=0xf7, +0x60=3 |
| 0x7c05b100 (64w) | 11 nonzero; +0x04=0x30, +0x08=1, +0x20=0x15, +0x28=0x40404005, +0x44=0xc1100133, +0x58/+0x5c=0x000a000b; ctl_state 0x7c05b150 = 0 |
| 0x70013000 (32w) | 0x70013000=1, +0x10=0x74080800, **+0x14=0x300 (bit9 "otherOn" SET)**, +0x24=0x94db, +0x30=1 |
| 0xe00264c0 (32w) | all zero (local SCIF state 0xe00264fc = 0) |

Next: decode the SCIF state machine/RX path from the dumped sec-1 pages
(offline), then design a TX experiment for a later fire window.

## Negative results (do not retry)

- Host `writel` to SYSRAM window, MISC upper bits, WF registers:
  dropped/ignored.
- `regidx/regval` MCU-mediated reads of `0x8002xxxx` (ICAP) / `0x009xxxxx`
  / `0x022xxxxx` / `0xe00xxxxx`: all zero (restricted view).
- Host-write gate flags for the pump: no host-writable SYSRAM path exists.
- Writing ICAP CR8 "band 0" blindly: vendor value is already `0x0`; band
  selection is the vendor WM's job.
- MT7996-style wideband rate tables: 20 MHz proven; 40/80/160 MHz need
  MT6639 rate/mux values (see roadmap).
- MCU_DMA0 TX -> host WFDMA0 RX delivery on MT6639 (fw37-fw50): TX6
  publishes consume (DDONE-clear recipe) but no host ring ever moves —
  not RX6 (event ring), not any ring in a full 0x0d4500-0x0d45ff scan;
  cpu_idx pokes and vendor-format descriptor refills change nothing.
  The vendor event path is patch-internal forwarding. Do not retry
  WFDMA export via MCU_DMA0 TX rings.
- Publishing a TX descriptor with w1 DDONE (bit31) set: the engine
  skips it silently (TX_BUSY wedges, DIDX=0, INT_STA clean).
- `ip link up` during fires: the netdev never reaches "ready" (0x2002d
  probe loop) — open fails; any driver-refill-dependent plan is
  blocked under wm0.
- Host-side dynamic localization of the WM→patch event interface
  (fw51, vendor running): 266 events under a 15 s traffic burst leave
  ZERO changed words in WF_MCU_SYSRAM (128 KiB pre/post diff), zero
  pool changes, and zero MCU_DMA0 register movement. The event
  staging + WM→patch handoff are host-invisible (ULM2/patch-private;
  the HIF dance is dead). Observation requires the WM core side.
- A ULM2 WM→patch mailbox: fw52–58 mapped every structured ULM2
  region (base tables, IRQ dispatch, allocator hub, adapter lists,
  ring cluster) + the host-visible SYSRAM/pool — no mailbox exists.
  The handoff is register/IRQ-based (provisional; the runtime
  decryption now allows full RE to confirm).
- Command payloads in ULM2 under wm0: the RX2/RX3 payload region
  reads ZERO — CIDX=39 is pre-fill management, not received data
  (the patch reads host TX15 over PCIe directly).

**fw73 addendum (2026-12-30) — SCIF wire protocol decoded offline
(fw71 pages, no fire).** The decrypted sec-1 pages `0xe0020000-
0xe00217ff` yield the full TX half of the SCIF UART command channel
(`sys_patch_common_scif_uart.c`; host codec in `firmware/proto/src/
scif.rs`, spec in `docs/protocol.md` §8). Key facts:

| Piece | Decoded value |
|:--|:--|
| queue struct | `0xe00264fc`: state u32 at `+0x00`, TX idx byte `+0x21`, RX/enqueue idx `+0x22`, 21 slots × 28 B at `+0x24`, seq counter u16 `+0x270`, expected RX seq `+0x272`, signed seq seed `+0x18` |
| slot | `+0x00` pending/tick, `+0x06` u16 TX progress, `+0x08` 16-byte header, `+0x18` payload ptr (cmd 5) |
| wire header | `44` magic, u16 time (bytes 1..3), u16 len=7 (bytes 3..5), u8 zero, u16 cmd, u16 seq, u16 crc, u8 src, u8 dst, u16 msg |
| CRC | `0xe0021318`: seed `0xffff`, `x=((crc>>8)^b)&0xff; x^=x>>4; crc=((crc<<8)^x^((x<<5)&0xff))&0xffff`; check `0x7584` over `"123456789"` |
| API ids | 0/1/3/5/7 use post-inc counter `+0x270`; 2/4/6 use signed halfword `+0x18`; API 1 sets state 2; API 2 = `cmd_wake`; API 4 = SLP/ack reply (state 3 → 6); API 5 appends ≤0xdc B payload chunks after a 16-byte header |
| state machine | `0xe00215ac`: state 1 wake allowed in state 1/2, writes `0xff00` into `0x7c08f014/044`, enqueues API 2, state→3; state 3 sends API 4 then state→6 when TX slot empty; state 6 advances TX idx mod 21 and pumps `0xe0020f04` |
| TX engine | `0xe0020f04`: logs Tx, packs 32-bit sideband word (`cmd<<12|src<<8|dst<<4|msg[3:0]`, high16 = magic+time byte) for hook `0x81d412(0x50012,word)`, writes 12/16 bytes + payload via fifo writer `0x813c6a` trampoline `0x813d84` to `0x7c08f054` (space = `0x7c08f048[23:16]`), arms 100/300 ms timers; MCR `0x7c08e010` workaround for cmd 2/6 |
| TX callback | `0xe00211aa`: requires ctl_state `0x7c05b150 == 2`; logs cmd/seq i/t, completes when progress ≥ header_len+4, advances TX idx, pumps next |
| RX parser | `0xe0021800+` not yet dumped; strings show Rx log, size checks, seq exp/rel, CRC fail, retry limit, `ignore cmd_wake` unless state 1/2, `dropping slp cmd` |

Init/export hooks decoded too: feature API dispatcher `0xe0020a9e`
(api 0 = `_scif_init_internal` `0xe002099c`, api 2 → gp-0x12464,
api 3 → gp-0x12460), `_scif_init_internal` patches four gp slots
(gp-0x122fc → `0xe00200b0` FIFO writer, gp-0x122e4 → `0xe002015e` LISR
logger, plus the two feature handlers) and sets queue state 1; timers
at `0xe00264e4` (idle), `0x4e8` (tx/ack), `0x4ec` (read state) are
handled by `0xe0020c08`. **Under wm0 the patch init never runs** (B4
snapshot all zero, gp slots still stock), which is why SCIF is silent
under wm0 — FW-1 can call the init or drive the registers directly.

**fw74 addendum (2026-12-30) — RX parser dump: FIRED and decoded.**
First attempt failed (raw ELF fired instead of the packed region-table
image — see docs/quirks.md "Firmware image hazards"); the retry with
`tools/build_fw_image.py` output (2472 B) succeeded: `st[96]=0x4a`
(done), `st[100]=0x800` (all 2048 words), `st[107]=0` mismatches,
header `DE793100 00430069 E0021800 00000800 0 0 0 DE793100`, both pages
~100% nonzero; vendor `.xz` hashes intact and the network restored.
Decode highlights (full spec in docs/protocol.md §8.6): RX staging
buffer `0xe0026774` (0x110 B; u16 ready flag `+0`, u16 size `+2` max
0x40), WF message pool `0xe0027368` (20 x 0x50 B), RX-side init
`0xe00227fc` repoints the feature API-2 gp slot `gp-0x12464` to message
intake `0xe0022718` (drops everything in queue state 5 = "resetting" —
a NEW state machine state), `scif_uart_wf_dispatch_scif_msg` at
`0xe00225de`, function-name registry at `0xe002248c-0xe0022560`, and a
13-register SCIF table at `0xe002256c-0xe00225a0` revealing the RX FIFO
family `0x7c08f070/074/078`, `0x7c08f018`, `0x7c08e068/06c`.

(The original prepared-offline text follows for context.) The fw73 TX decode leaves the RX parser at
`0xe0021800+` undumped. wm0 v69 (gen `0x20000043`) replaces the fw71
snapshot block with a readback-verified dump of **`0xe0021800-
0xe00237ff` (8 KiB, 2048 words)** to `0x00414000` (host `0x094000`,
magic `0xDE793100`, gen marker `0x00430069`). Why 8 KiB: fw69's
constant scanner read sec-1 clean through `0xe0037fff`, so the range
is mapped/read-safe, and one fire covers the RX parser plus its
neighbours instead of stopping at the `0x24ff` guess. Progress:
`st[96]=70` while dumping / `74` done; `st[100]` = source word index
(at crash/hang); `st[107]` = readback mismatch count; `st[121]` =
done magic. No SCIF register writes in this fire — the first SCIF TX
experiment is a separate step after the RX slot/parser layout is
decoded. Fire script template (do NOT run without an explicit window):
`build/fire/fw74.sh`. Expected header words:
`DE793100 00430069 E0021800 00000800 0 0 0 DE793100`.

**fw74 RESULT + fw75 staging (2026-12-30).** fw74 fired successfully
after the packed-image fix (raw ELF = garbage fire; quirks): 2048 words,
0 readback mismatches, RX side decoded (protocol.md §8.6). The host HIF
L2 dance stays dead on MT6639, so the first SCIF TX experiment moves
into wm0: **v70/fw75** (staged, `build/fire/fw75.sh`) runs baseline →
init-replication (pure SRAM writes) → wake setup → one API-0 frame
(`07123444 00000000 28ea0000 00000000`) through the `0x7c08f054` portal
→ post snapshot, 624 words at `0x00414000` (magic `0xDE793200`).
**fw75 RESULT (fired 2026-12-30):** `st[96]=80`, 0 readback mismatches,
all five legs completed. The TX portal accepted the API-0 frame (word
counter `0x7c08f058`: 0→4), firmware CRC16 matched the host (`0x28ea`),
wake RMW worked (`0x23f→0xff3f`), queue init replication verified
(state readback 1), and `0x70013014=0x300` proves otherOn (peer
powered). Bonus decode: `0x7c08f000` = **four coupled SCIF channels,
stride 0x40, types A/B** (protocol.md §8.10); writing wake on ch0/ch1
flipped ch2/ch3 too, and the RX-status registers `0x7c08f070/f8`
reacted to the TX (status/latch, not data portals). Free-space
`0x7c08f048[23:16]` stays 0 regardless — the TX-engine workaround
condition is unreliable on this block. **fw76 RESULT (fired 2026-12-30):** per-leg diffs S0→S1 (init) = 0,
S1→S2 (wake) = 0, S2→S3 (tx) = 4 — the TX leg alone moves
`0x7c08f058/d8: 0→0x0c` (12 = SCIF header length) and
`0x7c08f078/f8: 4→0x44000014` (0x44 = the frame magic — RX-side latch
reacts to TX bytes; one-shot, constant across 64 polls). SCIF register
state **persists across fires** (fw75's wake writes were fw76's
baseline), which also unsubstantiates fw75's "wake coupling ch0→ch3"
claim (confounded — already-set values can't show diffs). `0x7c08f074`
read for the first time: steady `0x00ff0000`. **fw77 RESULT (fired 2026-12-30):** coupling resolved — wake state is
shared **type-internally** (A↔A: `0x14/0x94`, B↔B: `0x44/0xc4`; a
ch2-only strip moved exactly the A pair) → the four sub-blocks are most
likely mirrored views of two physical SCIF ports; wake regs are plain
RW. `0x7c08f078` = [magic latch `0x44` | cumulative TX byte counter]
(+16 per frame across fires; a `0x45`-magic frame did not update the
latch). `0x58/d8` = per-boot TX counter. **Patch SRAM is fresh every
boot while SCIF registers persist** — re-init the queue each fire.
**fw78 RESULT (fired 2026-12-30):** init/irqmsk/bit30 legs = 0 diffs,
TX leg = the usual 4 (word counter 0→4, byte counter 36→52). The
`0x7c08f050-57` hazard range reads clean (`0x55` = `0x4441` hard
constant = the `0x64` tag); irqmsk is RW; `0x7c08f040` bit30 is RO.
Nothing consumes TX without patch code running — FW-1's path is
calling patch functions directly. **gp base SOLVED = `0x02212800`**
(§8.14, from the fw57 ULM2 anchor) and **fw79 PROVED patch execution on
the WM core** (three hook slots overwritten with the predicted sec-1
addresses; API2 → RX intake `0xe0022718`), with side effects (queue/
logger/living-block corruption, wm0 trapped right after) — fw80 hardens
the call context (§8.15).
