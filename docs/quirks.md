# Quirks, hazards and negative results

## Lab machine behaviour

- The lab WM recovers often: `Message 00020008/00020016 timeout` then
  `Loading firmware patch` every ~45 s. A working session must survive
  those recovery reloads. The diskless overlay (system-wide bind mount)
  plus the gate's SYSRAM re-baselining do survive; a namespace-scoped
  overlay vanishes and gets replaced by vendor firmware at the first
  reload.
- Status words are unreliable except the ones written AFTER the capture:
  the 4 KiB capture's path-1 half (window words 1024–1535, single-chain
  zeros) covers the status block (words 1024–1071 = MCU `0x415000+`), so
  every capture zeroes words written before the trigger (magic, version,
  OP_LOG readbacks), and an unknown actor adds churn on top. Trust only
  post-capture/stub-written words: phase `w2`, op state `w3–w6`, CR9 `w7`,
  gate words `w16–w23`, `G_LAST` `w46`, and window signatures. Sweep
  state therefore lives in window scratch words 512/513, never in the
  status block. An earlier "gate fired" verdict that relied on word 20
  was a false negative caused by this.
- Reads of the `0x83/0x88` register space (DFE, route, CAPTRIG) return 0
  from the pump even though the writes take effect (exp254: `GRANT_B`
  readback 0 after writing `0xff000000`, route demonstrably working).
  OP_LOG readbacks of that space are meaningless; program those registers
  with full writes only (the old DFE_MUX RMW chain ended with ACT0-only,
  no tap select — the root cause of the ~94% mute captures, fixed by the
  single full write `0x230014`). ICAP-space (`0x8002xxxx`) reads work at
  end-of-run (CR9 poll/log) but read back garbage mid-sequence.
- The WM sometimes settles at "connected (local only)" under heavy event
  injection; association still drives dispatcher entries but full
  connectivity may not complete. No association starvation was observed at
  `CYC_PERIOD = 4096` with 6 kicks/240 s.

## Firmware image hazards

- **The init call's async tail races experiment sections (fw97).**
  The tail (pool memset → counters → api2 slot write → hook
  installer) can land AFTER early sections: fw97 read the hook slot
  = 0 and its plant was wiped mid-section. Fix (fw98+): poll the
  api2 hook slot until in-range before touching the pool. A SECOND
  wipe source also hits pool entry 0 between plant and readback
  (fw97-99; full-entry zeroing) — re-plant immediately before any
  call.
- **The trap handler's `csrw mie, zero` applies to skip-resume paths
  too (fw99).** Restored code that waits on an interrupt never wakes.
  Bank mie at trap entry, restore on resume paths that re-enter
  patch/ROM code.
- **The silent-init call re-triggers the ICAP capture engine — its
  DMA can sweep the log window AND the living block (fw95).** The
  race is not deterministic (fw89/90 won it with one post-init
  CR0=IDLE; fw95 lost). Hardening that won (fw96): CR0=IDLE at 8
  phase boundaries + a post-settle header self-heal. The DMA's
  signature is IQ u16 pairs ~0x3fcx3fxx across the window.
- **The init's async tail writes pool-region pointers as collateral
  (fw96).** Observed: st[95] = 0xe0027a55, st[121] = window word [5]
  = 0xe0027958 (pool entry 19 base), and a planted pool entry's +12
  word = 0xe00279a8 (pool end) within microseconds. Done detection
  must fall back to st[96]+st[100]+st[107] when the magic slots are
  collateral-hit.
- **Block replacements in main.rs must cut at UNIQUE anchors — a
  duplicate anchor leaves a silent leftover tail (fw91).** The v85→v86
  cut matched an earlier duplicate `stw(96, 187);`, so fw90's final-
  state tail kept executing after the fw91 block: st[96]/st[100]/
  st[121] reverted to fw90's values and 9 page-3 words were clobbered.
  After any block replacement, grep for the previous fire's magic
  value and verify zero occurrences in code.
- **The done magic must avoid `0x004150xx` and st[121] (fw90).**
  Both got zeroed by the known collateral writers (the
  0x00415000 MCU-heartbeat/capture area ticks and the patch
  garbage-pointer writes that target st[93]/st[95]/st[121]) while
  wm0's flow had completed (st[96] stuck-value proof). Pick done
  magic words outside those zones.
- **The TX FIFO HOLDS undelivered frames and the portal reads back
  (fw90).** With no peer draining, `0x7c08f054` reads back the last
  written word (our frame's CRC word `0x28ea0000`); the hazard range
  `0x50-0x6c` is otherwise static (0x64 = 0x4441 constant). A future
  peer that drains would receive held frames.
- **SCIF portal writes are HELD (not dropped) when the block's TX
  path is disabled, and counters can lag a fire boundary (fw88/fw89).**
  After a hang-induced driver reload storm zeroed the block (f048=0),
  fw88's 3-word write was not counted in-fire; the vendor-fw restore
  re-initialized the block and the held bytes flush-counted into the
  next fire (f078 52→64 + magic latch). Check counter state across
  fire boundaries before declaring a write lost. The word counter
  (f058) can also over-count: +4 for a 3-word write (fw89).
- **Tight immediate read bursts land in the capture-DMA disturbance
  window; gentle delayed probing is clean (fw86, 2026-12-30).** The
  fw84/85 post-init garbage (identical f32-range 0x3fcx3fxx across
  passes) did NOT reproduce under 3x-delayed reads at four
  checkpoints — every value stable and correct, done magic intact.
  Dump protocol rule: delayed repeated reads + in-register verdicts +
  done-magic integrity check; never trust a single tight-burst read
  after an init/engine call.
- **The window "garbage" is the ICAP capture engine's DMA, not an MCU
  spray (fw82 corrected the fw80 reading).** The patch-init chain
  re-triggers the capture engine; its IQ-sample DMA (I/Q u16 pairs near
  mid-rail DC, 0x3fc0-0x3fe9) overwrites the dump window region
  `0x00414000` and collateral living-block words. The double host read
  10 s apart was byte-identical — the engine ran to completion and
  stopped. Disarm it post-call (`ICAP_CR0 = 0x400` IDLE) before
  reading the dump.
- **The gp-timer pre-zero derails the patch call (fw81 vs fw82).**
  Zeroing gp-0xa574/78/7c (the RX-init installer's timer-handle
  sources) makes the call never return (no trap record, heartbeat
  alive — a silent bus-hang/reset); fw79/fw82's unhardened context
  returns cleanly. Don't pre-zero those slots.
- **The patch init NOTIFIES via the gp-0x12190 ROM ring enqueuer
  (fw80, 2026-12-30).**
  `_scif_init_internal` calls gp-0x12190 (stock = ROM `0x81d412`, a
  12-byte-record ring writer using gp-0xa2b8 base `0x02208548` /
  gp-0xa2a4 idx / gp-0xa2bc flag) with (0x5014, 0x11111111) — the
  record lands in the ROM ring and the MCU core wakes, then runs
  WITHOUT vendor-WM context: an actively evolving 0x3fcx3fxx-pattern
  spray corrupts the queue, timers, hook slots, logger, the window
  dump and living-block words (values change between reads seconds
  apart). wm0's own post-call flow derails (st[96] stuck pre-call, no
  trap recorded, heartbeat still ticking). To init SILENTLY: pre-set
  gp-0x12190 = `0x80eb6e` (ROM no-op) and pre-set the init's indirect
  pointer slot `0xe0024038` to a scratch word (init does `sh zero,
  0(ptr)` through it — random address under wm0).
- **The fw80 heartbeat fix works**: the CR9/CR0 re-reads were the fw79
  killer (the patch init gates the 0x8002 ICAP space → every heartbeat
  pass load-faulted at `0x800230b4`, mcause 5, mepc inside `_start`,
  HB frozen at 1 in an infinite fault-retry loop). v75+ heartbeats
  skip CR9/CR0; wm0 survives (HB ~235 passes/s).
- **Calling patch code from wm0 WORKS — and has side effects (fw79,
  2026-12-30).** Setting gp = 0x02212800 and calling the dispatcher
  `0xe0020a9e` (api 0) overwrote three hook slots with the predicted
  sec-1 addresses (FIFO writer `0xe00200b0`, LISR `0xe002015e`, API3
  `0xe0020182`) plus the API2 slot with the RX intake `0xe0022718` —
  the patch executes on the WM core. BUT the queue state, logger slot
  and wm0's living block were corrupted with frame-data-like values
  and wm0 trapped right after the call (HB frozen at 1). Harden before
  chaining: dedicated far-away stack, IRQs masked around the call,
  pre-zero the gp timer slots the RX-init installer reads.
- **SCIF register state persists across fires (fw76, 2026-12-30).** The
  chip is not power-cycled across rmmod/modprobe/diskless cycles: fw75's
  wake writes (`0x7c08f014/044=0x0000ff3f`) and status reactions
  (`0x70=0x000000ff`, `0x78=4`) were still present in fw76's fresh
  baseline. Any SCIF experiment must snapshot first and account for
  residual state; a "no diff" result on already-set values proves
  nothing (fw76's wake leg looked inert for exactly this reason).
- **fw75's wake coupling is REAL but type-internal (fw77 resolved).**
  A ch2-only strip (`0x7c08f094` → `0x3f`) moved exactly `0x14` +
  `0x94` (type-A group); the type-B pair (`0x44/0xc4`) stayed. With
  fw75 (writing `0x14`+`0x44` flipped all four), wake state is shared
  A↔A / B↔B — the four sub-blocks are most likely mirrored views of two
  physical SCIF ports. Wake registers are plain RW (strip + restore both
  stuck). fw76's "no diffs on wake" was the persistence confound, not
  absence of coupling.
- **Patch SRAM is fresh every boot; SCIF registers persist (fw77).**
  The queue state written in fw76 did not survive fw77 (read 0), while
  `0x7c08f070/078`/wake values did. Re-init the queue in every fire;
  account for residual register state in baselines.
- **`0x7c08f078` = [magic latch | cumulative TX bytes] (fw76/fw77).**
  Low byte counted +16 per 4-word frame across fires (4→20→36); the
  high-byte `0x44` magic latch was NOT updated by a `0x45`-magic frame.
  `0x7c08f058/d8` is a per-boot TX counter (4 words → 4; fw76's 12
  unexplained).
- **The `0x7c08f050-0x57` "hazard range" is read-safe after all
  (fw78).** Two identical rounds: all zeros except `0x7c08f055` =
  `0x00004441`, a hard constant also seen at `0x7c08f064` (stable
  across every fire since fw75 — likely a "DA" die/ID tag). The fw71
  skip was over-cautious for reads; writes to `0x54` (TX portal) remain
  the only proven side-effecting access.
- **`irqmsk 0x7c08f02c` is plain RW (fw78)** — wm0 can enable SCIF
  interrupts (bit meanings unknown). **`0x7c08f040` bit 30 is NOT
  settable (fw78)** — the fw73 "assert bit30" wake step does not apply
  in this state; the writable wake sequence is 0x14/044 `|= 0xff00` +
  0x5c `&= ~0x20`.
- **TX bytes reach RX-side status latches (fw76).** After the 4-word
  portal write, `0x7c08f058/d8` latched `0x0c` (= the 12-byte SCIF
  header length) and `0x7c08f078/f8` became `0x44000014` (`0x44` = the
  frame's magic byte) — a hardware TX→RX loopback or RX latch, stable
  across 64 polls and 2 probe rounds (one-shot, not fluctuating).
- **The `0x7c08f000` SCIF block is four coupled channels, stride 0x40,
  two types (fw75, 2026-12-30).** Types A (`0xf000/0xf080`: wake `+0x14`,
  `+0x00=0x34`) and B (`0xf040/0xf0c0`: wake `+0x04`, TX portal `+0x14`,
  word counter `+0x18`, RX status `+0x30/34/38`). Writing the wake line
  on ch0/ch1 flips ch2/ch3 identically; the free-space field
  `0x7c08f048[23:16]` reads 0 and does NOT track portal writes (the
  TX-engine workaround's "FIFO empty" condition is unreliable here);
  `0x7c08f070` is a status/latch, not an RX data portal. The TX portal
  itself accepts writes with the MCU dormant and the counter at
  `0x7c08f058` counts them — the WM-side hardware path is proven
  without any patch code running.

- **`wm0-fw0.bin` must be the PACKED region-table image, never the raw
  ELF** (fw74, 2026-12-30). `cargo build --release` emits an ELF; the
  bootable RAM image is `tools/build_fw_image.py --wm0 <ELF> --out
  wm0-fw0.bin` (region 0 PLAIN+OVERRIDE @ `0x0091c000` + 16 B PDA
  trailer, regions 1-5 NON_DL len=0, vendor 68 B marker). Firing the raw
  ELF made the driver execute the ELF header as code: living block and
  window read back power-on-random SRAM (all-nonzero high entropy), and
  dmesg showed ~9 `WM Firmware Version: <empty>, Build Time: \x03` +
  `Timeout for initializing firmware` retry cycles. The chip was unharmed
  and the vendor restore was clean. Sanity check after any fire: the
  packed v68 image is 2584 B (build timestamp embedded, so hashes differ
  per build but the size is stable).
- The packer embeds `time.strftime("%Y%m%d%H%M%S")` — image hashes are
  never reproducible across builds; compare SIZES and structure, not
  hashes, when verifying a rebuild.

## Gate and hook hazards

- Entry-based gating needs the floor: `K_GATE = 10_000` fired the capture
  ops during WM boot and killed init (`Message 0002002d` timeouts →
  hardware init failed). `K_GATE = 50_000` boots clean. Boot init itself
  emits a large dispatch burst (~40k), so the floor must stay above it.
- Dispatch entry flow is traffic-dependent: association `nmcli
  down/up` kicks drive tens of thousands of entries; scans also drive
  entries but change channels (DFE mute); ping alone is entry-poor
  (~33 entries/packet); idle is ~100 entries/s.
- Branch offsets in the patch are PC-relative in bytes
  (`(target_idx - branch_idx) * 4`). An early gated stub used the wrong
  displacement and broke `PATCH_FINISH`; the builder selftest now decodes
  every branch target.
- The stub lives inside the rebuilt patch section 0 and is 56
  instructions; the original unconditional `jal` can't reach ROM tail
  `0x81077a` (1.06 MB > ±1 MB), so tail jumps use `auipc + jalr`.
- Pump `.data` writes silently drop at runtime (only SYSRAM writes land —
  status words and capture-window words alike). The gate state lives in
  SYSRAM status words; the sweep state in window scratch words 512/513
  (the status block is capture-clobbered, the window scratch is not).
- The chip never acks `TARGET_ADDRESS_LEN_REQ` (`0x01`). Any section not
  at `0x900000` / `0xe0002800` fails download. Everything custom rides in
  section 0 at `0x900000`; the extended section-0 length (`0x138e0`) is
  accepted at `PATCH_FINISH`.

## Capture hazards

- **Ring mode host-read alias.** With ICAP `CR0.EN` set (ring mode), host
  window reads return frozen page-alias values; reads only work with
  `EN = 0`. Continuous ring capture would need a different export path
  (e.g. FW_EVT pool) — the working path is cyclic one-shot captures
  (arm → trigger → disarm → host read).
- One-shot captures (`CR3=0x3ff`) write beats 0–255 = window words
  0–511 ONLY (CR9 ends `0x3fc` = 4 units/beat × 255 beats). Words
  512–1023 are stale boot-time window contents (stable within a session,
  different across boots) — an early decoder mistake treated them as live
  IQ. The live half is ~90–98% per-tap **DC idle markers** (SEL0
  0x05→`0x08010801`, 0x14→`0x22042204`, 0x18→`0x3ff83ff8`; I==Q, clean
  words) — the full tap sweep (exp256/257) and RF-state experiments
  (exp257: power_save off + 400pps UDP flood, 120k+ datagrams) prove the
  tap never sees AC signal under MODE=0x11; capture timing is NOT the
  blocker. The MT7922-style modes stall: 0x13 and 0x80000013 ("dense
  ADC") never write beats (exp259/260: CR9 stays at the previous region).
  The exp258 "dense-ADC live data" was **vendor-WM blob contamination**:
  every w46 capture's region-2 clean words overlap 100% with a nearby WM
  signature capture, and the WM blob spectrum is flat white noise (not
  band-limited RF). The WM's priming lives in the encrypted RAM code
  (entropy 7.997; the PLAIN patch section has zero DFE/route/ICAP/0x89
  references), and nl80211 testmode is disabled in the lab kernel
  (`CONFIG_NL80211_TESTMODE` not set) — roadmap items 1/3/5 blocked on
  this until the open firmware.
- **No on-chip time source found for in-run measurement.** The MT7922
  TIMER (`0x89020068`, 1 MHz) **TRAPS on MT6639** — a load access fault
  (exp264: five consecutive runs wrote their constants, trapped at the
  XFER of `0x89020068`, `w2=0xFF`, halt; the WM recovered via the
  driver's firmware reload each ~52 s). The MT6639 ROM contains no
  0x89020-page references at all (LUI scan: pages 0x89010/18/40/41/50/72
  only) and the PLAIN patch section references no 0x89-space address. A
  three-pass read-only scan of the host-visible SYSRAM windows
  (`0x080000–0x09ffff`, 32768 words, 3 s apart) found **no free-running
  tick counter**. exp265 closed the last candidate set: the four
  ROM-referenced 0x89 pages are static config registers
  (0x89050100→`0x6fffd`, 0x89050200→`0x2901fd`, 0x89010080→`0`,
  0x890100b0→`0x1e6060e`) and the XFER control slot returned the status
  magic `0xDE7927A7` — the mailbox channel works, but no counter exists.
- **The safe priming-knob battery is exhausted (exp253–268, all
  negative).** Probed with full-write semantics: DFE MODE {0x11, 0x13,
  0x80000011, 0x80000013}, SEL0 taps {0x05, 0x14, 0x18}, RATE0 m {0..3}
  (and m-order swaps), BN clocks {bit25, 0x3840, 0x01b60000 combos},
  CAPTRIG arm (RMW vs full 0x04090100), DFE_CTRL (FREEZE/PAIR_HOLD),
  CR10=0x9c000000 (MT7922 "plain 32-bit word"; bits 30/31 undocumented
  in the MT7996 ICAP reference — no effect), CAPTRIG_CFG=0x11 (bit0 on
  top of SEL_CAPTURE=0x10 — STALLS the capture: CR9 ends 0xbfc = region
  2's last beat, region 3 never written; CFG=0x10 is mandatory). Every
  strobing configuration emits the per-tap DC idle constant even with
  the radio provably busy. CR8 untouched per the exp233 lesson. The tap
  feed opens only inside the WM's own (encrypted) capture path.
- **OP_PCOUNT relative clocks work; the MT7996 rate law does not hold.**
  exp266: busy-wait iteration counts after four 256-beat sub-captures
  (m=3,2,1,0) measured `(34,34,6,6)` — stable to ±1 spin across 5 runs,
  a TWO-LEVEL pattern (`{m3,m2}` vs `{m1,m0}`, ratio ~5.7–6.6), not the
  reference law's 8:4:2:1. Region k also fixed the window page (r0/r1
  page 0, r2/r3 page 2), so exp267 (timing2s, m order swapped)
  discriminates m-driven vs region/page-driven. Absolute sample rate
  remains unknown (no clock); the client's 40 MSps declaration stays
  reference-anchored.
- **Pump stores to the mailbox scratch DO land** (exp264: the three
  probe constants `0xA0A0A0A0/A1A1A1A1/A2A2A2A2` appeared in
  `0x0883c0..c8` on every run) — the mailbox is a working pump→host
  channel, unlike the capture-window pages (dropped) and the status
  block (capture-clobbered). But the slots hold live WM data between
  runs, so a pump write can be overwritten; read them promptly.
- **The whole 64 KiB pool window is live WM data.** Read-only probe of
  rawbar `0x070000–0x07ffff` (exp263 era): lower half 144–201 nonzero
  words/1KiB (structured), upper half from `0x077000` fully high-entropy
  (256/256 unique per 1KiB) — no all-zero offset exists, so a bounded
  ICAP0 pool ring test would clobber WM state. Pool-route streaming is
  blocked while the vendor WM runs (roadmap item 2).
- **ICAP write drops.** 2–9% of the capture's words randomly keep the
  PREVIOUS window content (exp255: the non-mute words of one capture
  exactly equal the prior capture's words at the same positions — bus
  level drops, not a host-read race: the gaps are non-contiguous). A
  saved window can therefore mix variants; treat per-word outliers with
  suspicion and prefer majority statistics.
- **MCU stores into the capture-window pages are dropped.** The pump can
  write the status page (`0x415000+`) and the ICAP engine writes the
  window, but direct MCU stores to window words (tested `0x414800/4`)
  never land (exp255). No scratch state can live in the window; multi-
  capture region position encodes the variant instead.
- **The vendor WM writes its own window data** (dirty-spare-bit, non-IQ
  words across 0–1023+) during association kicks (exp255: captures
  detected with no pump completion). Window-signature change alone is
  not proof of an ICAP capture; confirm with the status block (post-
  capture words `w2/w7/w46`) or region content.
- The sample-rate axis: RATE0 `m` (DFE_MUX bits 17:16) selects the
  capture sample clock `40 MHz << (3-m)` (m=3 = BW20 native 40 MSps;
  m<3 oversamples and holds each value 2/4/8×) — per the w1700k
  reference. The client's 40 MSps declaration follows this law but is
  **uncalibrated on MT6639** (no live signal to measure; roadmap item 1).
- The capture path is RX-only and has no tuning or gain control: the
  vendor WM chooses channel, bandwidth and AGC. Capture content follows
  the channel the card is associated on.
- Source words are 14-bit I/Q (`I[29:16]`, `Q[13:0]`, not sign-extended
  in the word); early decoders that treated them as 16-bit or expected
  sign extension saw wrong signs.

## Host and debug hazards

- **Zero-module userspace BAR0 access is fully blocked on this kernel
  (all four paths tested).** (1) sysfs `resource0` mmap: EINVAL
  (RO/SHARED, RO/PRIVATE; RW: EPERM on the O_RDONLY fd); (2) sysfs
  `resource0` pread: EIO; (3) `/dev/mem` at BAR0 phys: EPERM —
  `CONFIG_IO_STRICT_DEVMEM=y` (lockdown is `[none]`); (4) vendor
  `regidx/regval`: SYSRAM (`0x004xxxxx` window/status) reads back 0
  while a BAR0 read of the same addresses returns data — the WM's
  REG_ACCESS view blocks SYSRAM (ICAP `0x8002xxxx` and CONN_INFRA
  `0x7c087xxx` do work through it: CR0=`0x400`, CR2=`0x100000` reset
  values). Consequence: host-side capture-window access REQUIRES a
  kernel module; the rawbar sidecar is retired — the patched in-tree
  mt7925 driver carries the data (`win` debugfs node,
  kernel/mt7925e-win/, mt7922-sdr model), installed persistently on
  the lab host. A PCIe WiFi device always has its driver module loaded;
  "zero kernel modules" is not physically reachable.
- **Module-install naming gotcha (lab host)**: the distro FILE is
  hyphenated (`mt7925-common.ko.xz`) while the MODULE name is
  underscored (`mt7925_common`); installing a replacement under the
  underscore name leaves depmod resolving the old distro file. Install
  under the distro's hyphenated name + `depmod -a`.
- **debugfs `f->private_data` does not reach a seq_file `show` on this
  kernel** (the first win-node implementation oopsed with
  `m->private == NULL`). Use a file-static device pointer set at
  registration (the rawbar-style global pattern) — kernel/mt7925e-win.
- `regidx/regval` is MCU-mediated and does not give the host the WF
  register view: reading `0x8002xxxx`, `0x009xxxxx`, `0x022xxxxx`,
  `0xe00xxxxx` returns zero. Only CONN_INFRA-style blocks (e.g.
  `0x7c087xxx`) work through it. (Correction, exp267 era: ICAP
  `0x80023090/98` DO return real values — `0x400` idle / `0x100000`
  reset; the earlier "all WF registers zero" note over-generalized.)
- **`regidx` CAN read parts of the `0x83000xxx` WF/MAC-top page space**
  (2026-12-27 sweep, 64-byte stride over `0x83000000..0x8300ffff` +
  dense scans of hits): 12/256 sampled registers nonzero with
  structured values (`0x83000000=0x54837577`, `0x83000108=0x00000f18`,
  `0x83000150=0x0040f0fa`, `0x83000e1c`-page neighbor
  `0x8300e01c=0x02004080`, ...), while `0x8308xxxx/0x8309xxxx`
  (CSD/DFE/BN pages), `0x830a1004` (CAPTRIG_CFG), `0x830ad448`
  (DFE_MUX) and `0x88009004/28` all read 0 through it. So the readable
  surface is the MAC/WF-top pages only — the RF/synth and DFE pages
  stay hidden; tuning/gain (roadmap item 4) remains blocked, but the
  MAC-top page is now a host-visible observability surface (read-only;
  no write path — host writes to `0x83` space are dropped).
  **fw25 REFRAME: the gating is HOST-side only — the WM MCU reads the
  0x83 space fine.** wm0's direct probes read DFE_MUX (0x830AD448) =
  `0x00230014` (exactly its own priming write), CSD +0xc4 =
  `0xf4000000` (live AGC state), SX0_FREQ_KHZ = the written values
  verbatim, and RFINTF_7268 (0x83007268) = `0x00080808` — the exact
  pre-PHY-init value w1700k's phy.h documents for MT7996, so MT6639's
  0x83 map matches the MT7996 layout in the RFINTF region. (exp254's
  "WM-context reads return 0" was the host-mediated regidx/regval path,
  not direct MCU loads; mt7922-sdr's sdr_mcu_op pure-read works the
  same way on MT7922.) Consequence: wm0 can read-map the synth/RF
  space itself — the host stays blind, but the firmware does not have
  to probe write-only anymore.
- Host writes to SYSRAM, MISC upper bits and WF registers are ignored.
  The rawbar module exposes only an allowlist of writes and should be
  treated as debug-only; a wrong register write can hang the deck.
- The vendor ROM/OTP FWDL key is hardware-bound and not recoverable; do
  not spend time looking for it in ROM/OTP (exhaustive scan + OTP
  crack battery negative; bus_sec is runtime session crypto, not
  download).
- Early probe firmware images without a valid release metadata block made
  the driver walk past the firmware buffer and oops at probe
  (`offset + 16` release-info parse).
- BT core recovery: no software-only recovery after a wedge; true power
  removal only.

- **The v110 "dead test slots" are not dead on MT6639.** The mailbox
  scratch area (MCU `0x004083c0..df`, host `0x0883c0..dc`) holds stable
  WM data (exp263: quasi-static non-zero words persisting across
  minutes) — do not assume it is free scratch for pump→host channels.
- **The K_GATE floor is entry-flow bound.** K_GATE=50_000 dispatch
  entries: idle + kicks only ≈ 90 entries/s ⇒ ~9 min to the first
  capture (exp263: delta stalled at ~23k in 300 s, pump never ran); a
  ~400 pps UDP flood drives thousands/s ⇒ first capture in <1 min.
  Fire scripts must drive real entry flow (flood/kicks/scans).

- **FW_START is acked by the firmware, not the ROM (open-firmware
  boot, fw0d/fw0e 2026-12-27).** The ROM's FW_START handler answers
  every FW_START immediately EXCEPT the one that completes the
  downloaded-vs-required RAM-type mask; on the completing one it starts
  the core and the started firmware sends the reply via the ROM
  download-event routine ((seq, status); MT7996 measured: handler
  0x00838c7a, event routine 0x0083891c, mask u16 @ 0x0222b53e/40,
  sequence u8 @ 0x0222b588 — w1700k fw_format.h, same generation).
  MT7927 has one RAM type (WM), so its single FW_START IS the
  completing one: the vendor WM acks it (which is why the stock driver
  works), a custom image that never calls the event routine sees
  "Message 00000002 (seq N) timeout" + "Failed to start WM firmware"
  and a reset loop — even though the custom code IS running (wm0's
  heartbeat ticks at host 0x095000 throughout). Observed corollary:
  a PDA-invalid region acks FW_START instantly (fw0 attempt 1) while a
  PDA-valid one does not — consistent with the ROM skipping the
  start/handshake when no region was accepted (inferred; the mask
  mechanics themselves are measured on MT7996).
  kprobe timeline (fw0d): every other load command acks in <3 ms; only
  FW_START (cid 0x02) never answers. Consequence: wm0 must call the
  MT6639 event routine at entry (FW-1), or the driver must send
  FW_START with wait_resp=false (mt7922-sdr's pattern).
- **wait_resp=false unblocks the whole load sequence (fw0f
  2026-12-27).** With the patched `mt76-connac-lib.ko` (FW_START
  fire-and-forget) + wm0: load_ram passes, the N9_RDY poll PASSES
  (wm0's direct `0x7c0600f0 |= 3` store lands from the WM core), and
  the only remaining wall is the first runtime command —
  `MCU_UNI_CMD(CHIP_CONFIG)` NIC_CAPA (`Message 0002000e timeout`),
  which the vendor WM answers with its own resources. wm0 must learn
  to receive/answer host commands (FW-1 v4).
- **Module-reload gotcha (lab host).** `rmmod mt7925e` — and even
  `modprobe -r mt7925e` — leave `mt792x_lib` holding
  `mt76_connac_lib` resident; `modprobe mt7925e` then REUSES the
  loaded module and a replaced `.ko` on disk never loads (cost two
  fw0f attempts). Unload the full chain explicitly
  (`mt7925e mt7925_common mt792x_lib mt76_connac_lib mt76`) and check
  `/proc/modules` before reloading.
- **The NIC_CAPA command never reaches the MCU_DMA0 rings
  (fw0g/fw0i/fw0j).** Byte searches of the host-visible SYSRAM window
  (mid-wait snapshots) and wm0-side dumps of the ULM2 ring area
  (RX2/RX3 descriptor bases 0x0226ca00/cc80 + payload slots + ring
  registers) show no NIC_CAPA frame and a frozen ring idx (0x27)
  during the driver's 3 s wait — host-command delivery to the WM is
  not via those rings. RDY register (BAR 0x0e00f0 = bus 0x7c0600f0)
  reads 0x3 under wm0: the WM core's direct store to CONN_ON_MISC
  lands. Also: NIC_POWER_CTRL at each load cycle re-inits the visible
  SYSRAM window (diffs vs a running-WM baseline are ~97% noise).

- **Open-firmware platform runs (fw0n–fw0s, 2026-12-28).** With the
  driver patch chain (FW_START fire-and-forget; NIC_CAPA synthesized
  dual-band/2-chain; CLC + set_eeprom skipped), the stock driver
  completes probe in ONE cycle under wm0: wiphy registers, the win
  node reads, iqd streams 16 UDP datagrams to a client, RDY=3. The
  wall map and the fixes are in firmware/README.md (fw0k–fw0s table).
- **BAR↔MCU mapping + the unmapped-tail hazard.** BAR = MCU −
  0x380000 (fixed windows 0x80000↔0x00400000, 0x90000↔0x00410000).
  Verified-mapped for the capture/dump area: BAR 0x94000–0x97840;
  **BAR ≥ 0x98000 reads zero** (unmapped or not RAM) even though the
  rawbar allowlist covers 0x90000–0x9ffff — debug scratch/markers
  must stay inside the verified range (fw0q read "all-zero markers"
  at 0x98000 while wm0 was actually running fine).
- **The load-cycle power reset does NOT clear the SYSRAM window.**
  Stale dump/marker residue persisted across fires (fw0q→fw0s); the
  fw0g "power cycle re-inits the window" note was really the vendor
  WM's own live state dominating the diff. Generation-stamp any
  scratch area you read back after a fire.
- **MCU→WM signaling = machine software interrupt (MSIP) — CONFIRMED
  (fw23, 2026-12-29).** wm0 v5/v6 trapped on mcause 0x80000003 during
  normal execution (fw0q/r). fw23 unmasked MSIE before the heartbeat
  loop (v27): **mailbox[4] = 0xA0000003 (mcause 0x80000003 | tag) —
  MSIP FIRED**, and mailbox[5] = mepc 0x0091c2b8 pins to the instruction
  right after `csrw mie, t0` (the MSIE enable) — so the MSIP was already
  PENDING (asserted by the patch/MCU during priming/capture while
  masked) and fired the instant MSIE was enabled, at loop entry; step
  stayed 0x0E (STEP_MAC_RD), `mb(0, STEP_LOOP)` never ran. The platform
  was fully alive before the park (CR9a = 0x3fc bounded, CR0dis = 0x400,
  MACCLK = 0x100). The handler masked mie first (clean park — a pending
  MSIP would otherwise wake the wfi loop) + recorded cause/mepc. This is
  the host-command delivery path (w1700k mcu_irq.h: software IRQs + CCIF
  mailboxes); **FW-1 next = service the MSIP (read the command + MRET)
  instead of masking/parking — the command location is the RE step.**
  The fire also re-confirmed grant gating: M4-M6 (written while the
  grant was held) dropped; MACCLK + handler trap copies (after release)
  landed.
  **fw27 (2026-12-29) answered the service question with a hazard of
  its own.** (1) mip.msip IS software-writable: v31 self-asserted it
  (csrrs bit 3) and the trap fired deterministically — the mechanism
  no longer depends on the MCU's intermittent assertion. (2) The
  handler recorded full context (mcause/mepc/mscratch/a0-a3) and
  MRET-RESUMED: heartbeat pass 1 completed (HB 0→1, all stamps
  correct). (3) **But resume without register preservation kills the
  resumed code**: RISC-V trap entry saves nothing, and the handler's
  asm freely uses a0-a7/t0-t6 — pass 2 died on a load access fault
  (cause 5, epc = the heartbeat's HB load `lw x13, 0x4e0(x11)`) and
  wm0 parked. The same heartbeat ran 100+ passes fault-free when not
  resumed. **A production FW-1 service needs a register-preserving
  handler.** The disassembly pins the chain: trap_handler = 0x91c464
  (nm), mepc = 0x91c460 (the back-edge region just before it), and the
  heartbeat's HB access runs through x11 whose `lui x11, 0x0091c`
  (&HB upper) is LICM-hoisted — x11 stays live across the loop. The
  handler clobbered x11; MRET returned to the back-edge; pass 2's HB
  load went through the clobbered x11 → cause 5 → park. **The v32
  design**: `la sp, _stack_top` at _start (the linker provides it),
  handler saves x1-x31 sp-relative (-4..-124; sp self-saved by
  `sw x2, -8(sp)` — no base-register problem), restores sp-LAST before
  mret; verify no compiler frame in the handler (a frame would collide
  with the save area). And the trap-time registers are wm0's own, not
  an MCU-passed payload: the command LOCATION remains the open RE step.
  **fw29–fw31 closed the mechanism question on silicon.** (1) fw29's
  mip readback probe: **mip.msip is software-READ-ONLY** on this core
  (st[15]=0 after csrrs-assert) — fw27's "self-MSIP fired" was really
  the MCU's intermittent assertion being pending in that boot (it fired
  in fw23/fw27/fw31, not fw26/fw28/fw29/fw30). (2) fw29's deliberate
  TIMER-page load (0x89020068) did NOT trap on the WM core (the
  pump-era "TIMER traps" was host-side) — memory-access trapping is
  address-map dependent. (3) fw30's illegal-instruction test didn't
  fire because the compiler DCE'd the call (see the nomem hazard
  entry). (4) **fw31 (v35) proved the full path twice in one fire**:
  the reserved-funct3 illegal instruction trapped (cause 2, recorded
  st[17]=2 / st[18]=0x91c49e), the mepc->saved-ra fixup resumed into
  _start (st[16] marker), and the MCU's MSIP — pending in that boot —
  trapped at the MSIE unmask (st[59]=0x80000003, TRUE a0-a3 from the
  save area), with the register-preserving restore+mret leaving the
  heartbeat loop running freely (HB advanced across reads). The
  save->record->fixup->restore->mret->resume mechanism is proven for
  BOTH the exception and interrupt paths; FW-1's open question is the
  command LOCATION, not the mechanism.
  **fw32–fw34 narrowed the LOCATION (2026-12-29).** The 25-address
  probe (CIRQ/DBGIF/WF_SW_DEF/mailbox/CCIF/ULM2/DMA) + cross-boot diff:
  14/25 values STABLE across boots — including **CIRQ SEL (0x89010040)
  = 0x37363534 (consecutive index bytes, the MT7996 signature — CIRQ
  exists on MT6639)**, **IRQ_NUM (0x890100d8) = 0x100**, and **the
  IRQ5 exec-primitive slot (0x02208780) = 0x0080eb6e (a ROM-area code
  pointer — the w1700k host-writable handler slot structure exists)**.
  The WF_SW_DEF (0x004014xx) / mailbox (0x00407cxx) / DMA-desc values
  DIFFER at the bit level between boots (single-bit flips = live
  counters/status) — real firmware activity, not random SYSRAM and not
  a static command payload. CCIF peer addresses read zero. **Conclusion:
  the command mechanism is IRQ dispatch, not a mailbox payload.**
  **The ROM RE closed the static path (same day):** the IRQ5 slot
  target 0x80eb6e is a single `c.jr ra` — a NO-OP STUB (w1700k's
  "nothing takes it" pattern); the routine at 0x80eb70 is the retail
  registration filling the IRQ descriptor table with that stub (79
  iterations, a1=0x80EB6E); the line-5 code calls the dispatcher-family
  function at 0x80a090 with (0, line, 0, 0, 0). And **the MCU patch is
  ENCRYPTED** — both sections (`type=0x00030002 key_idx=0x1000000`,
  sec 0 → 0x00900000 / 72 KiB, sec 1 → 0xe0020000 / 224 KiB) measure
  entropy 7.9975/7.9991, the same wall as the WM RAM code (7.9974).
  The MCU-side relay logic (what it writes before asserting MSIP) is
  unreachable by static RE; FW-1's remaining path is dynamic
  (MSIP-timed observation across boots), and the probed static regions
  already show live counters, not payloads.
- **The 0x89020068 "TIMER" read bus-HUNG the core in 2 of 3 boots
  (fw32/fw33, 2026-12-29).** fw29's single read worked (no trap, call
  returned); fw32 hung on it as the first 0x89 access (st[96]=1, no
  trap record => bus stall, not an exception); fw33 hung on it again
  as the LAST probe (st[96]=41) — while the other seven 0x89 reads
  (CIRQ/DBGIF/ASSERT) completed in the same boot. The TIMER page's
  accessibility is boot/state-dependent (clock-gating suspect); the
  reads were removed in fw34/v38. The absolute-rate timebase lead is
  deferred. General rule: one-shot probe reads must be RISK-ORDERED
  (proven-safe spaces first, suspect addresses last, progress-stamped)
  — fw33's ordering is what preserved the 25 probe values despite the
  hang.
- **Rust inline-asm `nomem` + no outputs = pure = DCE'd (fw30,
  2026-12-29).** A deliberate-trap test written as
  `asm!(".long 0x00057583", options(nostack, nomem, preserves_flags))`
  inside an `#[inline(never)]` fn produced NO trap — the compiler
  treated the side-effect-free-looking asm (no outputs, no memory) as
  pure and **deleted the call entirely** (the fn stayed in the ELF as
  an unused symbol; the marker after the call was written by the normal
  return). Dropping `nomem` (asm may touch memory => side-effecting =>
  call kept) fixed it — fw31's disassembly shows the call as
  `auipc x1,0 + jalr x1,x1,0x7e` (the auipc+jalr form — jal-only
  disassembly scans miss it; check for BOTH forms). Rule: trap/side-
  effect test asm must either omit `nomem` or have an output; and
  verify the call exists in the disassembly before firing.
- **ROM function clobber hazard.** The ROM FW_STATE setter (0x837d1c)
  uses a4/a5 internally; an asm call block that declares only a0/ra/t0
  lets the compiler keep live values there across the call — one
  marker store misrouted (fw0r: M3 landed at a garbage address).
  Declare ALL caller-saved registers clobbered around ROM calls.
- **iqd needs `--bind 0.0.0.0`.** Without it `sendto` fails with
  EINVAL (the default bind leaves the socket unusable for the unicast
  path) — bit us twice (first e2e, fw0o).

- **First captures under open firmware (fw0t–fw0v, 2026-12-28).** The
  pump-era capture sequence transcribed into wm0 (native RISC-V, no
  vendor WM) LANDS: the window fills with I/Q-format words. Engine model:
  TRIGGER = continuous IQ stream; the CAPTURE busy bit clears early/racy
  (CR9 = 11 words observed); an undisarmed engine runs past ADDR0_END and
  fills the whole 16 KiB window; **CR0 = IDLE disarms** (CR9 freezes,
  window static). The pump-era boundedness was vendor-WM PHY state, not
  the op sequence (BN_CLK full write 0x02003840 did not restore it). The
  tap is still a DC idle constant (per-boot value, ≠ the vendor-WM-era
  0x22042204) — live RF needs the analog side (FW-2c: A-die bridge).
  Details: firmware/README.md fw0t–fw0v.
- **0x820e3000 (MAC clocks) STORE TRAPS on MT6639.** wm0 v9 died there
  (located by elimination in one fire: v10 dropped only that store and
  ran the full sequence — mailbox step trace + trap record). Same class
  as the 0x89020068 TIMER load trap: some 0x8x pages are unmapped for the
  WM core. The mt7922-sdr receive-only MAC-clock op is unreachable from
  wm0. Never store there; if the page is ever needed, probe it with the
  trap handler installed.
- **The mailbox dead slots (0x004083c0..df) are PAIR-ALIASED.** Five
  independent proofs (fw0v): consecutive 32-bit stores land on the same
  physical word — magic/gen, M1/M2, M3/M4, M5/M6 and CR8/HB pairs all
  read back equal (last write wins at both addresses), through the clean
  `readl(bar0+off)` window path. Corrects the exp264 "three constants
  landed" note. Use stride-8 (0x0883c0 + 8k → distinct physical words,
  8 slots) or another scratch for distinct stamps. The v110 responder
  slots (0x088380..bf) are a separate question — not re-verified here.
- **`.text.entry` placement is load-bearing (fw0t).** FW_START jumps to
  the fixed override 0x0091c000; wm0 v8 let the compiler emit
  priming/sub_capture above `_start` and the jump executed sub_capture
  with garbage args (RDY=1, 5 reset cycles, random-SYSRAM markers).
  `_start` now carries `#[link_section = ".text.entry"]` (wm0.ld orders
  it first). Never rely on Rust emission order for the entry.
- **Pool route entry point (FW-3).** rawbar allowlist: host 0x070000-
  0x07ffff = MCU 0xe0400000 = "WF_UMAC_SYSRAM host window (64 KiB ICAP0
  pool buffer)". The pool ring's host-side read path likely starts here.

- **No A-die SPI bridge on MT6639 (fw2c, 2026-12-28).** The mt7922-sdr
  bridge (dev `0x7c004000` = host BAR0 `0x0f4000` via the driver's
  fixed_map) is dead zero on MT6639 — status/die-ID/crystal reads return
  0 with the radio idle AND under load (8 passive samples + ping
  traffic). The mt7922-sdr tuning/gain/rate path does not transfer to
  this chip. Read-only probes; no fire needed.
  **fw25 addendum — the memory-mapped fallback also fails at the public
  register level:** the w1700k SX0_FREQ_KHZ record (0x8300fc00, the
  only public synth handle — phy.h: "Used as storage, not a control")
  accepts writes that read back verbatim (2437000/5180000/0, exact),
  but three captures around the writes are statistically identical
  (<3% spread): the LO does not move. The real synthesizer words are
  in the unpublished sxchan.h (WM-internal, encrypted domain). What
  fw25 DID unlock: MCU-side 0x83 reads (see the host-blind entry) +
  the RFINTF map match — the read-map sweep of 0x83007xxx/0x8300fcxx
  is the remaining concrete synth lead.
  **fw26 executed that sweep (38 reads, all landed, no hangs):** the
  RFINTF matches w1700k's MT7996 documentation register-for-register
  (0x7268=0x00080808, 0x726c=0xf0, 0x730c=0x00020000, 0x728c=
  0x44464446 vs documented write 0x44664447) — but the mt7922 A-die
  SPI-port offsets (0x184 LO / 0xc04 VCO / 0xc68 synth-word) do NOT
  exist in RFINTF (0x7184/0x7c04/0x7c68 = 0): the A-die tuning path is
  bridge-only, and the bridge is dead here. The SX blocks are cold
  (chain-0 all zero except 0xfc20=1; chain-1 all zero — the CHSET
  trigger reads stock 0). No synth/lock/frequency-word register found
  in the swept space; the on-chip synth control stays inside the
  encrypted WM domain.
- **The capture DC state is BOOT-DEPENDENT — only within-boot
  comparisons are valid (fw20–fw26, three distinct states).** The same
  priming + capture config lands a different analog/DC state per boot:
  (1) top-edge pedestal — mu ~16340, sd ~10-30, lag-1 ac ~0.6-0.73
  (fw20 fw22 fw24); (2) clipped both-rails — ~50/50 bimodal at
  0x0000-0x024B and 0x3D6F-0x3FFF, nothing between (fw25, the boot
  after fw24's LNA=4 force — prime suspect residual analog gain);
  (3) mid-scale wide — mu ~8180/8200, sd ~5400-5800, ac ~0.30-0.35,
  near-uniform histogram (fw26; statistically ≈ the fw21 POOL format).
  The pedestal sits suspiciously near the 14-bit ceiling (16383), so
  state (1) may itself be a saturated-DC artifact and state (3) the
  linear one — unresolved. Consequence: cross-boot std/mu comparisons
  (e.g. "baseline vs force" across fires) are MEANINGLESS; every gain/
  rate/tuning test must capture its own baseline in the same boot (the
  fw24/fw25 within-boot designs). This also explains the fw24 "hi-half
  dropout anomaly" as state noise, not a force artifact.
- **The HIF L2 remap dance is dead on MT6639.** L1 ctrl `0x155024`
  writes do not stick (readback 0 after `wr`), and the `0x130000` window
  is fixed-function: identical word patterns for every L2 target
  (incl. the CR0 control test, which must read `0x400`). The host cannot
  reach `0x83xxxxxx`/`0x88xxxxxx` this way.
- **`0x83xxxxxx` DFE/PHY + `0x88xxxxxx` route space are host-blind.**
  Not in the fixed_map (except the `0x830c0000` page → host `0x000000`,
  reads 0); regidx/regval (MCU-mediated) reads 0 for `0x8308xxxx+`;
  WM-context reads return 0 while WM-context writes take effect (exp254
  + fw2c). **wm0-owned priming is the only path** — fw0t–fw0v prove it
  works; the host sees results through the ICAP window.
- **ICAP is directly host-readable (fw2c win).** fixed_map
  `{0x80020000 → 0x0b0000}`: CR0 at host `0x0b3090` reads `0x400` (the
  documented reset value) with no MCU mediation. The whole WF_TOP_MISC
  page is host-visible; rawbar allowlist extended accordingly (plus the
  `0x0f` CONN_INFRA window and the HIF dance registers, all documented
  in the module header).

- **The route grant gates ALL window stores (fw0w/fw0x/fw0y,
  2026-12-28).** While `ROUTE_GRANT_B` is held ("route type 1: ICAP0
  owns the window"), **MCU stores to the whole 16 KiB window drop** —
  only the ICAP engine writes. Proven: wm0 v11/v12 (grant held) were
  provably alive (mailbox step=0x0B, HB path executing) and rewrote
  their living blocks every ~140 ms pass at BOTH candidate pages
  (0x00415000 status page and 0x00417740 marker page) — the host read
  stale residue at both. fw0s's v7 markers landed clean at 0x417740
  because v7 never primed the route. **Fix (v13, fw0y-verified):
  release the grant (ROUTE_GRANT_B = 0) after the disarm** — the window
  returns to normal SYSRAM, MCU stores land (living block clean, HB
  ticking 0x55→0x6a over 3 s), and win-node reads keep working
  (grant-free = fw0s-era behavior). exp255's "status page accepts
  stores" was pump context before its own route setup. Diagnostic
  layout under wm0: one-shot diagnostics → stride-8 mailbox slots
  (0x004083c0+8k); living block → 0x00417740 after grant release.
- **The capture engine's missing power was the MAC clock — SOLVED
  (fw10–fw12, 2026-12-28/29).** Without it, engine behavior was
  boot-random: fw0v free-ran to ADDR0_END (CR9=1024); fw0w/x/y/z
  stalled (busy never cleared, CR9=0, zero beats) — 4 stalls vs 1
  free-run, and no BN_CLK value stabilized it (bit25-only, 0x02003840,
  0x01b63840 all stall or free-run; the ROM RMWs BN_CLK0/1 as "keep
  [31:24], set bit10" — the mt7922 low gates 0x3840 are not part of
  the MT6639 pattern). **The unlock: mt7922-sdr's receive-only MAC-clock
  op (0x820e3000 |= 0x100) INSIDE priming** (after CAPTRIG arm, before
  TRIGGER). fw11/fw12: bounded deterministic captures — poll clears,
  **CR9 = 0x3fc = 1020 exactly (×2 fires, the pump-era end value)**,
  zero free-run — and the tap finally carries **time-varying data**
  (uniq 440/512; lag-1 autocorr ~0.6 decaying to 0; I/Q uncorrelated;
  std ~11 counts = the ADC noise floor of an untuned front end). The
  old "0x820e3000 store traps" claim (fw0v, inferred from v9's death)
  was WRONG — v9 was never proven dead (its markers were grant-gating
  drops); fw10's guarded probe read back exactly 0x100 (write + read
  both work). The ROM's MACCLK cluster (66 LUI sites, 0x82a0c0+) does
  direct lw/sw RMW on 0x820e3xxx — the page is normally addressable.
  Still true: check the mailbox CR9 stamp (slot 1, |0x40000000 =
  timeout) before trusting any fire's window content.

- **CSD gain on MT6639: control DEMONSTRATED both sides — attenuation (fw16-18) + amplification (fw24); blanking invariants resolved
  (fw13–fw19, 2026-12-29, six fires).** The mt7922-sdr gain template
  (+0xc4 RXGAIN force, +0x108 RFDGC, +0x150, +0xd0) reaches the capture
  path (writes land; the CSD space is live for wm0) but:
  1. **REFRAMED by fw20, then RESOLVED by iq_format.h: the "first mid-stream CSD write blanks the next capture" was ODD-REGION blanking = PATH 1, not CSD.**
      fw20 (four bounded captures, NO CSD writes) reproduced the all-zero k=1/k=3 captures. The mechanism (iq_format.h:45-58,76-82): a beat is the ICAP writer's 128-bit unit — w0,w1 (low half) = **path 0**, w2,w3 (high half) = **path 1** — and "path 0/1 are the first/second ACTIVE RX stream; with a single-chain mask path 1 is all zero." The window pages split the halves: 0x414000 = beats 0-511 LOW (path 0), 0x415000 = beats 0-511 HIGH (path 1), 0x416000/0x417000 = beats 512-1023 low/high. So regions k=0/k=2 (even) = path-0 pages (data); k=1/k=3 (odd) = path-1 pages — **all zero under wm0's single-chain DFE_MODE=DOMAIN0**. Not a route bug, not CSD: the beat structure. Even regions carry the full path-0 stream; the odd pages fill only with a dual-chain mask or the 64->128 packer (path 0 t..t+3 in w0..w3, doubling samples/beat) — **CONFIRMED by fw22**: CR10 bit16 (MT7996_ICAP_CR10_64B_128B_EN) in window mode filled k=1 (uniq 488, was ALL-ZERO in fw20) and doubled the poll-spin (78→157, ×2.01) = 2× useful samples per capture (4096 vs 2048) at the same 40 MSps — the density/duration knob for FW-3. The settling/chain/value theories were chasing the wrong variable.
  2. The SECOND write sequence (0→force) yields coarse quantized data
     (uniq 84–88, zero dropouts) or wide+dropouty (LPF=9: uniq 506,
     136/102 dropouts). **The uniq-84 coarse state = real ATTENUATION:
     std 2.1–2.2 vs baseline 11.5–31.7 (≈10× smaller) at an unchanged
     mean (mu ≈16345) — the noise-floor AC shrinks 10×, reproduced
     across three boots (fw16/17/18 k=2). +0xc4 force in second-sequence
     position = usable amplitude control (attenuation side); the blank
     has a workaround (dummy write first).**
  2b. **AMPLIFICATION confirmed (fw24, 2026-12-29): +0xc4 = AB(4,2)
     (LNA=4 max, LPF=2 narrow) AMPLIFIES — same-boot lo std 9.9
     (baseline) -> 68.0 (force) = 6.9x, hi ~3x vs the fw20 clean
     baseline (23.3 -> 71.4); mu drops slightly (16339->16138), the low
     edge extends (0x3f01->0x3e32), the high edge clips near the ceiling
     (0x3fd5) — asymmetric against the DC-pedestal/14-bit ceiling. With
     the AB(2,4) attenuation (item 2), +0xc4 RXGAIN now controls capture
     amplitude on BOTH sides: LNA=2 attenuates (~10x below AGC baseline),
     LNA=4 amplifies (~3-7x above), AGC between. On the noise floor
     (tuning still blocked) — amplifies noise, not signal, but the gain
     MECHANISM works and is ready for when tuning arrives. Spin counts
     identical (st[14]=st[15]=78) — gain doesn't change the sample rate.**
  3. +0x108 (AGC_RFDGC, "gain units not decoded" per w1700k) MAX =
     blank; =0 restores clean baseline.
  4. Priming-time force ≈ clean baseline (fw19 uniq 484 vs 440–444;
     fw13's 4-offset combo added 42/20 dropouts).
  5. Clean baselines are clean: 0/512 dropouts in five fires (fw18's
     191/203 was a boot anomaly). Region k=3 would clobber the marker
     page (word 3536) — multi-region fires stay at k≤2.
  Remaining leads: w1700k's AGC-table port (+0xdc: WR bit31, IDX
  [21:16], VAL[15:0]; vendor 2.4 GHz values 0x022197d4 stride 8, 50
  entries — the vendor gain mechanism is AGC-table-driven), a CAPTRIG
  re-prime hypothesis for the mid-stream blank, decoding the uniq-84
  coarse state. Full table: firmware/README fw14–fw19.

- **FW-3 pool routing VALIDATED (fw21, 2026-12-29).** The cap_route.h
  recipe works on MT6639: GRANT_B = 0 (no window grant needed for the
  pool), WPATH +0x28 bit0 = 1 (ICAP0 pool write-path; bit10/window off)
  → beats land in the ICAP0 pool buffer (host 0x070000 = MCU
  0xe0400000): nonzero 256/512, uniq 257, clean stride-4 structure (2
  data words + 2 zero padding per 4-word group). The engine stays
  bounded/deterministic in pool mode (CR9 = 0x3fc, spin 78 = window
  mode at m=3). Pool mode also lifts the window grant gating for free
  (GRANT_B = 0 → the living block self-heals without a release step;
  the window stays untouched — host reads boot-random garbage there).
  The pool beat format is NOT the window's noise-floor packing (values
  span 0x00130361–0x3ffe3b9d) — decoding the native layout + the WFDMA
  export path are the remaining FW-3 steps.

- **Reserved-encoding illegal instructions are BOOT-DEPENDENT on this
  core (fw31/fw34 vs fw36, 2026-12-29).** The deliberate test word
  0x00057583 (lw with reserved funct3=7 — illegal per spec on
  RV32IMAC) trapped with cause 2 in fw31 and fw34, but did NOT trap
  in fw36 (the call and the word verified present by disassembly;
  st[17]/st[66]/st[8]/[9]/mailbox all clean; the st[16] marker was
  written by the normal return) — the core decoded it leniently in
  that boot. Consequence: reserved-encoding traps are an UNRELIABLE
  test vehicle across boots; the handler mechanism itself stands
  proven from the trapping boots. fw37's candidate = 0xFFFFFFFF
  (all-ones), or accept intermittency. (Distinct from the fw30 nomem
  DCE hazard: there the call was deleted; here the call ran and the
  core chose not to fault.)
- **DMA rings sit in RESET at vendor-unload; MCU-side TX0 control is
  wm0-only (fw35 survey, 2026-12-29).** MCU_DMA0 exists on MT6639 at
  0x54000000 (host 0x002000 window): INFO = 0xBC001008 (8 TX / 16 RX
  rings, PDA present), INT_STA clean, HIF_RST released — but every
  ring reads BASE=0/CNT=0x200/CIDX=DIDX=0: the ring configuration
  belongs to the encrypted vendor firmware, so under wm0 nothing
  configures it and an export test must (re)configure the ring itself.
  Host WFDMA0 GLO_CFG mirrors the MCU side exactly (0x1010b870 — one
  engine, two windows). rawbar's write allowlist covers the HOST side
  (qid0/qid15 ring regs incl. the cpu_idx doorbell, INT, EXT_CTRL,
  PREFETCH, RST_DTX/DRX_PTR) but NOT the MCU-side 0x54 window — and
  the exp192 lesson still holds: per-ring dma_idx is DEVICE-owned (host
  writes never stick; re-arm via RST_DTX_PTR). Consequence: the
  WM->host export path hinges on wm0-side access to 0x54 (fw36 probe);
  if the WM core cannot reach it, TX0 publishing is impossible from
  both sides.

- **MCU_DMA0 TX publishes consume but never deliver on MT6639 — the
  vendor event path is patch-internal (fw37–fw50, 2026-12-29).** The
  fw35 bullet's consequence resolved in stages: wm0 reaches 0x54
  (fw36), TX6 publishing consumes cleanly (fw39-41, fw46-50) — but the
  delivery reaches NO host WFDMA0 RX ring (fw41 full scan, fw49
  cpu_idx poke, fw50 vendor-format descriptor refill: RX6 DIDX frozen
  at 7, slot memory untouched). The vendor ground truth sealed it:
  with the vendor stack live and delivering 171 events (RX6
  DIDX=0xab), MCU TX6 sits at CIDX=0 — the vendor's MCU→host path is
  the patch's internal forwarding (WM→patch→RX6, encrypted domain),
  NOT MCU_DMA0 TX. The MT7996 TX0→RX0 model does not transfer.
  Sub-quirks banked along the way:
  - **DDONE gates consumption**: a publish whose w1 arrives with
    bit31 set is skipped silently (TX_BUSY wedges, DIDX=0, INT_STA
    clean — the fw37/fw43-45 signature). The engine sets bit31 on
    completion; the patch's pre-baked 0xc0400000 descriptors are
    completed-never-cleared residue.
  - **RST_DTX_PTR resets DIDX, not CIDX**: a same-value CIDX write
    still fires when DIDX=0; re-publish after consumption works
    (1→1→1; one anomalous stall never reproduced).
  - **The netdev never reaches "ready" under wm0**: the probe loops
    on a 0x2002d timeout (~3.1 s cycles, patch reload each time);
    `ip link up` fails, so any driver-refill-dependent plan (RX ring
    arming via ifup) is impossible during fires.
  - **Host RX6 pointers keep vendor-era residue across fires**
    (CIDX=6/DIDX=7): the driver configures BASE/CNT but never
    refills; the live descriptor format is w0=buffer DMA addr,
    w1=0x06c00000, w2/w3=0 (vendor probe).
  - **wm0 spin timing at boot clock**: 1<<26 spins ≈ 10-20 s (the
    publish delay); 1<<27 ≈ 40-50 s overshoots fire read windows
    (fw48 caught wm0 mid-delay at T~34 s).
  - **Host RX6 MCU view** (0x7c024560-6c): live mirror of the host
    WFDMA0 RX6 registers, readable (and writable?) from the WM core —
    the only WM-side window onto host ring state.
  - rawbar's wr allowlist now covers the RX6 ring block
    (0x0d4560-0x0d456f, fw49) — cpu_idx pokes stick and are visible
    from the MCU view.

- **The deliberate-fault handler vehicle can DIE without recovering
  (fw54, 2026-12-30).** st[97] landed, st[16] did not: the
  deliberate_fault word trapped (the boot-dependent lenient decoding
  of fw36/37) and the handler left NO record (st[59..66]/st[17]/[18]
  clean) — a new failure mode distinct from the fw36 no-trap case;
  the mailbox was not read, so the diagnosis is incomplete. Fix: the
  fault vehicle + MSIE unmask were REMOVED from observer firmware
  (v56); the handler stays installed as a safety net. Lesson: any
  fire whose only purpose is observation must not contain
  boot-dependent trap vehicles.
- **The survey-then-dump method beats blind paging (fw55/56,
  2026-12-30).** One fire mapped 278 pages (4 KiB each) with a
  metrics word (nonzero | pointer-like counts) into the living block;
  the next fires dumped only the hits. The +0x80000 ULM2 alias
  (0x0228xxxx = 0x0220xxxx, 16/16) halves the effective ULM2 (512
  KiB) — survey once, trust the mirror.
- **The patch's runtime SRAM is DECRYPTED (fw57/58, 2026-12-30).**
  The "MCU patch ENCRYPTED, static RE closed" verdict applies to the
  FILE (entropy ~7.998); at runtime sec-0 sits decrypted at
  0x00900000 — wm0 dumps it and rom_disasm.py disassembles it (the
  Andes custom ops lbgp/lwgp/swgp/addigp/sbgp decode; auipc+jalr
  pairs = ROM API calls). The IRQ handlers' ctx pointers are debug
  log strings, and the handlers read hardware registers — the
  WM→patch handoff is register/IRQ-based, not a mailbox (provisional;
  call-graph RE pending).
- **The window-region dump channel is 100% reliable post-disarm
  (fw52–58).** 0x00414000–0x0041773f (host 0x094000–0x09773f, free
  when no capture runs): per-word readback-verified stores, mismatch
  counter = 0 in every fire — the fw0s "markers land without priming"
  precedent generalizes to 3080-word dumps.

- **Driver hooks must TOLERATE, never SKIP (fw59 regression,
  2026-12-30).** The unconditional set_eeprom skip broke the VENDOR
  flow (efuse never loads → SCAN_REQ 0x20016 timeouts → WiFi down,
  "connected (local only)" + NO-CARRIER). The tolerate pattern (call →
  warn → err=0) is correct both ways: vendor succeeds silently, wm0
  times out once (3 s) and proceeds. Recovery = .bak-fw58 .ko
  rollback + module reload + NM restart. Hook inventory + build
  recipe: kernel/mt7925e-wm0/README.md.
- **The wm0 probe now reaches phy+netdev registration (fw59b).**
  Every WM-responder command in the mac_reset path is tolerated
  (EFUSE_CTRL 0x2002d, SET_DBDC_PARMS 0x20028, SET_DOMAIN_INFO
  0x20015, BAND_CONFIG 0x20008). The remaining reload cycle:
  DEV_INFO_UPDATE 0x20001 from mt7925_mcu_add_bss_info (wait_resp,
  return ignored) → mt76 recovery → patch reload. ifup needs that
  wall down too.

- **Every MCU response timeout queues a full reset (fw60,
  2026-12-30).** `mt7925_mcu_parse_response` → `mt792x_reset` →
  reset_work → fw reload — the engine behind the fires' endless
  "timeout → Loading firmware patch" loops. The fw60 reset-SKIP list
  (7 tolerated cids) stabilizes the wm0 probe (phy + netdev, zero
  reload cycles). Corollary: the reload loop WAS the post-fire
  recovery (cycles re-read the .xz → vendor WM returned after
  unload); with it dead, fire restores MUST rmmod the driver chain
  before the restore modprobe (else wm0 keeps running — itx was left
  disconnected until the manual cycle).

- **ftrace function_graph + funcgraph-retval is the fastest driver
  locator (fw61c, 2026-12-30).** When a flow fails with -ETIMEDOUT but
  no logged command matches, wrap it in `function_graph` (filter
  `mt7925*`, retval on, 20 MB buffer): 49 trace lines pinned the
  failing call exactly (add_interface → mac_link_bss_add → -110), no
  rebuilds, no guesses. The Fedora kernel here has everything
  (function_graph, funcgraph-retval, 252 mt7925 filter functions).
- **ifup under wm0 reaches netdev UP (fw61d/e).** Production config:
  the 14-command parse_response skip list + the add_interface bss_add
  tolerance. ~21 s (five 3 s timeouts), zero reload cycles, NO-CARRIER
  (radio dead until a WM responder). The enumerated command surface =
  the FW-1 responder spec (kernel/mt7925e-wm0/README.md).

- **A frozen observer is not necessarily a bus hang (fw63/64,
  2026-12-30).** v61's 366-word monitor "froze at pass 0" — the real
  cause was a runtime array OOB (`prev` sized 26, MON 366; bare-metal
  panic = freeze, no trap record). The fw64 stamp build (st[93] pass /
  st[94] baseline idx / st[95] in-pass idx) both fixed the size and
  would have localized a hang precisely. Lesson: size arrays from the
  const table (`MON.len()`), and stamp progress in any long polling
  loop — a freeze's cause is otherwise ambiguous (hang vs panic vs
  slowdown).
- **The patch's command transport is not in monitorable memory
  (fw62–64).** Across a full probe+ifup command storm (11200 passes,
  366 words: CCIF peer blocks, ULM2 rings/payloads/descriptors,
  SW_DEF, SYSRAM/probe mailboxes, mip): the only change = the boot
  MSIP edge. The w1700k CCIF-mailbox model does NOT manifest on
  MT6639 under wm0 — candidates left: patch sec-1 (0xe0020000),
  CONN_INFRA DIC mailboxes/semaphores, TOP_MISC FW_STATE, or
  register-space mechanisms.

- **Host writes to SYSRAM do not stick (fw66, 2026-12-30 — exp27
  re-confirmed).** 60 rawbar `wr` writes to the probe mailbox
  (0x084020, wr-allowlisted) never reached MCU 0x00404020 — wm0's
  direct reads saw nothing. Any host→wm0 channel through SYSRAM is
  dead; the exporter went WM-autonomous instead (fw67: ST signaling,
  host polls only). The wr allowlist entry for 0x084020-0x08403f is
  legacy — writes there are accepted by the module but do not land.
- **The grant freeze shapes the exporter protocol (fw67).** Granted
  window banks freeze host reads AND drop wm0 stores; the ping-pong
  exporter therefore releases the grant before its ST writes, and the
  ~4 ms pass spin doubles as the host-read gap (frozen-skips = 0 in
  the validation run). Region k=3+ clobbers the living block (fw14
  rule) — k=0/1/2 only.

- **The ULM2 three-page footprint is boot-static (fw68, 2026-12-30).**
  Two wm0 fires after consecutive vendor boots (same image, so wm0's
  own writes cancel) dump 0x02200000 / 0x02210000 / 0x0226c000
  readback-verified: **0/3072 words differ**. No handshake or counter
  words live on those pages; the vendor's only live per-boot state is
  the SW_DEF block (242/256 words flip in the fw33/34 bit-flip
  family between boots; the mailbox and s8 blocks are bit-stable).

- **Patch sec-1 (0xe0020000, 224 KiB) is wm0-readable and boot-stable
  (fw68).** The 12-word probe (0xe0020000 / 0xe0028000 / 0xe0037ff0)
  read clean, no bus hang, identical across two fires; the words
  decode as compressed-instruction pairs — sec-1 is live code, not
  inert data. A hang in sec-1 would have cost only the probe (it runs
  after the dump, stamped st[96]=74→75).

- **The patch sec-0 constant scan found no transport — only
  IRQ/reset machinery (fw69, 2026-12-30).** 47104 words swept for 18
  lui transport constants + CSR words: 4 sec-0 hits, all decoded =
  HOST_INT_STA (0x7c024200) read + 0x89050100/200 bit0 arm (the arm
  side of the handlers' RMW-clear), the [0x8105010c]/[0x8901810c]
  mask-all mirror pair, a `csrwi mie,0` critical section, and a
  [0x89018108] bit5 set→clear strobe after ROM calls. The patch's
  gp-relative addressing (lwgp/swgp) hides most data references from
  a lui scan — the scan's silence is weak evidence, but the sec-1
  result sharpens it: **exactly one ULM2-base lui exists in either
  section, 0xe0030b3c (`lui 0x02200`)** — sec-1 code touching
  ULM2 0x02200xxx is the prime FW-1 command-path candidate.

- **The WM↔patch command transport is a SCIF UART in register space
  (fw70, 2026-12-30) — which is why fw62-65 saw nothing.** sec-1 =
  `sys_patch_common_scif_uart.c`, the SCIF UART feature module
  (strings: `Feature_Patch_init`, packet format
  `cmd/seq/crc/src/dst/msg`, TX/RX queues, `slp`/`cmd_wake` power
  commands, retry/timeout logic, an RX callback). Hardware:
  0x7c08f02c irqmsk / 0x7c08f054 TX FIFO portal / 0x7c08f05c status /
  0x7c08e010 MCR / 0x7c05b150 ctl_state / 0x70013014 bit9 "otherOn"
  (peer power). Memory monitors cannot see a serial FIFO link —
  fw62-65's negative verdicts stand, now explained. FW-1 = wm0
  speaking SCIF packets; fw23's boot-time MSIP = the signal half.

- **Keeping the hook driver installed kills 6 GHz while the vendor WM
  runs (fw72, 2026-12-30).** `mt7925_run_firmware` used to synthesize
  NIC_CAPA (2.4+5 GHz) + skip CLC/fw-log unconditionally — even under
  vendor firmware: `iw phy` had only Band 1/2 (no 6 GHz), and the MAC
  fell back to a random address. Fix (installed + verified): branch on
  the loaded RAM trailer via `wiphy->fw_version` — prefix `___wm` (open
  wm0 stub) takes the synthesized path; vendor (`____000000`) takes the
  stock NIC_CAPA → CLC → fw_log path. See
  `kernel/mt7925e-wm0/README.md` §fw72. After reload: Band 4 = 50 6 GHz
  channels (US 12 dBm no-IR), link reconnected.

## Limitations (as shipped)

- Demo grade **mechanics**: the capture→rawbar→UDP→SoapySDR→spectrum
  pipeline works end-to-end and the capture machine (strobe, CR9,
  regions, disarm, host read) is verified for every DFE mode/tap/rate
  probed. **Content**: on MT6639 the ICAP tap currently emits per-tap DC
  idle markers, not live RF IQ (roadmap items 1/3/5 blocked on the
  WM-gated tap feed); the spectrum view therefore shows the marker
  floor. Capture rate is entry-flow driven (see the K_GATE note above).
- No TX, no tuning API, no gain/window control, single client on UDP
  port 52000, one card/lab machine tested.
- The WiFi stack runs at reduced reliability ("local only") while the
  hook is active; restore = `diskless_load.sh unload` + `modprobe` the
  vendor image (vendor `.xz` hashes verified unchanged).
