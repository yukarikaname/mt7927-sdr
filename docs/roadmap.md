# Roadmap and open problems

The SDR data path works end-to-end (capture → patched-driver `win`
node → UDP → SoapySDR → spectrum; the rawbar sidecar is retired): the
pump captures, the host streams and decodes, and the pipeline is
stable across WM recovery reloads. **Content caveat (measured,
exp252–263):** on MT6639 the ICAP tap output is currently per-tap DC idle
markers, not live RF IQ — see items 1/3 below. The remaining work falls
into making it a real receiver, then building an open firmware for the
whole WiFi MAC/PHY.

## Near term — SDR quality

1. **True sample rate — mechanics + relative duration measured; absolute
   calibration BLOCKED.** The client declares 40 MSps: that matches the
   w1700k reference law (sample clock = `40 MHz << (3-m)`; BW20 native
   m=3 ⇒ 40 MSps/stream). exp266/267 (OP_PCOUNT relative clocks)
   measured the capture duration vs RATE0 m on MT6639: **m-driven
   two-level split keyed on MUX bit 17** — exp266 (m order 3,2,1,0):
   spins (34,34,6,6); exp267 (m order swapped, 0,1,2,3): spins
   (14,14,74,74) — the grouping follows m, NOT the window region/page.
   {m2,m3} ≈ 5.3–5.7× the duration of {m0,m1}, ±1 spin reproducibility.
   The MT7996 four-level hold law (8:4:2:1) does NOT reproduce: the
   field semantics differ on MT6639 (encrypted-WM RE territory).
   Absolute calibration additionally needs live RF (none reaches the
   tap) and an on-chip clock (none reachable — exp264/265), so the
   declaration stays reference-anchored:
   - MODE=0x11 strobes and completes for every m (CR9 correct, regions
     land), but the tap output is a per-tap I==Q DC idle constant
     (SEL0 0x05→`0x08010801`, 0x14→`0x22042204`, 0x18→`0x3ff83ff8`)
     even with the radio provably busy (power_save off + 400pps UDP
     flood, 120k+ datagrams received during the fires).
   - The MT7922-style modes stall: 0x13 and 0x80000013 ("dense ADC")
     never write beats (exp259/260: CR9 stays at the previous region).
     The exp258 "dense success" was vendor-WM window-blob contamination
     (100% word overlap with the WM's own writes; the blob spectrum is
     flat white noise, not band-limited RF).
   - In-run timing measurement (capture duration ⇒ sample clock) needs
     an on-chip time source, and none exists: 0x89020068 (MT7922 TIMER)
     TRAPS on MT6639 (load access fault, exp264); the ROM has no
     0x89020-page references; the PLAIN patch section references no
     0x89-space address; a three-pass scan of the host-visible SYSRAM
     windows found no tick counter; the four ROM-referenced 0x89 pages
     are static config registers (exp265); 0x83/0x88 reads return 0.
     exp268 closed the last safe priming knobs (CR10 bits 30/31 no
     effect; CAPTRIG_CFG bit0 stalls) — see quirks "the safe priming-
     knob battery is exhausted". Live RF at the tap requires the open
     firmware; the relative m-law measurement stays as the calibrated
     artifact available today.
   - Relative measurement works though: OP_PCOUNT busy-wait counts are
     stable to ±1 spin and the exp267 swap proves the effect is
     **m-driven** (bit-17 split), not a window-page artifact. The
     absolute rate stays reference-anchored (40 MSps for BW20/m=3); the
     client declaration is defensible but uncalibrated on this chip.
   Unblock path: the WM's own capture priming lives in the encrypted RAM
   code (entropy 7.997; section 0 has zero DFE/route/ICAP references) —
   reachable only via an open firmware (medium term) or a kernel/driver
   change (nl80211 testmode is disabled: `CONFIG_NL80211_TESTMODE` not
   set on the lab kernel).
2. **Continuous streaming — pool route VERIFIED (fw21); format decoded; WFDMA export CLOSED (fw37–fw50: MCU TX rings consume but never deliver to host rings on MT6639 — the vendor event path is patch-internal).**
   The exp263-era "pool route BLOCKED" was a VENDOR-WM finding: under
   the vendor WM the 64 KiB WF_UMAC_SYSRAM pool (rawbar 0x070000–0x07ffff)
   is live WM data, so an ICAP0 ring would clobber it. **Under wm0 (open
   firmware) there is no vendor WM to clobber — fw21 ran the cap_route.h
   pool recipe (GRANT_B=0, WPATH +0x28 bit0=1) and the beats landed in the
   pool**: nonzero 256/512, uniq 257, clean stride-4 structure (2 data +
   2 zero padding per 4-word group), engine bounded/deterministic (CR9=
   0x3fc, spin 78 = window mode). Pool mode also lifts the window grant
   gating for free. **Format decode DONE (2026-12-29 local analysis):
   every group is [d,d,0,0] (iq_format.h beat layout), all 16-bit fields
   are 14-bit values (<0x4000), lag-1 ac 0.47-0.54 = REAL correlated
   data (pool-routing validation stands); bias mid-scale (~8192) vs the
   window's top-edge pedestal.** **WFDMA export: MCU_DMA0 EXISTS on
   MT6639 and wm0 REACHES it (fw35 host survey: INFO 0xBC001008 = 8 TX
   / 16 RX rings + PDA; fw36 wm0-side probe: identical INFO, rings in
   reset — vendor-only config — and GLO_CFG shows the driver's TX/RX
   DMA EN live during fires, so host RX0 is ready).** **FW-3 verdict
   (fw37–fw50, 14 fires): the WFDMA export path is DEAD on MT6639.**
   MCU_DMA0 TX publishes CONSUME cleanly (DDONE-gated: w1 bit15 must
   be clear; RST_DTX_PTR resets DIDX not CIDX; re-publish works
   1→1→1) but the delivery reaches NO host ring — full pre/post
   scans, the RX6 cpu_idx poke (0x1ff, confirmed from the MCU view),
   and a vendor-format descriptor refill of RX6 slots 7–15 (phys
   writes) all left RX6 DIDX frozen. The vendor ground truth sealed
   it: with the vendor stack live and delivering 171 events (RX6
   DIDX=0xab), MCU TX6 sits at CIDX=0 — **the vendor's MCU→host
   path is the patch's internal forwarding (WM→patch→RX6), not
   MCU_DMA0**. Unlike MT7996 (w1700k measured TX0→RX0 at 1.4 GB/s),
   MT6639's MCU_DMA0 TX rings have no host delivery route. Remaining
   export routes: (a) host-side rawbar polling of the ICAP window —
   **PROTOTYPE WORKING (fw67, 2026-12-30): the ping-pong
   triple-buffer exporter streams ~200 chunks/s ≈ 0.8 MB/s under wm0
   (lossless counter+region protocol, zero frozen reads); content =
   DC-idle markers until tuning unlocks live RF; k=2-region spare-bit
   anomaly banked)**, (b) dynamic RE of the WM→patch event interface
   (the vendor's real path; FW-1-adjacent cost). Also blocked: any
   ifup-dependent refill — the probe loops on a 0x2002d timeout
   under wm0, the netdev never reaches "ready". **(fw59–fw61e UPDATE:
   fully resolved — the driver-side hooks tolerate the whole
   mac_reset + ifup command set; phy+netdev register AND `ip link up`
   reaches netdev UP under wm0 with zero reload cycles (fw61e,
   production mode); the radio stays dead until the FW-1 wm0
   responder exists. kernel/mt7925e-wm0/ holds the hook inventory +
   the enumerated responder command surface.)**
   Ring-mode host reads still alias while CR0.EN=1 (documented hazard) —
   the bounded trigger→disarm→read cycle avoids it.
3. **Capture timing / strong signals — RULED OUT as the blocker.**
   Timing was the suspect (captures landing in power-save idle / scan
   hops). Measured negative: with power_save off and a sustained UDP
   flood (radio continuously receiving), captures still emit only the
   DC idle markers — the tap never sees the AC signal regardless of RF
   activity. The blocker is the WM-gated tap feed (item 1), not trigger
   alignment. The fixed capture script (pre/conn/final windows +
   telemetry) and the multi-region harness are in place for when item 1
   unblocks. Write-drop hazard documented (2–9% of words keep previous
   window content; non-contiguous gaps rule out read races).
4. **Tuning and gain — exploration BLOCKED; vendor-WM path documented.**
   Host-driven register access is a dead end on this stack: 0x83/0x88
   reads return 0 from the pump; vendor `regidx/regval` reads only the
   MAC/WF-top `0x83000xxx` pages (2026-12-27 sweep — structured values,
   read-only) while the RF/DFE/CSD pages (`0x8308xxxx+`) read 0;
   nl80211 testmode is disabled in the lab kernel;
   no MT6639 A-die/SPI bridge is documented (cf. MT7922's 0x7c004000);
   the WM's RF priming is in the encrypted RAM code. What works: the
   vendor WM owns channel/bandwidth/AGC — capture content follows the
   association channel, and host-side retune = normal association
   (nmcli/iw). Gain control is not exposed anywhere reachable. Revisit
   with the open firmware (mt7922-sdr's sdr_rf.c is the template:
   stock-state replay + synthesizer words + CSD gain blocks).
5. **Wideband — mechanics verified; RATE0 semantics differ (item 1).**
   The m=0..3 sweep machinery is proven (four disjoint regions, per-region
   DFE writes, CR9 correct for every m), and OP_PCOUNT shows the rate
   field measurably changes capture duration — but as a two-group split
   (bit 17), not the reference's 1/2/4/8× hold ladder. The repeat law
   cannot be applied on MT6639 until the field is understood, and
   40/80/160 MHz need a BW-capable AP: the lab sees only one 2.4 GHz
   20 MHz AP (XR1710G-2G, ch11). 5/6 GHz bands and 6 GHz regulatory
   config remain untested for the SDR path for the same reason — the
   fw72 driver fix restored Wi-Fi 6 GHz association (vendor WM, Band 4,
   lab 6G AP up at 6595 MHz/320 MHz), but ICAP content/tuning does not
   gain 6 GHz support from that; it stays blocked behind FW-1 (items 1
   and 4).

## Reference comparison (mt7922-sdr, w1700k-sdr)

What the two mature reference projects have, ranked by importance for
this project, with our status:

| Capability | mt7922-sdr | w1700k-sdr (MT7996) | mt7927-sdr (us) |
|:--|:--|:--|:--|
| Live IQ content | yes (40/80 MSps continuous) | yes (40–640 MSps, multi-instance) | **NO — per-tap DC idle markers** (WM-gated tap feed; items 1/3) |
| Absolute rate calibration | yes (CR9 vs 1 MHz timer) | yes (CR9 vs timer; radio14/16 packing) | partial: OP_PCOUNT relative m-law (two-level, bit-17 split); absolute = reference-anchored |
| Continuous streaming | yes (MCU DMA0 → host RX ring → /dev) | yes (pool ring + chunked UDP export, flow control) | **NO** — one-shot entry-driven captures (pool live, ring aliases, no DMA; item 2) |
| Tuning | yes (2390–2500 MHz, A-die SPI bridge, VCO words, per-channel tables) | yes (PHY synth registers) | **NO** — channel follows association; no RF register access (item 4) |
| Gain | yes (AGC or manual LNA/LPF/digital + undo log) | yes (CSD blocks + A-die clamp) | **NO** — vendor-WM AGC only (item 4) |
| Wideband filter widths | yes (40/80/160 MHz analog + digital classes) | yes (u4BW 0–5, quad lanes) | mechanics only (m sweep); content blocked (item 5) |
| Firmware independence | yes (own NDS32 SDR firmware replaces WM) | yes (TESTMODE WM + SPECTRUM UNI 0x30) | **NO** — pump injected into the encrypted vendor WM (medium term) |
| Host data interface | /dev chardev + ioctl; Soapy w/ tune+gain+rate args | host BAR mappings + export datagrams | driver `win` debugfs node (mt7922-sdr model, rawbar retired) + iqd UDP + SoapyRX-only module |
| Verification tooling | sdr_check.py (beacon detection proof) | check tooling + measured docs | sdr_check.py (capture health + stream check) + chain test (Goertzel) — added this session |
| Coexistence with WiFi | no (SDR mode kills WiFi/BT) | no (testmode WM) | **YES** — hook runs beside the live vendor WM (unique strength) |
| Safety/identity gating | die-ID + crystal-trim gate, undo log | n/a (own firmware) | no RF writes at all (pump only); vendor-hash verification after every fire |

Everything in the NO rows traces to two root blockers: (1) the WM-gated
DFE tap feed (priming lives in the encrypted RAM code — exp253–268
battery negative on safe knobs), and (2) no host-side DMA/export path
while the vendor WM owns the rings. Both dissolve with the open
firmware below; until then the honest state is a mechanics-complete,
content-blocked SDR path.

## Medium term — firmware responder

**This is also the rawbar-retirement path — DONE (interim step
complete).** Host-side window access requires a kernel module on this
lab kernel (all four zero-module userspace paths are blocked — tested,
see quirks "Host and debug hazards"). The mt7922-sdr model is the
target: the data rides the DRIVER, not a sidecar access module. The
interim step is implemented, verified and installed on the lab host: the
in-tree mt7925 (stable 7.3.10 source, Fedora kernel-devel tree) is
patched with the rawbar allowlist as a `win` debugfs node
(`kernel/mt7925e-win/`); `mt7927_rawbar` is retired and iqd
auto-resolves the driver node. The open firmware remains the path to
owning the DFE priming (fixing the DC-marker tap feed) and the DMA
export.

The host↔MCU protocol is documented in [protocol.md](protocol.md); the
RAM image file format is decoded (protocol.md §6, golden-vector tested
in `firmware/proto/`). The project lives in [`firmware/`](../firmware/)
(design + milestones FW-0a..FW-4 in its README). **The platform runs
fully under open firmware (fw0s, 2026-12-28)**: wm0 v7 boots, loops
forever (staged markers M1–M6, zero traps), RDY=3, and with the driver
patch chain (FW_START fire-and-forget + synthesized NIC_CAPA + CLC/
set_eeprom skips) the stock driver completes probe in one cycle —
**wiphy registers, the win node reads, and iqd streams UDP datagrams
to a client**. The wall map (fw0k–fw0s) and the discoveries are in
`firmware/README.md`: MCU→WM command delivery = machine software
interrupt (MSIP, masked in v7 — FW-1 = unmask + service), BAR≥0x98000
unmapped, power reset does not clear the SYSRAM window, ROM-call
clobber hazard. **FW-2a landed (fw0t–fw0v, 2026-12-28)**: wm0-native
priming captures under open firmware — the pump sequence transcribed to
native RISC-V fills the window with I/Q words; CR0=IDLE disarms.
**FW-2c closed (fw2c probes, 2026-12-28)**: no A-die SPI bridge on
MT6639 (dead zero at the mt7922 address, radio idle AND under load);
HIF L2 remap dead; `0x83/0x88` host-blind by every path — **wm0-owned
priming is the only path** (proven working). Win: ICAP directly
host-readable (CR0 @ `0x0b3090` = `0x400`).
**THE TAP FEED OPENED (fw10–fw12, 2026-12-28/29)**: the missing power
was mt7922-sdr's receive-only MAC-clock op (`0x820e3000 |= 0x100`)
inside priming — the old "store traps" claim was a false inference
(v9 was never proven dead; fw10's guarded probe read back exactly
0x100). fw11/fw12: **bounded deterministic captures** (poll clears,
CR9 = 0x3fc ×2 fires = the pump-era end value, zero free-run) with
**time-varying tap data** (uniq 440/512; lag-1 autocorr ~0.6; I/Q
uncorrelated; std ~11 counts = the ADC noise floor of an untuned front
end). The ROM API table is mapped (tools/rom_api_scan.py: 107/997
entries — BN_CLK/MACCLK/CSD/FLT0/ICAP clusters; the ROM RMWs BN_CLK0/1
as "keep [31:24], set bit10" and does direct lw/sw on 0x820e3xxx).
Remaining to signal: **tuning** (no bridge; fw25 closed the public
register lead — SX0_FREQ_KHZ (0x8300fc00) takes writes that read back
verbatim but does NOT move the LO (three captures <3% spread): the
w1700k "storage, not control" note holds on MT6639, and the real synth
words are WM-internal (sxchan.h, unpublished). fw25's unlock: the WM
MCU READS the 0x83 space fine (host gating only — DFE/CSD/SX/RFINTF
readbacks all exact; RFINTF_7268 = 0x00080808 = w1700k's documented
pre-init value, so the MT7996 map applies). fw26 swept 38 addresses
(all landed): **RFINTF = MT7996 register-for-register** (4/4 documented
values match) but the mt7922 A-die SPI-port offsets (LO/VCO/synth-word)
do NOT exist there (= 0) — the A-die tuning path is bridge-only and the
bridge is dead; the SX blocks are cold (chain-0 zero except 0xfc20=1;
chain-1 zero incl. the stock CHSET trigger). No synth/lock register in
the swept space — on-chip synth control stays in the encrypted WM
domain. Remaining leads: FW-1 association-driven channels — **the
interrupt-service mechanism is now PROVEN on silicon (fw31/v35, both
paths in one fire)**: the register-preserving handler (save x1-x31
sp-relative, record, mepc->saved-ra fixup for the armed-exception
test, restore sp-last, mret) resumed a deliberate illegal-instruction
trap (cause 2, st[17]=2/st[18]=0x91c49e) AND the MCU's intermittently
pending MSIP (st[59]=0x80000003, true a0-a3 from the save area), with
the heartbeat loop running freely afterward (HB advanced across reads).
mip.msip is software-READ-ONLY (fw29 probe) — MSIP is MCU-only and
intermittent (fw23/fw27/fw31/fw34 boots). **fw32–fw34 narrowed the
command LOCATION: the 25-address probe + cross-boot diff (14/25 stable)
confirm CIRQ on MT6639 (SEL=0x37363534 index-byte signature,
IRQ_NUM=0x100) and the IRQ5 exec-primitive slot (0x02208780 =
0x0080eb6e, a ROM-area handler pointer); WF_SW_DEF/mailbox/DMA values
flip at the bit level between boots (live counters, not a static
command payload). The mechanism is IRQ dispatch, not a mailbox payload.
ROM RE closed the static path: the IRQ5 slot = a no-op stub
(0x80eb6e = `c.jr ra`; the 0x80eb70 registration routine fills the
table with it), and the MCU patch is ENCRYPTED (both sections, entropy
~7.998, key_idx=0x1000000 — the same wall as the WM RAM). FW-1's
remaining path = dynamic MSIP-timed observation (costlier).**
**fw52–fw58 UPDATE (2026-12-30) — the encryption wall FALLS at
runtime**: the patch's sec-0 sits DECRYPTED in SRAM at 0x00900000
(code-like structure, pointer-rich pages) — the file-encryption
entropy verdict applies to the .bin, not the runtime image. wm0 dumps
it (readback-verified window channel, fw55–58) and tools/rom_disasm.py
disassembles it (Andes custom ops decoded). The ULM2 IRQ dispatch
table (0x02208780+, stride-0x20 {handler, ctx, id}) is fully mapped:
3 live patch handlers + the ROM no-op stub field; the handlers' ctx
pointers are DEBUG/LOG STRINGS ("CONN OWNERSHIP API", "AHB/ABP Bus
Emit", "WIFI Set PIN: %d"), and the handlers read hardware registers
(0x830c1000–14, 0x7c048200/280/284, 0x7c05ba88) + call ROM APIs —
the WM→patch handoff evidence is now **register/IRQ-based, not a
mailbox** (no mailbox exists in any mapped region: ULM2 structures,
SYSRAM, pool). Full handler call-graph RE is the next bounded step;
dynamic MSIP-timed observation remains the fallback.**
**fw68–fw69 UPDATE (2026-12-30) — the transport search narrowed to
sec-1**: the two-fire ULM2 footprint diff is boot-STATIC (0/3072
words across consecutive vendor boots — no handshake words; the
vendor's live per-boot state = the SW_DEF block alone, 242/256 words
flip). sec-1 (0xe0020000, 224 KiB) is wm0-readable — probe words =
compressed-instruction pairs, boot-stable, no bus hang — and the
47104-word constant scan decoded sec-0's references as pure IRQ/reset
machinery (HOST_INT_STA 0x7c024200 read + 0x89050100/200 bit0 arm =
the arm side of the handlers' RMW-clear; [0x89018108] bit5 strobe;
0x8901810c/0x8105010c mask-all mirror; mie critical sections): no
transport constant. **Exactly one ULM2-base lui exists in either
section — 0xe0030b3c in sec-1** — the FW-1 SERVICE "command location"
RE now targets the three sec-1 hit windows (0xe0020000 / 0xe0020800 /
0xe0030800; fw70), with the dense 12-byte-spaced self-reference
cluster (0xe00209d4+) as the structure clue.**
**fw70 UPDATE (2026-12-30) — TRANSPORT FOUND: sec-1 = the SCIF UART
feature (`sys_patch_common_scif_uart.c`).** The three hit windows
dump clean (mism=0); the head page = a string table naming the module
(`Feature_Patch_init` / `Feature_Function_Pointer_Update`) and its
packet protocol (`cmd/seq/crc/src/dst/msg`, TX/RX queues, `slp` /
`cmd_wake` power commands, retry/timeout states, RX callback); the
register map decodes as 0x7c08f02c irqmsk / 0x7c08f054 TX FIFO
portal / 0x7c08f05c status / 0x7c08e010 MCR / 0x7c05b150 ctl_state /
0x70013014 bit9 "otherOn" (peer power). **The fw62-65 memory
monitors were blind by construction — the transport is a serial
FIFO link in register space, not memory.** FW-1 = wm0 speaking SCIF
packets (fw23's boot MSIP = the signal half). Next (fw71): wm0 SCIF
register snapshots ×3 bracketing the driver storm — prove WM-core
readability of 0x7c08e/f000 + capture the patch's SCIF state when
the WM side stays silent.
**fw71 UPDATE (2026-12-30) — SCIF snapshots: WM-core readability
PROVEN, state static under wm0.** Five blocks (0x7c08f000 / 0x7c08e000
/ 0x7c05b100 / 0x70013000 / 0xe00264c0) snapshotted ×3: no hang,
mismatch=0, S1/S2/S3 word-identical (0 changes) — the patch's SCIF
state does not advance/time out while the WM side is silent.
0x70013014 = 0x300 (bit9 "otherOn" set); 0x7c08f000 block is two
identical 32-word mirror copies; 0xe00264c0 block all zero.
**fw73 UPDATE (2026-12-30) — SCIF TX protocol decoded offline.**
Sec-1 pages `0xe0020000-0xe00217ff` yield the full SCIF packet wire
format (16-byte header with `0x44` magic, u16 time/len=7/cmd/seq/crc
and src/dst/msg outside the CRC), the custom CRC16 at `0xe0021318`
(check `0x7584`), API ids 0–7 with counter vs signed seq split, the
21-slot queue at `0xe00264fc`, and the state machine/TX engine
(`0xe00215ac`/`0xe0020f04`/`0xe00211aa`) over the FIFO portal
`0x7c08f054`. Codec + unit tests: `firmware/proto/src/scif.rs`;
spec: `docs/protocol.md` §8. RX parser `0xe0021800+` still needs a
dump; FW-1 SCIF responder implementation is next once a fire window is
allowed.
**fw74 UPDATE (2026-12-30) — SCIF RX parser dump FIRED and decoded.**
wm0 v69 dumped sec-1 `0xe0021800-0xe00237ff` readback-verified (0
mismatches, `st[96]=74`, `st[100]=0x800`); first attempt failed on a
raw-ELF fire (quirks: pack with `tools/build_fw_image.py`). Decoded
(§8.6): RX staging buffer `0xe0026774` (flag/size/body), WF message pool
`0xe0027368` (20x0x50), RX init `0xe00227fc` repoints feature API-2 to
intake `0xe0022718`, new queue state 5 = "resetting" (drop-all),
`wf_dispatch_scif_msg` `0xe00225de`, and the RX FIFO register family
`0x7c08f070/074/078` + `0x7c08f018` + `0x7c08e068/06c` from the table at
`0xe002256c`. Done: the intake/pool/staging/register-mirror paths are wired into the
host `ScifResponder` (4 new tests, 31 proto total) and the first SCIF TX
experiment is staged as wm0 v70/fw75 (`build/fire/fw75.sh`: baseline →
init-replication → wake → one API-0 frame via `0x7c08f054` → post,
624-word log, magic `0xDE793200`; protocol.md §8.10). The host HIF L2
dance is dead on MT6639, so wm0 is the only proven path to the SCIF
registers. **FW75 FIRED (2026-12-30): the WM-side SCIF hardware path is
proven** — TX portal accepted the frame (counter `0x7c08f058`: 0→4),
firmware CRC16 matched, wake RMW + queue init verified, otherOn set;
and `0x7c08f000` decoded as four coupled SCIF channels (stride 0x40,
types A/B; §8.10). **fw76 FIRED (2026-12-30):** per-leg isolation clean — init and wake
legs produce ZERO diffs; the TX leg alone moves `0x7c08f058/d8→0x0c`
(= 12-byte header length) and `0x7c08f078/f8→0x44000014` (magic-byte
RX latch; one-shot). SCIF registers **persist across fires** (fw75's
writes were fw76's baseline), unsubstantiating the fw75 wake-coupling
claim (protocol.md §8.11). **fw77 FIRED (2026-12-30):** coupling resolved as type-internal
(A↔A `0x14/0x94`, B↔B `0x44/0xc4` — mirrored views of two physical
SCIF ports); wake regs RW; `0x7c08f078` = magic latch + cumulative TX
byte counter (+16/frame); patch SRAM fresh per boot while registers
persist (protocol.md §8.11). **RX pipeline + link lifecycle decoded offline (fw74 page + fw56 ULM2
table, protocol.md §8.12):** `ccif_callback` = `0xe0020ae6` is the
trigger wm0 lacked — ctl_state 2 writes queue state=1 (the patch SCIF
init), ctl_state 3 calls `scif_uart_reset` (`0xe002074e`, "[scif]
reset()" log, queue state **4** check, gp-0x12190 hook); dispatcher
`0xe0020a9e` confirmed (api 0/2/3 tail-calls); `parse_next_packet` CRC
stage computes CRC16 over the RX buffer's first 12 bytes (TX-symmetric)
and sets the `0xe0026774` staging flag on match; the fw56 ULM2 dump
shows a mixed WM+MCU pointer table registering sec-1 functions
(`0xe0022ab4` = 3-arg handler) — the WM-side dispatch-into-MCU
mechanism exists. **fw78 FIRED (2026-12-30):** init/irqmsk/bit30 legs
produced 0 diffs; TX leg = word counter 0→4 + byte counter 36→52.
Hazard range `0x7c08f050-57` reads clean (`0x55`=`0x4441` constant
tag); irqmsk RW; `f040` bit30 RO; nothing consumes TX without patch
code running. **FW-1 reframe**: the ULM2 mixed table implies patch code
is CALLED (shared address space), not woken — wm0 can call patch
functions directly. **gp BASE SOLVED = `0x02212800`** (vendor RAM
region-1 base) — derived offline from the fw57 ULM2 page-2 copy: the
stock FIFO-writer hook (`0x00813c6a` @ window `0x096524` = ULM2
`0x02200504`) + slot offset `0x122fc`; all hook slots cross-check
(protocol.md §8.14). **fw79 FIRED (2026-12-30): THE PATCH CODE EXECUTES ON THE WM
CORE.** gp = `0x02212800` confirmed live (before-values matched the fw57
stock predictions at the derived absolute addresses); the dispatcher
call overwrote FIFO-writer/LISR/API3 slots with the predicted sec-1
addresses and API2 with the RX intake `0xe0022718`. Side effects → fw80
hardened the context (CR9 heartbeat trap removed, gp timer slots
pre-zeroed, IRQs masked, extended stack): **wm0 survived (HB ticking),
but the call NOTIFIED the MCU** — `_scif_init_internal` enqueues a
record via the gp-0x12190 ROM ring doorbell (0x81d412, ring base
0x0220baf4); the woken MCU runs without vendor context and sprays
evolving 0x3fcx3fxx garbage over the shared structures, and wm0's
post-call flow derails (st[96] stuck, no trap). Init also writes 2
bytes through the uninitialized pointer at `0xe0024038`. **fw81 plan:
silent init** — gp-0x12190 → ROM no-op `0x80eb6e`, `0xe0024038` →
scratch, then api 0; expected clean state=1 + slots + wm0 alive
(protocol.md §8.16). **fw81/fw82 FIRED (2026-12-30): SILENT INIT
WORKS** — fw82 (fw79's returning context + notify no-op + pointer
scratch) returned cleanly: all four hook slots = predicted sec-1
addresses, **queue state 1 sticks**, ring idx unchanged. The window
"garbage" is reinterpreted: **the init chain re-triggers the ICAP
capture engine, whose DMA writes IQ samples into the dump window**
(static double-read proved no active writer; fw80's "MCU spray" theory
retired). This is the IQ SDR opening: wm0 + silent init + capture
trigger = first potential open-FW IQ path. **fw83 FIRED (2026-12-30):
silent init FULLY verified** — queue state 1 stable, **ctl_state 2**
(TX-engine gate open), all four hook slots = predicted, logger/notify/
ptr untouched, capture disarm works (CR0 write OK post-init; the SCIF
hardware-init hooks reset the notify ring — benign), zero traps (§8.18).
**fw84/fw85 FIRED (2026-12-30): the TX-engine call COMPLETES** (no
traps, wm0 alive, silent init re-verified 4/4 slots + queue 1, slot
write logged) — but every post-init register readback and all
post-engine words come back as the f32-range [1.4,1.9] 0x3fcx3fxx
pattern, identical across two passes. Three candidates (broken read
path / active writer / window DMA sweep) — **fw86 FIRED (2026-12-30): resolved — the garbage was a TRANSIENT
capture-DMA disturbance.** Gentle delayed probing (3x reads per
address, four checkpoints) is completely clean: queue=1 stable, slot
store landed (mism=0), self-tests correct, done magic intact, zero
traps. fw87 then showed the engine main path HANGS on flow control
(patch FIFO writer waits for free space with the peer dormant);
fw88's block was reset by the hang-induced driver reload storm;
**fw89 FIRED (2026-12-30): THE WM-DRIVEN SCIF TX PRIMITIVE IS
LIVE** — direct portal write counted +12 bytes (f078 0x40→0x4c,
magic latch 0x44), f058 0→4 (counting quirk), clean dump, zero traps
(§8.21). **fw90 FIRED (2026-12-30): RX side static, the TX FIFO
HOLDS the frame** (portal `0x54` reads back our CRC word; counters
+12/+4 reproduced), and the dumped pages identify the ULM2-registered
MCU functions as **PHY/DFE config + status accessors** (config table
`0xe0043c18`, status block `0xe0055xxx`, DFE/PHY poke `0x830ad400`) —
the WM→MCU RF command surface (§8.22). **fw91/fw92 FIRED (2026-12-30): the patch area = the MT6639 PHY
CALIBRATION subsystem** — `0xe0043000` holds the hal_cal_flow/
hal_cal_manu strings (eFuse proc, CAL_VER check, backup cal data,
DPD/EPA gain mode, trace loss, TX downlink protection RFANT/PGP/BW,
cal function names); the "config table" `0xe0043c18` = {4 ULM2
pointers + status pointer}; `0xe0055000` = cal status (sync-like
0x00115577, 12-record 0x08xx22xx table, flag 0xe0054b6e=1). fw91's
st clobber = a block-replacement leftover tail (removed in v87;
fw92 refire fully clean, §8.23). The RF control plane for IQ SDR is
now located. **fw93 FIRED (2026-12-30): the ULM2 CAL context mapped**
— the four status bytes read {0,1,0,1}; a callback-registry pointer
table (ROM + sec-0 + **wm0's own entry 0x0091c000**) sits at
0x02210240/0x02210500-0x02210550 (§8.24). CAL writer-side RE:
**fw94 FIRED (2026-12-31): the PhyAction control loop is mapped** —
`0xe0044000` = TxFlatness/PhyAction CAL module (ANT/TSSI, LNA/PA/FEM
gain, link budget DPC/RFGC, eFuse, BK/RS), `0xe004b000` = 10-handler
PhyAction dispatch table (handlers increment the 0xe0054f9c command
counter and branch on `prPhyCalCmd->ucCmd`) + u16 cal-record streams
(§8.25). Next: the responder RX/response leg and the wider
NVRAM/cal-result area the record offsets index. **fw95/fw96 FIRED
(2026-12-31): the live RX baseline captured** — fw95 lost the
init-triggered capture-DMA race (window swept, living block
clobbered); fw96's 8x CR0=IDLE hardening + header self-heal won:
queue = {state 1, +0x20=2}, api2 hook = 0xe0022718 (RX-side init
RAN), staging/pool zeroed, planted message survives idle (engine
gated), loopback verdict FINAL (peer 0x300 never drains/answers,
own TX never loops back) (§8.26). **fw97-fw100 FIRED (2026-12-31): the intake call chain autopsied**
— the call executes patch code correctly (5 M-mode ecall services
attempted, args recorded via the new trap ring), but the responder's
delivery leg sits BEHIND the monitor service boundary: vendor WM
firmware implemented service a7=0 (MCU doorbell) in its own ecall
handler; wm0 doesn't, so delivery-requiring paths block after 3
failed retries (§8.27). **fw101/fw102 FIRED (2026-12-31): the vendor-service delegation
works end-to-end** — the ROM trap-entry contract (save area
0x022086AC/0x02208698, dispatch via [0x0220025C] -> trampoline
0x80B93A -> sec-0 handler 0x901966 -> service 0x80E0CC) is mirrored
by wm0's ecall path; the filtered delegation entered the real
service, which then **blocked waiting for the dormant MCU's ACK** —
the responder delivery leg ends at an MCU round-trip (§8.28). Next
options: (a) a preemptive machine-timer probe to record the stuck PC
inside the service (the IRQ record+resume path already exists),
(b) animate the MCU peer (notify-ring wake), (c) pivot to the
host-side HIF path for IQ capture.

(Superseded staging note follows for context.) wm0 v69 (`gen 0x20000043`) dumps sec-1
`0xe0021800-0xe00237ff` (8 KiB, readback-verified) to `0x00414000`
(host `0x094000`, magic `0xDE793100`, `st[100]` progress,
`st[107]` mismatch, `st[121]` done). This is the RX half the fw73 TX
decode left at `0xe0021800+`; no SCIF register writes yet. Release
build 8200 B, script `build/fire/fw74.sh` passes `sh -n`; waiting for
an explicit fire window. The
host-side `ScifResponder` model in `firmware/proto/src/scif.rs` now
implements the decoded init/hook table, queue/seq rules, wake/sleep
state machine, TX engine/callback (incl. workaround + API 5 chunking)
and RX validation/dispositions with 6 new tests (26 proto tests total),
ready to drive the post-fw74 TX experiment.
**fw72 UPDATE (2026-12-30) — vendor-mode driver gate restores 6 GHz
Wi-Fi (Band 4, 50 channels; lab 6 GHz association verified), but NOT
the IQ SDR path: 6 GHz IQ capture still requires FW-1/tuning (items 1
and 4); the vendor association does not tune the ICAP tap.**
Deeper RFINTF exploration w1700k-guided, and the WFDMA export path),
**gain** (fw13–fw20: +0xc4 force in
mid-stream EVEN-region position = **real attenuation** (noise std
24.9→2.1, ≈10×, mean unchanged, ×3 boots); the "first mid-stream write
blanks" invariant was REFAMED by fw20 as ODD-REGION blanking (k=1/k=3
all-zero with no CSD writes — even regions k=0/k=2 carry data in every
fire; multi-region work uses even regions only); priming-time force ≈
no effect; **amplification CONFIRMED (fw24: +0xc4 AB(4,2) LNA=4 max —
same-boot lo std 9.9→68.0 = 6.9×, hi ~3× vs the fw20 baseline; gain
control works BOTH sides — LNA=2 attenuates ~10×, LNA=4 amplifies ~3-7×,
AGC between; on the noise floor since tuning is blocked, but the
mechanism is ready for when tuning arrives)**, **rate law DONE
(fw20)**: poll-spin timing over m=3,2,1,0 gives 78:38:20:10 ≈ **8:4:2:1
— the MT7996 four-level law reproduces exactly** (the pump-era
two-level split was an OP_PCOUNT artifact); the 40-MSps-at-m=3
declaration is ratio-backed (absolute calibration still needs an
on-chip clock). **Capture density 2× (fw22)**: the 64->128 packer
(CR10 bit16) packs path 0's t..t+3 into w0..w3 — the odd regions fill
with real data (k=1 uniq 488, was all-zero) and the poll-spin doubles
(78→157) = **4096 useful samples per capture instead of 2048** at the
same 40 MSps (the density/duration knob for FW-3; the odd-region
"path 1 = zero" is superseded in packer mode). **FW-1 MSIP OBSERVED
(fw23)**: unmasking MSIE before the heartbeat loop (v27) fired the
machine software interrupt immediately — mailbox cause 0x80000003, mepc
= the instruction after `csrw mie` (loop entry), so the patch asserts
MSIP as PENDING during boot (priming/capture, while masked) — the
host-command delivery signal is real and localized. Next: FW-1 SERVICE
(wm0 reads the command the patch signals + MRETs instead of masking/
parking — the command location is the RE step). An open minimal
responder image can boot under the stock driver:

- Implement the command subset in protocol.md §6: power control, patch
  semaphore, patch/section download (PLAIN), FW_SCATTER, patch finish,
  FW_START override, chip config NIC_CAPA, WSYS fw-log tag.
- Ship a plaintext RAM image (no encryption flag) so the ROM loads it
  directly; omit CLC or provide our own.
- Bring up enough MAC/PHY state for the driver to believe the device is
  ready (wiphy/netdev registration, IFF_UP), reading/initialising the
  vendor-required blocks from the open driver expectations.
- MCU firmware language/toolchain: Rust `no_std` on
  `riscv32imac-unknown-none-elf` (regular `cargo test` for protocol core);
  inline asm available for Andes custom instructions if needed.
- This is also the unblock path for items 1/2/4/5 above: an open
  firmware owns the DFE priming, the pool and the DMA export directly.

## Long term — full open MAC/PHY

- PHY/RF bring-up: power/clock tree, A-die/RF calibration, DFE init.
  Use behavioral specs from register differentials and the MT7922 work
  as a template.
- MAC: TX/RX paths, WFDMA rings, station/AP state machines, rate control,
  encryption/offload (only what tests require).
- Regulatory and power tables handled host-side via the open driver
  regulatory database.
- Test harness on one card: station/AP, WPA2/WPA3, monitor mode and
  suspend/resume parity goals (compare with m