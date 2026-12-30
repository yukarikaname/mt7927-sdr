# Open firmware (wm0) — MT6639 WM replacement

Goal: replace the vendor WM (encrypted `WIFI_RAM_CODE_MT6639_2_1.bin`
region 0 at `0x0091c000`) with open code, so the DFE/ICAP tap feed,
the pool and the DMA export are ours to program. This is the unblock
path for every RF-capability gap (roadmap items 1/2/4/5; see the
reference-comparison table in `docs/roadmap.md`).

## Why this is reachable

- The host load sequence (protocol.md §4) is driven by the **patch**
  (section 0, PLAIN) — it stays vendor. The driver streams RAM regions
  per the region table, then `FW_START_REQ` with OVERRIDE jumps to
  `0x0091c000`. Replacing that one region's payload replaces the WM
  entry without touching the download path.
- The RAM image file format is fully decoded (`proto::image`, verified
  against the vendor MT6639/MT7925 binaries): region data || opaque
  marker || 40-byte region table || 36-byte trailer. The driver reads
  only the trailer + table; a PLAIN region (feature bit 0 clear) makes
  `gen_dl_mode` emit NEED_RSP without encryption — the on-chip loader
  stores the payload as-is.
- The MT6639 RAM image has **no NON_DL/CLC region** (unlike MT7925),
  so there is no CLC scan to satisfy.
- The pump already proves the MCU can program the whole ICAP/DFE
  register set from injected code — the priming sequence just has to
  move from "poke knobs beside the WM" to "own the bring-up".

## Layout

| Piece | Role |
|:--|:--|
| `proto/` | host-side core (std, `cargo test`): RAM-image parse/build, command-id + framing codec, dl-mode derivation |
| `wm0/` | the responder firmware itself (no_std, riscv32imac, linked at `0x0091c000`) |

## Milestones

- **FW-0a (done, host-side):** image format decoded + `proto` crate with
  golden-vector tests against the vendor MT6639 region table; wm0
  skeleton builds (bss zero, readiness bits `0x7c0600f0[1:0] = 3`,
  heartbeat word at MCU `0x00415000` / host `0x095000` tail).
- **FW-0b (done, hardware-verified 2026-12-27):** image tooling
  (`tools/build_fw_image.py`: ELF → region-0 payload + 16-byte PDA
  trailer + vendor-identical marker; regions 1-5 NON_DL len=0) +
  `diskless_load.sh ram` mode. Two fires:
  - attempt 1 (no PDA word): driver loaded the image (trailer strings
    printed, FW_START acked) but the region never executed — N9_RDY
    timeout. The loader silently rejects PDA-failing regions.
  - attempt 2 (PDA fixed): **wm0 RUNS** — heartbeat word at host
    `0x095000` ticks `0x06 → 0x0e → 0x15` (rawbar window reads), and
    the driver's N9_RDY poll passes (the attempt-1 timeout message is
    gone). Open code on the WM core, proven on silicon.
  - remaining gap: the driver's post-load sequence (`mt7925_run_firmware`:
    CHIP_CONFIG NIC_CAPA query, CLC, fw-log) gets no answer from wm0 →
    3 s MCU timeout → reset loop → no wiphy. That is FW-1.
- **FW-1 (next) — mechanism FOUND (w1700k upstream docs, fetched
  2026-12-27 from the main branch of github.com/h0m3us3r/w1700k-sdr:
  fw_format.h, rom_patch.h, mcu_cmd.h, mcu_irq.h, mac.h — kept as
  LOCAL analysis input in the gitignored `research/w1700k-ref/`, not
  redistributed here because the upstream repo's license is
  NOASSERTION; re-fetch from that URL after cloning).** The MT7996
  (same generation) FW_START protocol:

  - The ROM handler (`fwDownloadWifiStart`, retail MT7996 0x00838c7a)
    records the RAM type bit `(option >> 2) & 3` (0=WM, 1=WA, 2=DSP)
    in a downloaded mask (MT7996: u16 @ 0x0222b53e) and compares it
    with a required mask (0x0222b540, ORed with 7 by ROM 0x00839446).
  - **Every FW_START but the completing one is answered at once.** On
    the completing one the ROM keeps its sequence (u8 @ 0x0222b588),
    goes to FW_STATE 2, starts the cores — and **the started firmware
    sends the reply**: the ROM download-event routine (MT7996:
    0x0083891c, called with `(seq, status)`).
  - MT7927/MT6639 has ONE RAM type (WM) → our FW_START **is** the
    completing one → the ROM never acks it → **wm0 must call the
    MT6639 download-event routine with the pending (seq, status)** —
    that is the missing FW_START ack (fw0/fw0c/fw0d/fw0e all
    consistent: vendor WM acks because it calls the routine; wm0 does
    not; the no-PDA attempt acked instantly because a rejected region
    never completes the mask).
  - The WM entry address is kept by the ROM at MT7996 0x0222b4fc;
    the mask/seq words live in ULM2 SYSRAM (0x022xxxxx — MT6639's
    ULM2 too: RAM region 1 loads at 0x02212800).
  - Post-load host commands: the running firmware answers them
    (MT7996 mcu_cmd.h: "running firmware answers on RX1"; mac.h: the
    vendor WM's main-task loop processes WSYS/CHIP_CONFIG/EFUSE and
    reports its own PLE/PSE/PP resources for NIC_CAPA). Command
    delivery to the WM core goes through the interrupt machinery
    (mcu_irq.h: WM CIRQ @ 0x89010000 with software-IRQ triggers,
    firmware IRQ descriptor table in ULM2, CCIF inter-processor
    mailboxes, 48 channels).

- **fw0f (2026-12-27): the driver-patch fallback WORKS and pins the
  wall exactly.** Patched `mt76-connac-lib.ko`
  (`mt76_connac_mcu_start_firmware` → `wait_resp=false`, the
  mt7922-sdr pattern; distro backup in `distro-kbackup/`, installed
  persistently under the distro's hyphenated name + `depmod -a`) +
  wm0 image:
  - the FW_START timeout is GONE (fire-and-forget) — the driver walks
    past `load_ram`;
  - **the N9_RDY poll PASSES** — wm0's direct `0x7c0600f0 |= 3` store
    lands from the WM core (no "Timeout for initializing firmware");
  - the new wall is `Message 0002000e (seq N) timeout` —
    `MCU_UNI_CMD(CHIP_CONFIG)` = the NIC_CAPA query, the first
    runtime command, which the vendor WM answers with its own
    PLE/PSE/PP resources (mac.h). wm0 is silent → reset loop.
  - **Reload gotcha (two failed attempts)**: `rmmod mt7925e` — and
    even `modprobe -r mt7925e` — leave `mt792x_lib` holding
    `mt76_connac_lib` in memory; `modprobe` then REUSES the loaded
    distro module. Remove the full chain explicitly
    (`mt7925e mt7925_common mt792x_lib mt76_connac_lib mt76`) before
    reloading, or the patched module never loads.

  So the entire firmware-load sequence now completes under open
  firmware; the only remaining gate is **wm0 answering runtime
  commands** (NIC_CAPA first). Three strategies, in investigation
  order:
  - **C (cheap, do first):** find the WM command-delivery mechanism —
    SYSRAM diff during the 3 s NIC_CAPA wait (the unconsumed command
    frame sits somewhere host-visible) or RE of the patch's dispatch
    for the WM forward. If delivery is a SYSRAM mailbox the WM reads,
    wm0 v4 = mailbox poll + rxd reply on the RX6 ring.
  - **A:** wm0 implements the full command loop (needs C's answer +
    the MT6639 event-routine for the stock-driver FW_START path).
  - **B:** patch the driver further (tolerate/synthesize the
    post-load commands host-side) — the SDR goal does NOT need working
    WiFi under wm0, only a stable non-resetting driver + the win node;
    a wiphy with synthesized/minimal capabilities may be enough.

- **fw0g/fw0i/fw0j (2026-12-27): the command is NOT in the rings —
  strategy B chosen.** Empirical chain:
  - fw0g: byte-level search of the host-visible SYSRAM window
    (BAR 0x80000-0x9ffff, snapshots mid-wait ×2 cycles) for the
    NIC_CAPA frame (`0e 00 00 a0` header, `03 00 04 00` body): **zero
    hits**. RDY register read directly via the BAR 0x0e00f0 CONN_INFRA
    alias = **0x3** (wm0's write lands — fw0f's inference, now proven).
    Note: NIC_POWER_CTRL at the top of each load cycle re-inits the
    whole SYSRAM window (baseline-vs-mid diffs are ~97% power-cycle
    noise, not command activity).
  - fw0g (regs): MCU_DMA0 (BAR 0x02000 = MCU 0x54000000) RX ring
    registers show only RX2/RX3 programmed: descriptor bases
    **0x0226ca00 / 0x0226cc80** (ULM2 — outside the host allowlist),
    count 0x28, idx 0x27.
  - fw0i: wm0 v3 dumps 0x0226c800-0x0226d800 into the capture window
    every heartbeat: descriptors point at payload slots 0x0226b8xx /
    0x02269xxx, **static across the whole NIC_CAPA wait**.
  - fw0j: wm0 v4 dumps the full ring area (0x02269f00-0x0226d7ff,
    3584 words) + the ring registers (0x54000500, 16 words): **ring
    idx frozen at 0x27 across all three mid-wait dumps, no NIC_CAPA
    signature in payloads or descriptors**. The command never touches
    these rings — delivery to the WM is not via the MCU_DMA0 RX
    rings (FIFO/SW-int/CCIF-register path, or patch-internal state).
  - RE check: the patch dispatch's tail target ROM 0x8135de is a
    power/ownership state machine (0x7c098000 regs + ecall), not the
    command dispatcher.
  → **Strategy B** (driver tolerates/synthesizes the post-load
  commands) is the bounded path to a stable platform under wm0;
  the delivery-mechanism RE stays open for strategy A.

- **fw0k–fw0s (2026-12-27/28): STRATEGY B LANDED — the platform runs
  fully under open firmware.** The wall map, one fire per wall:

  | fire | driver change | result |
  |:--|:--|:--|
  | fw0k | skip NIC_CAPA query | next wall: `0x0013002d` = the EEPROM read inside `mt7925_load_clc` |
  | fw0l | skip CLC load | next wall: `0x0002002d` = `mt7925_mcu_set_eeprom` (EFUSE_CTRL buffer-mode write); "Invalid MAC address" random fallback seen |
  | fw0m | skip set_eeprom | probe reaches `wiphy_register` → WARN (core.c:1155) → "register device failed": the skipped NIC_CAPA left `cap.has_2ghz/has_5ghz = 0` → no bands → registration rejected |
  | fw0n | **synthesize** NIC_CAPA (dual-band 2.4+5 GHz, 2 chains, chip_cap 0 = no MLO/EML) | **wiphy registers, win node alive, probe completes in ONE cycle** (no reset loop; DBDC `0x28` + DOMAIN `0x15` timeouts tolerated) |
  | fw0o/p | — | data path: iqd burst → **16 UDP datagrams at the client** (the EINVAL was a missing `--bind 0.0.0.0`; window contents zero — see fw0q) |
  | fw0q/r | wm0 v5/v6 staged markers + trap handler | **wm0 boots and runs** — but traps on a MACHINE SOFTWARE INTERRUPT (mcause `0x80000003`, epc = spin loop): the MCU/patch signals the WM core this way — **the host-command delivery path** (FW-1 territory). Also fixed: undeclared ROM-call clobbers (the ROM setter uses a4/a5 — a marker store misrouted) and marker placement (BAR 0x98000 reads zero — unmapped; verified-mapped range is BAR 0x94000–0x97840) |
  | fw0s | wm0 v7: `csrw mie, zero` at entry + full caller-saved clobbers + generation marker | **ALL markers M1–M6 + generation, zero traps, full loop completes, RDY=3, 16 datagrams, stable** — wm0 alive and looping forever |

  Discoveries banked for FW-1/FW-2:
  - **BAR↔MCU mapping**: BAR = MCU − 0x380000 (0x80000↔0x00400000,
    0x90000↔0x00410000). Verified-mapped for the dump area:
    BAR 0x94000–0x97840; **BAR ≥ 0x98000 reads zero (unmapped or not
    RAM)** — debug scratch must stay inside the verified range.
  - **The load-cycle power reset does NOT clear the whole SYSRAM
    window** (stale dump residue persisted across fires) — corrects
    the fw0g interpretation; marker/dump areas need generation stamps.
  - **MCU→WM signaling = machine software interrupt** (MSIP): the
    vendor WM's command path almost certainly services it (w1700k
    mcu_irq.h: software IRQs + CCIF mailboxes, 48 channels). wm0 v7
    masks interrupts (stable but deaf); FW-1 = unmask + service.
  - Driver-side patch chain (itx build tree, installed): connac-lib
    FW_START `wait_resp=false`; mt7925-common `run_firmware` skips
    NIC_CAPA/CLC/fw_log + synthesizes caps; `__mt7925_init_hardware`
    skips set_eeprom. Vendor-flow compatible (fire-and-forget + the
    N9_RDY poll still gates correctness).

- **fw0t–fw0v (2026-12-28): FW-2a — the first captures under OPEN
  firmware.** The pump-era capture sequence (tools/pump_ops.py, exp252-268
  proven) transcribed 1:1 into wm0 as native RISC-V, run WITHOUT the
  vendor WM. Four fires, one lesson each:

  | fire | image | result |
  |:--|:--|:--|
  | fw0t (v8) | ac613f2d | **failed to boot**: RDY=1, 5 reset cycles, markers = random SYSRAM. Cause: v8 defined priming/sub_capture above `_start`; the compiler emitted them first and `_start` landed at 0x91c062 — the FW_START override jump (0x91c000) executed sub_capture with garbage args. Fix: `#[link_section = ".text.entry"]` on `_start` (wm0.ld already orders `*(.text.entry)` first; pump-fw always did this via global_asm). |
  | fw0t-rerun (v8 fixed) | f9713db7 | **wm0 boots; the captures LAND** — both window regions filled with 256 constant I/Q pairs (I≠Q, per-boot DC level; pump-era constant was 0x22042204). But the marker block + HB page were clobbered by ANOTHER constant-pair pattern, and wm0 never reached its heartbeat loop (no self-heal visible). |
  | fw0u (v9) | b7964941 | full window map: **the WHOLE 16 KiB window (0x094000–0x097840) is constant I/Q pairs**, region-dependent DC levels, static over 3 s. v9's in-window self-healing markers never appeared → wm0 died between the captures and the loop; its trap record was clobbered like everything else. Prime suspect: the 0x820e3000 MAC-clock store (untested address). |
  | fw0v (v10) | e458445a | markers/trap/stamps moved to the v110 responder mailbox (MCU 0x004083c0, OUTSIDE the window) + step trace + early disarm + BN_CLK full write + MAC-clock write DROPPED. Result: **wm0 v10 ALIVE** (step=0x0B=loop, HB ticking 0x55→0x6a over 3 s, zero traps — v9's death was the 0x820e3000 store, by elimination), **disarm works** (CR0=IDLE, CR9 frozen, window static), capture behavior characterized (below). |

  **The capture engine model (fw0t–fw0v):**
  - TRIGGER starts a CONTINUOUS IQ stream into the window — the busy
    (CAPTURE) bit clears early and racy (observed at CR9 = 11 words), and
    an undisarmed engine runs past ADDR0_END and fills the whole window
    (v8/v9). The pump-era bounded captures were bounded by the VENDOR WM's
    PHY state, not by the op sequence — the BN_CLK full write (0x02003840,
    mt7922 gates + capture bit) did NOT restore boundedness.
  - **CR0 = IDLE (EN=0) disarms**: CR9 freezes, the window goes static.
    So the capture primitive under wm0 = trigger → wait → disarm → host
    reads the frozen window (a frozen-snapshot capture works today;
    trigger-without-disarm + host polling is a crude live stream — FW-3
    territory: pool route 0x070000-0x07ffff = MCU 0xe0400000 "64 KiB
    ICAP0 pool buffer", banked from the rawbar allowlist).
  - The tap is STILL a DC idle constant under wm0 (different value from
    the vendor-WM era — the analog state differs with no vendor WM, but
    no time-varying signal either). The MT7922 receive-only MAC-clock op
    (0x820e3000 |= 0x100) is UNREACHABLE from the WM core (store traps —
    see quirks). Live RF at the tap remains the wall → FW-2c: the A-die
    SPI bridge (mt7922-sdr: 0x7c004000, host-side band/tune/rate/gain) —
    whether it exists on MT6639 and how the WM core (or host) reaches it
    is the next RE question.

  **Diagnostics that paid (keep for FW-1+):** the mailbox trap record +
  step trace localized v9's death by elimination in ONE fire; the mailbox
  dead slots are PAIR-ALIASED (see quirks) — stride-8 or a different
  scratch for distinct stamps.

- **fw2c probes (2026-12-28): the host-side register map, closed out.**
  Three read-only probes (no fires) against the restored vendor state,
  using the driver's own `default_fixed_map` (mt7925/pci.c) as the
  authority:

  | probe | question | result |
  |:--|:--|:--|
  | probe_fw2c | does the mt7922-sdr A-die SPI bridge (dev `0x7c004000` = host `0x0f4000`) exist? | **NO** — status/die-ID/crystal all zero (radio idle) |
  | probe_bridge_passive | ...or is the A-die just power-gated at idle? | **NO** — dead zero under radio load + ping traffic, 8 samples |
  | probe_l2 / l2b | can the host reach `0x83xxxxxx` DFE via the HIF L2 remap dance? | **NO** — L1 ctrl writes do not stick (readback 0), the `0x130000` window is fixed-function (identical pattern for every target) |

  **The win:** ICAP is directly host-readable through the fixed map —
  CR0 at host `0x0b3090` reads `0x400`, the documented reset value. The
  whole `0x80020000` page (WF_TOP_MISC_OFF) is host-visible; the capture
  engine's control registers no longer need MCU mediation.

  **The closure:** `0x83xxxxxx` DFE/PHY + `0x88xxxxxx` route space are
  host-blind by every known path (not fixed-mapped; regidx/regval reads
  0 for `0x8308xxxx+`; HIF L2 dead; WM-context reads 0 while WM writes
  work). **wm0-owned priming is not a design choice — it is the only
  path**, and fw0t–fw0v prove it works. Live RF at the tap stays blocked
  on the analog side: with no bridge and no host-visible RF registers,
  tune/gain/feed live only inside the vendor WM's encrypted code (or an
  as-yet-unfound aperture). ROM API-table RE (the `0x825368` family) is
  the remaining lead for an on-chip RF service.

  rawbar grew accordingly (kernel/mt7927-rawbar): fixed-map windows
  `0x0b/0x0c/0x0f` + CR_REMAP `0x000000` (read), the bridge range
  `0x0f4000-0x0f405f` (narrow write) and the HIF dance registers
  `0x155024/0x0120/0x130000` (R/W) — all documented in the module header
  and docs/hardware.md.

- **fw0w (2026-12-28): wm0 v11 diagnostics validated — and two
  surprises.** The stride-8 mailbox layout works exactly as designed:
  step=`0x0B` (heartbeat loop reached), zero traps, disarm readback
  `0x400` (IDLE), magic fresh, and **CR8 = 0** clean at last (the
  band/AFE selection wm0 inherits — matching the documented vendor
  value 0x0). Two findings:

  1. **The status page (0x00415000) DROPS wm0-context stores.** wm0 was
     provably alive (mailbox step=0x0B, static over 3 s) and rewrote the
     living block every ~140 ms pass, yet the host read stale stream
     residue at 0x095000 on both reads. exp255's "status page accepts
     stores" was pump/vendor-WM context; under wm0 the page gating
     differs from 0x00417740 (fw0s-proven: v7's markers landed clean
     there). **v12 moves the living block back to 0x417740**
     (fw0s-compatible layout: M1-M6 words 0-5, gen w6, HB w7, local
     trap copies w8/9, per-pass CR9/CR0 w10/11, magic w12).
  2. **The capture engine is NON-DETERMINISTIC across boots.** fw0v
     (v10): busy cleared at CR9=11, engine then free-ran to ADDR0_END
     (CR9=1024). fw0w (v11, same code path): busy NEVER cleared (poll
     timeout), CR9 stayed 0 — the engine stuck without writing a beat,
     and the window held frozen residue from an earlier boot (the power
     reset does not clear SYSRAM). The BN_CLK full write did not make
     it deterministic either way. Any capture-based work (FW-3 pool
     ring, live-IQ hunts) must treat a single fire's window content as
     unreliable without a generation stamp + CR9 sanity check.

- **fw0x/fw0y (2026-12-28): the route grant gates ALL window stores —
  and the fix.** fw0x (v12, living block moved back to the fw0s-proven
  0x417740) STILL read stale stream residue at 0x097740 despite wm0
  being provably alive (mailbox step=0x0B). v7's markers landed at the
  same address because v7 never primed the route. Conclusion: **while
  `ROUTE_GRANT_B` is held ("ICAP0 owns the window"), MCU stores to the
  whole 16 KiB window drop — only the ICAP engine writes** (that is
  exactly how captures land). fw0w's status-page failure was the same
  mechanism, not a page quirk.

  **v13 (fw0y-verified): release the grant (ROUTE_GRANT_B = 0) after
  the disarm.** The window returns to normal SYSRAM: the living block
  lands clean at 0x417740 (M1–M6, gen 0x2000000D, magic), **HB ticks
  (0x55→0x6a over 3 s ≈ 21 passes — wm0 definitively alive)**, zero
  traps, CR0=IDLE, and win-node reads keep working (grant-free =
  fw0s-era behavior). The v13 diagnostic stack is now complete and
  fire-proven: stride-8 mailbox one-shots + self-healing living block +
  liveness heartbeat. fw0y also banked the engine's third consecutive
  stall (CR9a=0 + poll timeout; window = random boot garbage) — 3
  stalls vs 1 free-run across fw0v–fw0y.

- **fw0z (2026-12-28): the BN_CLK knob battery is exhausted under wm0;
  the engine needs the vendor WM's PHY init, not a register value.**
  v14 tested the MT7996-WM-value hypothesis (BN_CLK0/1 = 0x01b63840 =
  the w1700k reference's 0x01b60000 + gates + capture bit, replacing the
  mt7922-style 0x02003840): the engine stalled for the fourth
  consecutive fire (busy never cleared, CR9=0, window = random boot
  garbage). Tally under wm0: **4 stalls, 1 free-run (fw0v), 0 clean
  bounded captures** — the pump-era bounded captures all ran with the
  vendor WM alive. The same fire re-validated the v13/v14 diagnostic
  stack (living block clean, gen 0x2000000E, HB ticking, grant release
  working). Remaining leads for the analog wall, in order: ROM API-table
  RE (0x825368 family — on-chip RF/clock services wm0 could call),
  interrupt-context observation (FW-1), or accepting the free-run mode
  (1/5 odds) for snapshot captures with CR9 sanity checks.

- **ROM API-table scan (2026-12-28, tools/rom_api_scan.py): the map of
  on-chip services.** The MT6639 ROM's API table is a run of 997
  pointer entries at 0x824fb8..0x825f48 (mirrored at +0x80000; the
  FW_STATE setter/getter sit at 0x825368/0x82536c). A LUI scan of each
  target's first 256 words flags **107 entries referencing the
  functional spaces wm0 needs**:

  | cluster | entries | target range | space | relevance |
  |:--|:--|:--|:--|:--|
  | BN_CLK0 | ~30 | 0x8423xx–0x843xxx | 0x83080 gates | clock-gating services — engine-determinism lead |
  | MACCLK | ~30 | 0x829eae–0x82a076 (uniform 0x38 spacing) | 0x820e3 | the page that TRAPS wm0 stores (fw0v) — ROM accesses it somehow; may reveal the safe pattern |
  | CSD | ~10 | 0x8433xx–0x843exx | 0x83000+ | gain blocks (mt7922-sdr's gain registers) |
  | FLT0 | ~6 | 0x8434xx | 0x83081 | digital filter class (rate registers) |
  | ICAP | 15 | 0x8329a4–0x832a78 | 0x80023 | 13 consecutive **return-0 stubs** (0x832a24–0x832a56 — disabled placeholders) + real dispatchers at 0x8329a4/0x832a58/0x832a78 |
  | CONN6 | 2 | 0x837d1c/0x837d32 | 0x7c060 | FW_STATE setter/getter (known, in use) |

  Service style: GP-relative bases (`addigp`) + helper `jalr` chains +
  EXEC.IT codense — full per-service RE is slow; the map is the
  deliverable. Next lead when the analog wall / engine determinism is
  attacked: deep-RE the BN_CLK and CSD clusters (resolve the GP table +
  EXEC.IT imm scrambling), and disassemble one MACCLK entry to learn
  the 0x820e3 access pattern.

- **fw10–fw12 (2026-12-28/29): THE TAP FEED OPENED — bounded
  deterministic captures with real analog data, under open firmware.**
  ROM RE first (tools/rom_api_scan.py map → LUI-site localization):
  the ROM's MACCLK cluster (66 sites, 0x82a0c0+) does **direct lw/sw
  RMW on 0x820e3xxx registers** — the page is normally addressable, and
  the old "0x820e3000 store traps" conclusion (fw0v, inferred from v9's
  death) was an INFERENCE invalidated by the grant-gating discovery
  (fw0x/fw0y: v9's markers were dropped, v9 was never proven dead). The
  BN_CLK sites (0x84278a/0x8427a8) showed the ROM RMWs BN_CLK0/1 as
  "keep [31:24], set bit10" — the mt7922-style low gates (0x3840) are
  not part of the MT6639 pattern.

  | fire | change | result |
  |:--|:--|:--|
  | fw10 (v15) | BN_CLK back to bit25-only + guarded MAC-clock probe AFTER disarm | **st[13] = 0x100 — the store succeeded and the readback returned exactly what was written**: 0x820e3000 is wm0-writable AND readable. Engine still stalled (CR9=0, stall #5) — the low-bit hypothesis died too (bit25-only stalls as well). |
  | fw11 (v16) | MAC-clock op MOVED INTO priming (mt7922-sdr's position: after CAPTRIG arm, before TRIGGER) | **FIRST BOUNDED DETERMINISTIC CAPTURE**: poll cleared, **CR9a = CR9b = 0x3fc = 1020** (stops at ADDR0_END, zero movement in the delay — no free-run), and the window head showed **per-beat VARYING words** — the first time-varying tap data ever under wm0 (all prior fires: constant DC pairs). |
  | fw12 | v16 re-fire + full 512-word window dump | **Reproduced**: CR9=0x3fc again (deterministic ×2), MAC clock persisted (st[13]=0x100), **uniq=440/512** (DC-idle would be ~2). Structure: both 16-bit halves vary around a common DC center (~0x3fd0), std ≈ 11 counts (0.02% FS), **lag-1 autocorrelation +0.65/+0.58 decaying to ~0 by lag 3–4, I/Q cross-correlation −0.015** = independent-channel band-limited noise = **the ADC noise floor of an untuned front end**. |

- **fw13 (2026-12-29): CSD gain writes REACH the capture path — but
  the mt7922 template needs MT6639 encoding refinement.** v17 added
  mt7922-sdr's manual-gain sequence (both chains, +0x108 digital max,
  +0x150 force-D, +0xd0 clear, +0xc4 force-LNA/LPF last) to priming.
  Result: the capture data CHANGED (proof the writes land and the CSD
  space is live for wm0) — but as **channel-specific intermittent
  dropouts** (hi: 42/512 beats near-zero, lo: 20/512, scattered; the
  rest = the same pegged noise floor, core std 11.5→20.0), not clean
  amplification. The mt7922 offsets (0xc4/0x108/0x150/0xd0) likely
  differ on MT6639 — the ROM's CSD field-insert service sits at
  **0x830001ac** (a different offset), and w1700k's MT7996 CSD map is
  the closest reference. Next for gain: RE the MT6639 CSD layout, then
  test offsets ONE at a time (isolate the dropout cause from the gain
  effect).

  **What this means:** the roadmap's "the tap feed opens only inside
  the WM's own (encrypted) capture path" is FALSIFIED — the missing
  ingredient was mt7922-sdr's receive-only MAC-clock op (0x820e3000 |=
  0x100) inside priming, which the pump-era knob battery never tested
  (0x820e3000 was not on its list) and the false trap conclusion kept
  out of reach. The pump-era bounded-capture end value (CR9 = 0x3fc,
  exp260) is exactly reproduced. What is NOT yet there: signal. The
  noise-floor-level data is expected — no tuning (no bridge on MT6639;
  the synth state is default), no gain control applied, input at
  default state. Capabilities now within reach: **gain** (CSD blocks
  0x83000000+chain<<16 — the ROM field-insert service at 0x830001ac
  confirms the space; WM-context writes work), **rate sweeps** (the
  bounded engine makes RATE0-m timing meaningful again), **tuning**
  (the hard one — no bridge; candidates: association-driven channels
  via FW-1, or synth-register RE).

- **fw14–fw19 (2026-12-29): the CSD gain investigation — six fires,
  robust invariants, control still UNRESOLVED.** The mt7922-sdr gain
  template (+0xc4 RXGAIN force, +0x108 RFDGC, +0x150 RXGAIN_D, +0xd0
  CAGC) on MT6639, with the 3-region layout (k≤2 keeps the marker page
  safe; k=3 would land on it — the pump-era "status capture-clobbered"
  mechanism):

  | fire | k=1 (first gain write) | k=2 (0→force sequence) | notes |
  |:--|:--|:--|:--|
  | fw14 | +0x108 MAX → **BLANK** (512/512) | +0x108=0 → clean (uniq 427) | RFDGC "units not decoded"; 31 = blank |
  | fw15 | +0xc4 AB(0,0) → **BLANK** | AB(4,9) → uniq 506 wide, 136/102 dropouts | LPF=9 widens |
  | fw16 | AB(1,2) → **BLANK** | AB(2,4) → uniq 84 coarse, 0 dropouts | |
  | fw17 | AB(2,4) + 2^20 settle → **BLANK** | AB(4,9) → uniq 88 coarse | settling theory DEAD |
  | fw18 | chain-0-only AB(2,4) → **BLANK** | chain-0-only → uniq 84 coarse | chain-1 theory DEAD; k=0 baseline anomalous (191/203 dropouts) |
  | fw19 | priming-time AB(2,4) chain-0, single capture → uniq 484, 10/2 dropouts | — | ≈ clean baseline |

  **Invariants (robust across all six):** (1) the FIRST mid-stream CSD
  write after baseline BLANKS the next capture (all-zero) at ANY value,
  chain, and settling (8k or 2^20 spins) — mechanism unknown; (2) the
  SECOND write sequence (0→force) yields coarse quantized data (uniq
  84–88, zero dropouts) or wide+dropouty (LPF=9); (3) priming-time
  force ≈ baseline (fw19 uniq 484 vs 440–444; fw13's 4-offset combo
  added 42/20 dropouts); (4) clean baselines are clean (0/512 dropouts
  in five fires — fw18's 191/203 was a boot anomaly: that capture was
  full-range wide, std 7797 vs the normal ~11–31, boot-specific).

  **The uniq-84 "coarse" state IS gain attenuation (post-hoc analysis):**
  the k=2 second-sequence captures carry **std 2.1–2.2 vs baseline
  11.5–31.7 (≈10× smaller) at an UNCHANGED mean (mu 16332–16352 vs
  16343–16345)** — the noise-floor AC amplitude shrinks 10× while the
  DC pedestal stays. Three independent boots reproduce it (fw16/17/18
  k=2). So **+0xc4 force in second-sequence position = real amplitude
  control (attenuation side)**; the blank invariant has a workaround
  (dummy write first). Amplification (the other side) is unproven, and
  the position dependence (priming-time force ≈ no effect) is
  unexplained. Remaining leads: the w1700k AGC-table port (+0xdc, WR
  bit31 + IDX[21:16] + VAL[15:0], vendor 2.4 GHz values 0x022197d4
  stride 8, 50 entries — the vendor's actual gain mechanism is
  AGC-table-driven), a re-prime hypothesis for the mid-stream blank
  (CAPTRIG re-arm after the CSD write?), and the amplification side
  (LNA up + LPF down combos, AGC table).

- **fw20 (2026-12-29): the RATE0 rate law is 8:4:2:1 — and the
  "CSD blanking" was ODD-REGION blanking all along.** v24 ran four
  bounded captures (regions k=0..3) at RATE0 m=3,2,1,0 with
  poll-spin-count timing (the bounded engine makes the poll duration a
  real capture-duration measure):

  | m | rate (ref law) | poll spins | ratio |
  |:--|:--|:--|:--|
  | 3 | 40 MSps | 78 | 8 |
  | 2 | 80 MSps | 38 | 4 |
  | 1 | 160 MSps | 20 | 2 |
  | 0 | 320 MSps | 10 | 1 |

  **78:38:20:10 ≈ 8:4:2:1 — the MT7996 four-level law reproduces
  exactly**; the pump-era exp266/267 "two-level split ({m3,m2}~34 vs
  {m1,m0}~6)" was an OP_PCOUNT coarse-count artifact. The client's
  40-MSps-at-m=3 declaration is now ratio-backed (absolute calibration
  still needs an on-chip clock — none reachable).

  **The odd-region blanking invariant (reframes fw14–fw19):** k=1 and
  k=3 captures (window 0x415000 / 0x417000) came back ALL-ZERO — and
  fw20 had NO CSD writes, so the blank is region-position-dependent,
  not CSD-dependent. Re-reading fw14–18: their k=1 "first CSD write
  blanks" was an ODD-REGION capture that happened to follow a CSD
  write — the CSD was coincidental. Even regions (k=0, k=2) carry data
  in every fire (fw12/14–20). So multi-region work must use EVEN
  regions only until the odd-region mechanism (route mapping? engine
  addressing?) is found. fw20's k=2 (m=1) data is coarse (uniq 120 vs
  k=0/m=3's 445) — rate-dependent coarseness, secondary. The k=3
  dump's 16 nonzero words = the self-healed living block at 0x097740
  (expected: the k=3 capture range covers the marker page; the loop
  restored it — fw0y's mechanism working under 4-region load).

  **cap_route.h cross-check (w1700k MT7996 route block, same IP family
  as MT6639's 0x88009000):** the reference documents the window-landing
  requirements — GRANT_B[31:24] (eight 2 KiB banks), OWNER +0x0c[5:3] =
  the owning instance (nonzero stops ICAP0), WPATH +0x28[10] = ICAP0
  write-enable, +0x28[0] = 0 (no pool), and WINDOW +0x24[25] = 1 for the
  upper 8 KiB ("without it only beats 0..511 land"). wm0's priming sets
  ALL of them correctly (GRANT_B=0xFF000000, OWNER rmw clears bits 3-5,
  WPATH=0x400 with bit0 cleared, WINDOW |= 0x02000000). It also
  **validates the fw0y grant-release fix verbatim**: "while a window
  bank is granted, host reads of that bank return a frozen value and
  host writes are dropped. Release the grant (and clear ICAP EN) before
  reading." The bank/beat map (bank k holds beat word ((k>>1)&1)*2+(k&1)
  of beats (k>>2)*512..+511) frames the odd-region blank: regions k=1/k=3
  are banks 2,3 / 6,7 = beat words 2,3 — the investigation handle for
  why bounded captures there land zero while free-run (fw0u) filled them.

- **fw21 (2026-12-29): FW-3 POOL ROUTING VALIDATED.** v25 ran the
  cap_route.h pool recipe — GRANT_B = 0 (no window grant), WPATH bit0
  (ICAP0 pool write-path) instead of bit10 (window) — and a single
  bounded capture. Result: **the beats landed in the ICAP0 pool buffer**
  (host 0x070000 = MCU 0xe0400000): nonzero 256/512, uniq 257, in a
  clean **stride-4 structure** (positions 0,1,4,5,8,9… = 2 data words +
  2 zero padding per 4-word group, 128 data pairs). The engine stayed
  bounded and deterministic in pool mode (CR9 = 0x3fc, spin count 78 —
  identical to window mode at m=3). Pool mode also **lifts the window
  grant gating for free**: GRANT_B = 0 throughout, so the living block
  (in the window) self-heals without any release step, and the window
  itself stays untouched (host reads boot-random SYSRAM garbage there —
  the engine wrote only the pool). wm0 alive, zero traps, MAC-clock
  persisted (st[13] = 0x100), HB ticking.

  The pool beat format is NOT the window's clean noise-floor packing
  (pool values span 0x00130361–0x3ffe3b9d — a mix of ~0x3e-range and
  ~0x00-range words); decoding the pool's native beat layout (the
  stride-4 2-data + 2-padding structure, and whether each data word is
  a packed 14-bit I/Q pair) is the next FW-3 step, alongside the WFDMA
  export path. **The pool-landing recipe itself is proven: FW-3's
  routing unlock is real.**

  **Pool format decoded (2026-12-29, local analysis of cap_pool.txt —
  no fire needed).** (1) Structure: EVERY one of the 128 groups is
  `[d, d, 0, 0]` — w0,w1 = path-0 data, w2,w3 = path-1 zero under the
  single-chain mask, exactly the iq_format.h beat layout (an earlier
  "rotating nonzero positions" readout was a sliding-window analysis
  artifact, not the data). (2) All 16-bit fields are 14-bit values:
  every half < 0x4000 (hi max 0x3ffe, lo max 0x3f98; bits [15:14] = 0
  in all 256 data words). (3) The data is REAL: lag-1 autocorrelation
  hi = 0.542, lo = 0.467 (window noise-floor ac ~0.6; uninitialized
  RAM would be ~0) — fw21's pool-routing validation stands, the engine
  wrote genuine correlated IQ. (4) Encoding differs from the window:
  mu ~7960/8158 ≈ mid-scale (8192) with wide spread (sd ~5300-5800),
  vs the window's top-edge pedestal (mu ~16340, sd ~10-30 packer-off).
  So pool mode taps the same real signal path but lands a different
  bias/packing than the window's; full I/Q decode (which half is I/Q,
  scaling, bias origin) needs a signal source — on the noise floor the
  decode stops at "real correlated 14-bit data, mid-scale bias." The
  WFDMA export path remains the other open FW-3 step.

- **Odd-region blanking RESOLVED (iq_format.h, no fire needed).** The
  beat is the ICAP writer's 128-bit unit: four sample words w0..w3, low
  half (w0,w1) = **path 0**, high half (w2,w3) = **path 1** — and
  "path 0/1 are the first/second ACTIVE RX stream … with a single-chain
  mask path 1 is all zero" (iq_format.h:50,57-58). The window pages
  split the halves: page 0 (0x414000) = beats 0-511 LOW (path 0), page
  1 (0x415000) = beats 0-511 HIGH (path 1), page 2/3 = beats 512-1023
  low/high. So regions k=0/k=2 (even) = path-0 pages (data) and k=1/k=3
  (odd) = path-1 pages — **all zero under wm0's single-chain mask
  (DFE_MODE=DOMAIN0), exactly as observed**. Not a route bug, not the
  CSD writes: the beat structure. Even-region captures already carry
  the full path-0 stream; the odd pages would fill only with a
  dual-chain mask (two active RX streams) or the 64->128 packer (which
  packs path 0's t..t+3 into w0..w3, doubling samples per beat — a
  future coverage/rate option, not a gap). The fw0u free-run odd-region
  "stream data" was a different (continuous, unbounded) engine state —
  a historical anomaly, superseded by the bounded-mode resolution.

- **fw22 (2026-12-29): the 64->128 packer CONFIRMED — 2× capture
  density.** v26 set CR10 bit16 (`MT7996_ICAP_CR10_64B_128B_EN`) in
  window mode and ran one bounded capture (m=3). Both regions came back
  full: **k=0 (0x094000) uniq 487, k=1 (0x095000) uniq 488** — and k=1
  was ALL-ZERO in fw20 (path 1, single chain). The packer packs path 0's
  t..t+3 into w0..w3 (iq_format.h:51 confirmed): the low half (w0,w1 =
  t,t+1) lands in page 0 / region k=0, the high half (w2,w3 = t+2,t+3)
  in page 1 / region k=1 — so the odd region now carries real path-0
  data instead of the single-chain zero. **The poll-spin count doubled
  (78 → 157, ×2.01)**: at the same 40 MSps sample clock the engine now
  collects four path-0 samples per beat instead of two, so the capture
  runs twice as long and yields **twice the useful samples (4096 vs
  2048 per 1024-word capture)**. Bounded/deterministic (CR9 = 0x3fc),
  wm0 alive, zero traps, MAC-clock persisted (st[13] = 0x100), gen
  0x2000001A. This is the density/duration knob for FW-3: the same
  window hold buys 2× the spectrum-time.

- **fw23 (2026-12-29): FW-1 MSIP OBSERVED — the MCU→WM command signal
  is real and fires at boot under open firmware.** v27 unmasked machine
  software interrupts (mie MSIE, bit 3) right before the heartbeat loop
  and made the trap handler mask mie first (clean park) + record
  cause/mepc. Result: **mailbox[4] = 0xA0000003** = mcause **0x80000003**
  (machine software interrupt) — **MSIP FIRED**. mailbox[5] = mepc
  **0x0091c2b8**, which the disassembly pins to the instruction right
  after `csrw mie, t0` (the MSIE enable) — so the MSIP was **already
  pending** (asserted by the patch/MCU during priming/capture while
  masked) and fired the instant MSIE was enabled, at loop entry. step
  stayed 0x0E (STEP_MAC_RD): `mb(0, STEP_LOOP)` never ran. The platform
  was fully alive before the park (mailbox CR9a = 0x3fc bounded capture,
  CR0dis = 0x400 disarm, MACCLK st[13] = 0x100). The handler recorded +
  parked safely (wm0 survives to be read; the fire restored vendor
  state). It also re-confirmed the grant gating from the living block:
  M4-M6 (written while the grant was held) were DROPPED (stale garbage),
  while MACCLK + the handler's trap copies (written after the release)
  landed. **FW-1's core signal path is now observed: the patch raises
  MSIP as the command-delivery signal during boot; wm0 must service it
  (read the command + MRET) instead of masking/parking — the command
  location/mechanism is the next RE step.**

- **fw24 (2026-12-29): GAIN AMPLIFICATION CONFIRMED — +0xc4 RXGAIN
  force controls capture amplitude on BOTH sides.** v28 ran k=0 baseline
  (packer off, m=3), then +0xc4 = AB(4,2) (LNA=4 max, LPF=2 narrow,
  chain 0), then k=2 capture. Same-boot std comparison:

  | capture | hi std | lo std | mu |
  |:--|--:|--:|--:|
  | k=0 baseline (no force) | 721.8 (boot-anomalous dropouts) | **9.9** | 16339 |
  | k=2 AB(4,2) force | 71.4 | **68.0** | 16138 |

  **The lo half amplified 6.9× (9.9 → 68.0) within the same boot** — a
  clean comparison (k=0's lo half is normal; only its hi half hit the
  boot-specific dropout anomaly seen in fw18, and k=0 precedes the force
  write so the force cannot have caused it). The hi half is ~3× vs the
  fw20 clean baseline (23.3 → 71.4). The mean dropped slightly
  (16339 → 16138) and the low edge extended (0x3f01 → 0x3e32) while the
  high edge clipped near the ceiling (0x3fd5) — asymmetric amplification
  against the DC-pedestal/14-bit-ceiling, as predicted. **With fw16-18's
  AB(2,4) attenuation (std 2.1/1.7), the +0xc4 RXGAIN force now controls
  capture amplitude on both sides: LNA=2 attenuates (~10× below AGC
  baseline), LNA=4 amplifies (~3-7× above), AGC baseline between.** This
  is on the noise floor (tuning still blocked — no bridge), so it
  amplifies noise, not signal; but the gain MECHANISM works and is ready
  for when tuning arrives. Spin counts identical (st[14]=st[15]=78) —
  gain doesn't change the sample rate. wm0 alive, MSIE masked (no park),
  gen 0x2000001C, zero traps.
- **fw25 (2026-12-29): MCU-side 0x83 READS UNLOCKED + SX0_FREQ_KHZ =
  storage-only CONFIRMED.** v29 (73de070c) ran the SX tuning probe
  (packer ON, m=3, three captures k=0/k=1/k=2 around SX0_FREQ_KHZ
  writes) plus an 8-address 0x83 read probe into mailbox slots [8..15].
  Two results:

  1. **The WM MCU reads the 0x83 space fine — exp254's "0x83 reads
     gated" was HOST-side (BAR0) only.** Readbacks: DFE_MUX
     (0x830AD448) = `0x00230014` (exactly the priming write: SEL0 0x14
     | m=3 | ACT0); CSD +0xc4 = `0xf4000000` (vendor-AGC state — the
     chip re-initializes between fires, fw24's force value is gone);
     SX0 readbacks = the written values verbatim; and RFINTF_7268
     (0x83007268) = `0x00080808` — **the exact pre-PHY-init value
     w1700k's phy.h documents for MT7996**, proving MT6639's 0x83 map
     matches the MT7996 layout in the RFINTF region. This matches
     mt7922-sdr's `sdr_mcu_op` pure-read (clear=0, set=0) working on
     MT7922. New capability: wm0 can now read-map the synth/RF space
     (next step: sweep 0x83007xxx RFINTF + 0x8300fcxx SX blocks for
     lock-status / frequency-word registers).
  2. **SX0_FREQ_KHZ (0x8300fc00) does not tune the LO — storage-only,
     as w1700k phy.h documents.** Writes 2437000 kHz (ch6) and
     5180000 (ch36) landed (readbacks st[17]=`0x252F88`, st[18]=
     `0x4F0A60` = exact), restore-to-0 landed (st[19]=0), but the three
     captures are statistically identical (hi/lo std 7485-7670, mu
     ~10850-11100, <3% spread) — no LO movement. The real synthesizer
     words live in the unpublished sxchan.h (WM-internal); the public
     record register is inert, as documented.

  **Format anomaly (this boot):** all three captures are bimodal
  both-rail — high population mu 16219-16298 sd 67-138 + low population
  0..587 (mu 69-155, lag-1 ac ~0.26, spread evenly through the region),
  nothing in between = a clipped/overdriven capture state, not the
  clean pedestal (fw20/24: mu ~16340 sd ~10-30; fw22: 95% pedestal +
  4% near-zero dropouts). k=0 precedes any SX write, so the anomaly is
  boot-state (prime suspect: residual analog gain from fw24's LNA=4
  force, or AGC convergence), NOT SX-caused; the SX conclusion stands
  (all three regions share one state, so the comparison is internally
  valid). Next fire: clean re-baseline before further tuning work.
  Spins 157/156/157 (packer-ON prediction exact), gen 0x2000001D, HB
  ticking, zero traps, itx restored+connected.
- **fw26 (2026-12-29): 0x83 read-map sweep — RFINTF = MT7996 layout
  REGISTER-FOR-REGISTER; SX blocks cold; MSIP intermittent.** v30
  (554e49f5) swept 38 addresses into living-block st[20..57] with
  per-read progress st[58] — all 38 completed (st[58]=38, magic
  st[67]=0xDE7927AA, zero traps, no hangs), then unmasked MSIE.
  Results:

  1. **RFINTF matches w1700k's MT7996 documentation on every register
     with a documented value**: 0x83007268 = `0x00080808` (the exact
     pre-PHY-init read), 0x8300726c = `0x000000f0` ("reads 0xf0
     before"), 0x8300730c = `0x00020000` ("Observed 0x00020000"),
     0x8300728c = `0x44464446` (documented write `0x44664447` — same
     family, nibble variant). The rest read 0 as documented (0x7240
     CALSEL, 0x7254 TRX_CLK, 0x7258 TTG, 0x72f0/0x72f4 DCE). **MT6639's
     RFINTF is the MT7996 RFINTF** — the w1700k header set maps onto
     this chip register-for-register.
  2. **The mt7922 A-die SPI-port offsets do NOT exist in RFINTF**:
     0x83007184 (LO-kHz mirror), 0x83007c04 (VCO-band mirror),
     0x83007c68 (synth-word mirror) all read 0. The A-die tuning
     interface is genuinely SPI-bridge-only (and the bridge is dead on
     MT6639, fw2c).
  3. **SX blocks are cold**: chain-0 0x8300fc00..0xfc3c all zero except
     0x8300fc20 = 1 (a status bit?); chain-1 0x8301fc00..0x1c all zero
     — including the CHSET trigger word (0x8301fc00 = 0 = "stock", the
     HAZARD never armed). Nobody writes the SX records under wm0 (the
     vendor WM is the only writer, and it does not run).
  4. **MSIP did not fire this boot** (st[59..66] = 0, mailbox [4]/[5] =
     0): fw23's assertion is intermittent (MCU-state dependent). The
     v30 handler (interrupt → record mcause/mepc/mscratch/a0-a3 + count
     → MRET-resume; exception → park) stayed dormant but is in place.
     Next FW-1 step: a SELF-MSIP (write mip.msip from wm0) to exercise
     the record+resume path without depending on the MCU.
  5. **Baseline capture = a THIRD format state** (packer ON, m=3, same
     config as fw25's k=0): mid-scale wide — mu 8183/8203, sd
     5849/5360, lag-1 ac 0.35/0.30, histogram near-uniform with a dip
     at 0x1C00-0x2400 — statistically ≈ the fw21 POOL format (mu
     ~8000, sd ~5500, correlated). Across boots we have now seen three
     capture states: top-edge pedestal (fw20/22/24, mu ~16340 narrow),
     clipped both-rails (fw25, after fw24's LNA=4 force), mid-scale
     wide (fw26). The analog/DC state at capture time is BOOT-DEPENDENT
     residual — **only within-boot comparisons are valid** (now a
     measurement hazard in quirks too).

  (Script note: fw26.sh's read-1 echo had a line-offset bug — it
  displayed sweep values st[38..47] instead of st[58..67]; fixed
  locally, data re-extracted from lb_fw26_1.txt.)
- **fw27 (2026-12-29): SELF-MSIP FIRES — the FW-1 interrupt mechanism
  works end-to-end, but MRET resume is UNSAFE without register
  preservation.** v31 (cdda02eb) re-ran the fw26 sweep (values
  identical across boots — CSD 0xf4000000, RFINTF 0x00080808/0xf0/
  0x44464446/0x00020000, SX cold, 0xfc20=1) and then SELF-asserted
  mip.msip (csrrs bit 3) before unmasking MSIE. Result:
  1. **The self-MSIP fired**: st[66]=1, st[59]=0x80000003 (mcause =
     machine software interrupt), st[60]=mepc=0x0091c460 (the resume
     point, the instruction after the MSIE enable), st[61]=mscratch=0,
     st[62..65] = a0..a3 at trap time. ~~mip.msip IS software-writable
     on this core~~ — **CORRECTED by fw29**: the mip readback probe
     (st[15]=0 after the self-assert) shows **mip.msip is
     software-READ-ONLY**; fw27's MSIP was the MCU's intermittent
     assertion (pending in that boot). Also st[62..65] were
     self-clobbered (a0=mepc, a1=mcause exactly — v31's `mv` capture
     aliased the CSR outputs); v32 reads a0-a3 from the save area
     (true values, fw31-confirmed).
  2. **MRET resumed execution**: heartbeat pass 1 completed fully —
     st[0..14] all correct (M1-M6, gen 0x2000001F, HB=1, CR9=0x3fc,
     CR0=0x400, MACCLK=0x100, spin=157). The record+resume mechanism
     works at the PC level.
  3. **But the resumed code died**: mailbox[4]/[5] = 0x20000005 /
     0x3091c41a — a SECOND trap, cause 5 (load access fault) at
     epc 0x0091c41a, and wm0 parked (HB frozen at 1 across reads).
     Decoding 0x91c41a: `lw x13, 0x4e0(x11)` preceded by
     `lui x11, 0x0091c` — the HB load in the heartbeat loop
     (0x0091c000+0x4e0 = __bss_start = &HB). Pass 1 read HB fine;
     pass 2 faulted on the SAME load — the same heartbeat ran 100+
     passes fault-free in fw26/v30. The only difference: the resume
     happened with **clobbered caller-saved registers**. RISC-V trap
     entry saves nothing, and the v30/v31 handler's asm (csrr ×3,
     mv ×4, eight ST stores, the count RMW) freely uses a0-a7/t0-t6 —
     so MRET restored PC but not the register state the loop expected.
  4. **The FW-1 answer**: the interrupt MECHANISM (self-assert → trap →
     context record → resume) is proven; a production service needs a
     register-preserving handler. The disassembly pins the exact crash
     chain: `nm` puts trap_handler at 0x91c464, so mepc 0x91c460 is the
     4 bytes just before it (the loop back-edge region); the heartbeat's
     HB access is `lw/addi/sw` through x11, whose `lui x11, 0x0091c`
     (&HB upper, LICM-hoisted — x11 stays live across the loop) runs
     once before it. The handler clobbered x11; MRET returned to the
     back-edge; pass 2's HB load went through the clobbered x11 →
     cause 5 at 0x91c41a → park. **The v32 design**: set sp at _start
     (`la sp, _stack_top` — the linker already provides it at
     0x91d4f0), then the handler saves x1-x31 sp-relative (-4..-124,
     sp self-saved by `sw x2, -8(sp)` — no base-register problem, no
     static scratch), records, and restores sp-LAST before mret;
     verify via disassembly that the handler allocates no compiler
     frame (a frame would collide with the save area). Command
     LOCATION remains the open FW-1 question (the registers at trap
     time are wm0's own, not an MCU-passed payload).
- **fw28–fw31 (2026-12-29): the handler-test saga — from dormant to
  FULL MECHANISM PROOF (v32→v35).** Four fires chasing a deterministic
  handler exercise:
  - **fw28 (v32)**: the register-preserving handler ran clean — sweep
    38/38, values identical across boots, capture normal, HB advancing
    — but **no trap fired** (st[66]=0): the self-MSIP assert produced
    nothing. First hint that mip.msip writes are a no-op.
  - **fw29 (v33)**: added the mip writability probe + a deliberate
    load fault at 0x89020068 (the pump-era "trapping TIMER page").
    Result: **st[15]=0 — mip.msip is software-READ-ONLY** (fw27's MSIP
    was the MCU's intermittent assertion — confound resolved), and the
    TIMER load **did NOT trap on the WM core** (st[66]=0, the call
    returned; the pump-era note was host-side). Memory-access trapping
    depends on the address map — the test needs an instruction-level
    trap.
  - **fw30 (v34)**: deliberate ILLEGAL INSTRUCTION (`.long` with lw
    funct3=7 — reserved per spec, RV32IMAC has no Zfinx). Chosen over
    ebreak deliberately: a debug module with dcsr.ebreakm=1 could route
    ebreak to debug-mode HALT (core dead => the fire's restore can't
    reload the WM => itx WiFi lost); illegal instructions never route
    to debug mode. Result: **no trap** (st[16] marker written by the
    NORMAL return). Diagnosis: `options(nomem)` + no outputs made the
    asm look side-effect-free — **the compiler DCE'd the call** (fw31's
    disassembly confirms the no-nomem build emits it; the trap logic
    itself was fine).
  - **fw31 (v35) — FULL PROOF, both paths in one fire**: dropping
    `nomem` kept the call (auipc x1,0 + jalr x1,x1,0x7e ->
    deliberate_fault, verified in disassembly — note the auipc+jalr
    form, which jal-only scans miss). The illegal instruction **trapped
    (cause 2)**: st[17]=2, st[18]=0x91c49e (= deliberate_fault's .long)
    — recorded via the save-area path — and the **fixup resume landed**
    (mepc redirected to the saved ra; st[16]=0xFA927AA1 written after
    the call returned). Then part 3's MSIE unmask caught **the MCU's
    MSIP pending in this boot** (intermittent — fw23/fw27/fw31):
    st[59]=0x80000003, st[60]=0x91c49a, st[62..65] = TRUE a0-a3 from
    the save area (a3=0x417828=&st[58] — coherent with the compiler's
    context), st[66]=2. **HB advanced across reads (0x57->0x6d): both
    resumes left the heartbeat loop running freely.** The complete
    save->record->fixup->restore->mret->resume path is proven on
    silicon, for the exception (TEST_ARM fixup) AND the interrupt
    (preserve+resume) path. FW-1's remaining unknown is the command
    LOCATION, not the mechanism.
    (Capture state: fw29=4th, fw30=5th, fw31=6th data point — all
    consistent with the boot-dependent-state quirk.)
- **fw32–fw34 (2026-12-29): the FW-1 command-location probe — CIRQ +
  the IRQ5 exec-primitive slot CONFIRMED; the command mechanism is IRQ
  dispatch, not a mailbox payload.** Three fires (v36→v38):
  - **fw32 (v36)**: first probe — 25 mcu_irq.h-derived candidates
    (CIRQ 0x89010040/80/90/c0/d8, DBGIF_SW_IRQ 0x8905009c, WF_SW_DEF
    0x00401400+, mt7922-sdr mailbox 0x00407c00+, CCIF peers, ULM2
    IRQ-desc/DMA) + TIMER 0x89020068 ×3. Result: **the core bus-HUNG
    on the first 0x89 access** (TIMER: st[96]=1, no trap record =>
    stall, not exception) — while fw29's single 0x89 read had worked.
    The 0x89 domain's accessibility is boot/state-dependent. The
    living block showed partial residue (st[3..5]/st[7]/st[10]/st[11]/
    st[14] = pre-fire garbage — self-heal never ran; sweep/probe slots
    correct).
  - **fw33 (v37)**: risk-ordered — 18 SAFE-space probes first, then
    the 7 0x89, TIMER last. **All 25 probes landed**; the TIMER read
    hung again (st[96]=41 — 2 of 3 boots). Harvest: **CIRQ EXISTS on
    MT6639** — SEL (0x89010040) = `0x37363534` = consecutive index
    bytes (the MT7996 signature pattern); **IRQ_NUM (0x890100d8) =
    0x100**; **the IRQ5 exec-primitive slot (0x02208780) =
    `0x0080eb6e` — a code-space (ROM-area) pointer**, exactly the
    w1700k structure (stock handler slot, host-writable, the ROM
    dispatcher calls it); WF_SW_DEF + mailbox regions nonzero
    high-entropy; CCIF peers zero; DMA descs `0x8855a5f2`.
  - **fw34 (v38)**: TIMER removed (hang-prone). Everything ran:
    probes complete (st[96]=99), handler test re-verified (st[16]/
    st[17]), **MSIP caught again (st[66]=2**, st[59]=0x80000003,
    TRUE a0-a3 from the save area — a2/a3 = ST-relative addresses,
    coherent), HB advancing. **The cross-boot diff (fw33→fw34)
    settles the value question: 14/25 STABLE** — the IRQ5 slot, CIRQ
    SEL, IRQ_NUM, CCIF and the WO registers are identical across
    boots (real structures); **WF_SW_DEF / mailbox / DMA-desc values
    DIFFER at the bit level** (single-bit flips: 0x8a6d8ee**d**→
    0x8a6d8ee**a**, 0x2b902e38→0**b**902e38, ...) = live
    counters/status being updated per boot — real firmware activity,
    **not random SYSRAM and not a static command payload**.
  - **The FW-1 command-LOCATION conclusion**: no persistent command
    payload sits in the probed regions; the mechanism is **IRQ
    dispatch** (CIRQ + the IRQ5 slot pointing at the ROM handler
    0x80eb6e). 0x80eb6e is inside the ROM dump (0x800000-based) — the
    next bounded step is disassembling that handler (dump offset
    0xeb6e) to see where a dispatched IRQ reads its command from.
- **FW-1 ROM RE addendum (2026-12-29, no fire): the IRQ5 slot is a
  no-op stub, the registration routine maps every line to it, and the
  MCU patch is ENCRYPTED — the static command-location path is
  closed.** (1) `0x80eb6e` disassembles to a single `c.jr ra` — the
  stock IRQ5 handler is a **no-op stub** (matching w1700k's "line 5
  ... nothing takes it"); the exec-primitive slot exists but idle.
  (2) The routine at `0x80eb70` is the **retail registration
  routine**: a 79-iteration loop (0x4f) passing the stub address
  (a1 = 0x80EB6E, reconstructed from `lui s1,0x80f; addi a1,s1,-0x492`)
  + a counter (a0) + a context word (a2 = 0x81DFA8) to 0x80bf78 —
  filling the IRQ descriptor table with no-ops. (3) The line-5 code
  at `0x80eb96` calls the dispatcher-family function at `0x80a090`
  with (0, 5, 0, 0, 0) — a0=a1=line selector, saving a0-a4 into
  s1-s6; the same function's `blt a5(5), s2(line)` + sp-push pattern
  matches the MT7996 "MASK_SET/slot/MASK_CLR" exec sequence shape.
  (4) **The MCU patch is encrypted**: both sections
  (`WIFI_MT6639_PATCH_MCU_2_1_hdr.bin`: sec 0 → 0x00900000, 72 KiB;
  sec 1 → 0xe0020000, 224 KiB) carry `type=0x00030002
  key_idx=0x1000000` and measure entropy **7.9975 / 7.9991** — the
  same wall as the WM RAM code (7.9974). The "RE patch section 0
  command handlers" work item is closed: the MCU-side relay logic
  (what it writes before asserting MSIP, and where) lives in the
  encrypted domain. FW-1's remaining path is DYNAMIC (MSIP-timed
  observation / snapshot-diff across boots) — higher cost, and the
  probed static regions already show live counters, not payloads.

- **fw35 (2026-12-29): HOST-side DMA survey (no wm0, no image, no
  .xz touch) — MCU_DMA0 EXISTS on MT6639 with the family layout; all
  rings sit in reset at vendor-unload.** rawbar allowlists both faces
  (host 0x002000-0x007fff = MCU 0x54000000; 0x0d4000-0x0d7fff = host
  WFDMA0), so the whole survey ran through the rd node in ~90 s with
  the vendor unloaded. Results: **MCU_DMA0 INFO (0x54000284) =
  0xBC001008 — 8 TX rings / 16 RX rings / PDA present**; INT_STA = 0
  (clean, no stranded-descriptor wedge); HIF_RST = 0x30 (both resets
  released); GLO_CFG = 0x1010b870 (TX/RX_WB_DDONE, OMIT_TX_INFO,
  DMA_SIZE=3 — **TX/RX_DMA_EN clear: the engine is stopped at
  unload**). Every TX/RX ring reads BASE=0 / CNT=0x200 / CIDX=DIDX=0
  — **rings are in reset/default state**: their configuration belongs
  to the (encrypted) vendor firmware, which under wm0 never runs, so
  an export test must (re)configure the ring itself. Host WFDMA0
  agrees: GLO_CFG = the SAME 0x1010b870 (**one engine, two access
  windows**), rings likewise reset, PREFETCH (0x0d7030) = 0x7d00 and
  PF_CFG (0x0d70f0) = 0xaa66bb77 persisting from the driver's
  prefetch setup. Range checks unarmed (0..0xffffffff = open, matching
  mcu_dma.h's "live: open"). **Phase-2 implication**: wm0-driven
  export needs (1) wm0-side access to the 0x54 space (unprobed — the
  survey was host-side), (2) TX0 ring configuration + a descriptor
  publish, and (3) the host RX0 ring live (the driver sets it up at
  probe — during a fire it is). fw36 = the wm0-side access probe.
  (Register map + publish recipe + hazards: docs/hardware.md.)

- **fw36 (2026-12-29): wm0 REACHES DMA0 — the export path is OPEN;
  the illegal-instruction test vehicle proved boot-dependent.** v39
  (14f4e875) added a 9-read DMA0 probe after MSIE unmask (LAST — a
  hang costs only this block). Results: **st[98] INFO = 0xBC001008 —
  EXACTLY the fw35 host-side value (8 TX / 16 RX rings, PDA present):
  the WM core reads 0x54000000 directly**; INT_STA = 0 (clean);
  **GLO_CFG = 0x10703875 — TX_DMA_EN (bit0) and RX_DMA_EN (bit2) SET:
  the driver enabled the engine during the fire** (fw35's unload-time
  read was 0x1010b870 with the EN bits clear) — so during a fire the
  host WFDMA0 rings are configured and the engine runs; TX0 ring regs
  = 0/0x200/0/0 (still in reset — only the encrypted vendor firmware
  configured them); HIF_RST = 0x30 (released); MEM_DMA INFO (0x58000284)
  = 0 — engine 1 either absent or zero-reading (no hang). Progress
  st[96]=99 + magic st[107] = all 9 reads completed.
  **Implication**: fw37 = TX0 ring configuration + descriptor publish
  + DIDX/host-RX0-cursor observation — every piece is now reachable
  (wm0 writes ULM2 descriptors + the 0x54 ring regs; the driver keeps
  the host RX0 ring live during the fire; rawbar reads the host
  cursors).
  **Handler-test regression (a finding, not a failure)**: the
  deliberate reserved-funct3 illegal instruction did NOT trap this
  boot — st[17]=0, st[66]=0, st[8]/[9]=0, mailbox clean, and the
  st[16] marker was written by the NORMAL return; the ELF carries the
  call (auipc+jalr) and the word (0x00057583 @ 0x91c620), verified by
  disassembly. fw31/fw34 trapped with the same encoding => **lenient
  decoding of reserved encodings is boot/state-dependent on this
  core**. The handler mechanism stands proven (fw31/fw34: full
  record+fixup+resume); the test vehicle is unreliable across boots —
  fw37's candidate = 0xFFFFFFFF (all-ones), or accept the
  intermittency. itx restored+connected, vendor hashes intact.

- **fw37–fw50 (2026-12-29): the WFDMA export journey — TX rings
  CONSUME but nothing lands; the vendor ground truth reveals the event
  path is patch-internal; FW-3's WFDMA host export is DECLARED DEAD on
  MT6639.** Fourteen fires (v40–v50), converging on a negative result
  with a complete mechanism story:
  1. **fw37** published MCU TX0 (the mcu_dma.h recipe: BASE/CNT/CIDX +
     one descriptor, pool payload): the engine FETCHED (TX_BUSY=1,
     GLO_CFG 0x10703877) but never consumed (DIDX=0). GLO_CFG bit1 =
     TX_BUSY. **fw38** scanned both ring faces: host TX0 = data ring,
     host RX4/RX6/RX7 driver-configured, **host RX6 = the event ring**
     (qid 6, MT7927_RXQ_MCU_WM), RX0 unconfigured; the host's
     RST_DTX does NOT reset MCU-side TX state (separate engines).
  2. **fw39–41** moved the publish to MCU TX6 (rings pair
     symmetrically, TX N → RX N): **consumption PROVEN** (DIDX 0→1
     three reads, in-boot bracketing, INT_STA clean) — but fw41's full
     host RX scan (0x0d4500–0x0d45ff, pre/post) showed **ZERO changes:
     the delivery landed in no host ring anywhere**. The MCU patch
     pre-configures TX6 (BASE=0x0226cf00, CNT=0x40, CIDX=0 — armed,
     never published).
  3. **fw42** dumped the patch's TX6 descriptor ring: w0 = ULM2 payload
     (64-byte spacing), w1 = 0xc0400000, w2/w3 = 0 — and discovered
     the **host RX6 MCU view** (0x7c024560–6c, a live mirror of the
     host WFDMA0 RX6 registers, readable from the WM core).
  4. **fw43–45 REGRESSED** (DIDX=0, TX_BUSY=1) — the **DDONE
     discovery**: those fires wrote w1 with bit15 SET (0xc0400000 /
     0xc040c16a as full words); fw39–41 wrote the halfword 0x4040
     (bit15 CLEAR) and consumed. Bit15 = TXD_DDONE (mcu_dma.h
     HW_BIT(31), confirmed) — **the engine sets it on completion and
     SKIPS slots that arrive with it set**. The production dump's
     0xc0400000 descriptors are completed-but-never-cleared (explains
     their CIDX=0). Post-consume readbacks (0xc040c16a/0xc040c57a)
     are the writeback evidence.
  5. **fw46** four-phase bisection confirmed it: A (bit15-clear
     control) = consumed, B (+w2/w3 zero) = consumed, C (+desc1 +
     pattern) = consumed. Pre-reads: the patch leaves TX6 idle (engine
     not busy). Post-RST DIDX = 0 each phase.
  6. **fw47** retry characterization: **1→1→1** (re-publish after a
     consumed phase works; fw46's Phase D stall was a one-off);
     **RST_DTX_PTR bit6 resets DIDX but NOT CIDX** — a same-value
     CIDX write still fires when DIDX=0. MCU DMA0 scan: the host
     command rings (MCU RX2/RX3) flow 39 descriptors during fires
     (Strategy B alive); TX6_EXT_CTRL self-sets DEPTH=2. The iface-up
     refill test never ran (netdev not registered 2 s post-modprobe).
  7. **fw48**: the **0x2002d probe loop** — under wm0 the driver probe
     cycles forever (Message 0002002d timeout → patch reload, ~3.1 s):
     the netdev exists but never reaches "ready" (random MAC, open
     fails), so `ip link up` (and the RX-ring refill it would trigger)
     is IMPOSSIBLE during fires. The 1<<27 delay overshot the read
     window (wm0 still spinning at T~34 s — spin calibration: 1<<26 ≈
     10–20 s).
  8. **fw49**: the host RX6 **cpu_idx poke** (0x0d4568 = 0x1ff, via a
     new rawbar wr allowlist entry for the RX6 ring block) — the poke
     stuck (view PRE confirmed 0x1ff from the MCU side), three
     attempts consumed, **DIDX stayed 7: no landing**. Ring-pointer
     gating ruled out.
  9. **Vendor ground truth** (read-only probe, vendor running +
     connected): RX6 CIDX=0xaa/DIDX=0xab — **the vendor stack
     delivers 171 live events** — while **MCU TX6 sits at
     CIDX=0/DIDX=0** and every other MCU TX ring is zeroed. Host
     GLO_CFG identical to the fire state (0x5420ba75). Live RX6
     descriptor format: w0 = buffer DMA addr, w1 = 0x06c00000,
     w2/w3 = 0. **The vendor's MCU→host event path is NOT MCU_DMA0
     TX at all** — it is the patch's internal forwarding (WM →
     patch → host RX6, encrypted domain).
  10. **fw50**: the refill simulation — RX6 slots 7–15 filled with
      vendor-format descriptors via physcfg/phys (host-RAM writes),
      cpu_idx poked, TX6 published 3× (all consumed, DDONE writeback):
      **the slot-memory diff is EMPTY and DIDX stays 7 — the delivery
      engine never writes the host ring at all.**
  11. **Verdict (FW-3)**: MCU_DMA0 TX rings do NOT deliver into host
      WFDMA0 RX rings on MT6639 — unlike MT7996, where w1700k
      measured TX0→RX0 at 1.4 GB/s. The TX0 stall (fw37) vs TX6
      consumption difference tracks the delivery-target state, but
      neither reaches a host ring. The WFDMA export path is CLOSED;
      the remaining export routes are (a) host-side rawbar polling of
      the ICAP window (works today — every fire's k=0 capture) and
      (b) dynamic RE of the WM→patch event interface (the vendor's
      real path). itx restored+connected after every fire; vendor
      hashes intact.

- **fw51 (2026-12-30): vendor event observation (read-only, vendor
  RUNNING) — 266 events in 15 s leave ZERO trace in host-visible
  memory: the WM→patch interface is host-invisible.** No teardown, no
  wm0, NM stays up. Traffic = rescan + 40-ping flood. Results:
  RX6 DIDX 83→338 (**+266 live events** — the event path is
  high-volume and healthy); host rings moved as expected (TX0 data
  +41, TX15 MCU-cmd +2, RX4 data +45); **MCU DMA0 registers: ZERO
  movement** (every ring static incl. TX6 CIDX=0 — the fw37–50
  bypass verdict re-confirmed under load); **WF_MCU_SYSRAM 128 KiB
  (host 0x080000–0x09ffff) + pool sample: ZERO changed words**. The
  HIF L2 dance is dead on MT6639 (probe_l2/l2b), so ULM2 (0x022xxxxx)
  is host-unreachable — the event staging and the WM→patch handoff
  live in patch-private memory. RX6 descriptor format this boot:
  w0 = buffer DMA addr, w1 = 0 (the earlier 0x06c00000 w1 was another
  boot's driver-refill state); event buffers captured (protocol.md §3
  rxd format; headers 0x380101xx). **Next**: fw52 = wm0-side ULM2
  residue dump (the WM core reads ULM2 fine — fw42) with readback-
  verified stores into the free capture-window region.

- **fw52–fw58 (2026-12-30): the ULM2/patch-SRAM excavation — the IRQ
  dispatch table decoded, the runtime patch is DECRYPTED (the
  static-RE wall falls), and the WM→patch handoff points
  register/IRQ-based, not mailbox-based.** Seven fires (v53–v59),
  building a readback-verified dump channel into the free
  capture-window region 0x00414000 (host 0x094000, 3080 words,
  mismatch counter = 0 every fire — the fw0s "window stores land
  without priming" precedent holds):
  1. **fw52/53**: the patch ring cluster decoded — RX2 (0x0226ca00,
     40 entries) + RX3 (0x0226cc80, 40) + TX6 (0x0226cf00, 64) are
     CONTIGUOUS; RX entries = payload pointers descending
     0x02269700–0x0226b960 + w1=0x40940000; TX6 = vendor-era DDONE
     residue. But the command-payload pages are ZERO under wm0 —
     RX2/RX3 CIDX=39 is the patch's ring PRE-FILL management (the
     host DMA never writes ULM2 payloads; the patch reads host TX15
     directly over PCIe — host TX15 CIDX=DIDX=13 confirmed). No MSIP
     fires during the probe loop (st[59..66] clean, MSIE unmasked).
  2. **fw54 DIED** in the fw29 handler-test block: the
     deliberate_fault word trapped this boot and the handler did NOT
     recover (st[59..66]/st[16] clean — a new failure mode; the
     mailbox was not read, diagnosis incomplete). The boot-dependent
     fault vehicle (fw36/37 lesson) was REMOVED in v56; MSIE stays
     masked in observer fires.
  3. **fw55 (the survey)**: every 4 KiB page of patch SRAM
     (0x00900000–0x00915fff) + ULM2 (0x02200000–0x022fffff) got a
     metrics word (nonzero | pointer-like counts) — 278 pages, one
     fire. Hits: 0x02210000–0x02212fff = the densest-pointer ULM2
     region (ptr 161/15/124); 0x02208000–0x02209000 = the IRQ
     descriptor table; **0x0228xxxx mirrors 0x0220xxxx word-for-word
     (+0x80000 alias — confirmed 16/16 in fw56: ULM2 effective =
     512 KiB)**; patch SRAM 0x00900000–0x0090b000 = code-like
     (ptr 12–38/page), 0x00910000/0x00911000 = sparse data.
  4. **fw56**: the adapter region = the patch's 64-byte
     command-buffer allocator (linked lists at 0x0221057c+ with
     back-pointers to a 0x02210510 head, buffers ascending
     0x0226ba00+ = the RX2/RX3 payload region, stride-4 pointer
     arrays, 3-word records) + 0x82073194-9c register-config records
     at the page head.
  5. **fw57 — the IRQ dispatch table decoded**: stride-0x20 records
     {handler, context, id} at 0x02208780+; THREE live patch-code
     handlers — 0x00901da4 (ctx 0x0090e020), 0x00901280 (ctx
     0x0090c52c), 0x00901f0e (ctx 0x0090e1c4) — everything else =
     the ROM no-op stub 0x0080eb6e + ctx 0x0081dfa8 (fw32-34's
     registration output) or small ROM helpers (0x0080ef5c/7a/98/b6,
     0x0081141a/7a, 0x0080b620). **The handlers live at 0x009xxxxx =
     the patch's sec-0 SRAM — DECRYPTED at runtime** (the survey's
     code-like structure confirms). The "encrypted patch = static RE
     closed" verdict (fw31-34 era) applies to the FILE, not the
     runtime SRAM image: wm0 can dump and disassemble the patch.
  6. **fw58**: the handler page (0x00901000) + context pages dumped;
     first disassembly pass (tools/rom_disasm.py): all three handlers
     RMW-clear bit0 of 0x89050100/0x89050200, call ROM APIs
     (auipc+jalr → 0x0080xxxx), read 0x830c1000–0x830c1014 (five
     words), 0x7c048200/0x7c048280/0x7c048284 (CONN_INFRA), and
     0x7c05ba88 (counter RMW); handler 3 is a poll/dispatch loop with
     a callback table + mask check/clear. **The context pointers are
     STRING tables** — "AHB/ABP Bus Emit", "CONN OWNERSHIP API",
     "conninfra_bus_debug_monitor", "WIFI Set PIN: %d", "compact
     h/wf_wm_sys_cap hub" = debug/log handlers.
  7. **Interface verdict (provisional)**: no WM→patch mailbox exists
     in any dumped region (ULM2 structures, SYSRAM, pool all mapped);
     the handoff evidence points to **register/IRQ-based transfers**
     (handlers read hardware state and log it). Full certainty needs
     the deeper RE the runtime decryption now enables (handler call
     graphs, the remaining patch pages). The dump channel + survey
     method + disassembly pipeline are banked for it.

- **fw59/fw59b (2026-12-30): the driver-side probe wall — TOLERATE
  hooks push the wm0 probe to phy+netdev registration; the DEV_INFO
  wall (0x20001) remains.** The fires' endless "Message 0002002d
  timeout → patch reload" loop traced to the UNHOOKED set_eeprom call
  in `mt7925e_mac_reset` (pci_mac.c:140 — init.c's hook covers the
  other path). fw59 hooked the full WM-responder command set:
  set_eeprom, set_dbdc, set_channel_domain, set_rts_thresh (command
  IDs decoded: 0x2002d EFUSE_CTRL, 0x20028 SET_DBDC_PARMS, 0x20015
  SET_DOMAIN_INFO, 0x20008 BAND_CONFIG, 0x20016 SCAN_REQ, 0x20001
  DEV_INFO_UPDATE). **fw59's regression lesson**: the first cut made
  set_eeprom an unconditional SKIP — under the vendor WM the efuse
  never loaded → SCAN_REQ timeouts → WiFi down ("connected (local
  only)"). Recovery: .bak-fw58 rollback + reload + NM → associated.
  fw59b switched both set_eeprom sites to TOLERATE (try → warn →
  err=0): vendor flow unaffected (calls succeed), wm0 probe runs the
  full mac_reset path — **phy30 + netdev register under wm0** ("renamed
  from wlan0"), capture intact. The remaining reload trigger:
  DEV_INFO_UPDATE (0x20001) from `mt7925_mcu_add_bss_info`
  (wait_resp=true, return ignored) → mt76 recovery → patch reload.
  Fixing it needs a wed/timeout-tolerance design in the BSS-info path.
  Patched files extracted to kernel/mt7925e-wm0/ (hook inventory +
  build/install recipe + the regression lesson).

- **fw60 (2026-12-30): the reload cycle is GONE — the wm0 probe
  stabilizes (phy + netdev, no patch-reload spam); the recovery
  mechanism itself had to be rebuilt.** The loop's engine, traced:
  `mt7925_mcu_parse_response` calls `mt792x_reset` on EVERY response
  timeout (queue reset_work → full reset + fw reload). fw60 adds a
  reset-SKIP list for the tolerated commands (EFUSE_CTRL,
  SET_DBDC_PARMS, SET_DOMAIN_INFO, BAND_CONFIG, DEV_INFO_UPDATE,
  BSS_INFO_UPDATE, SCAN_REQ — if/else form; the MCU_UNI_CMD() macro
  is not a switch-case constant in this tree). The first attempt
  (unconditional set_eeprom SKIP, fw59) had broken the vendor flow —
  the TOLERATE pattern (call → warn → err=0) is the invariant: vendor
  succeeds silently, wm0 times out once and proceeds. fw60 fire:
  probe reaches phy32 + netdev with ZERO reload cycles (the 0x20001
  timeout no longer re-triggers anything); vendor pre/post-verified
  connected. **The recovery lesson**: the reload loop used to BE the
  post-fire recovery (each cycle re-read the .xz, so the vendor WM
  returned after `diskless_load unload`); with the loop killed, the
  restore modprobe is a no-op and wm0 kept running (itx left
  disconnected — recovered via the manual rmmod/modprobe cycle).
  Fire restores now rmmod the chain first. ifup remains the next
  wall (BSS/channel commands beyond the tolerance list).

- **fw61a–e (2026-12-30): ifup WORKS under wm0 — netdev UP, zero
  reload cycles, production mode.** The wall after fw60: `ip link up`
  failed with -ETIMEDOUT in 9 s, but the timeout enumeration showed
  only already-tolerated commands — the failing call was NOT a logged
  command timeout. **ftrace function_graph + funcgraph-retval
  (filter mt7925*, 49 trace lines) pinned it exactly**:
  `mt7925_add_interface → mt7925_mac_link_bss_add → DEV_INFO_UPDATE
  timeout → -110 → open failed` (start itself returned 0 — its
  commands were tolerated). Fixes, each vendor-verified: fw61d
  tolerates the bss_add failure at the add_interface call site
  (warn + ret=0); the fw61 enumeration then surfaced two more ifup
  commands (BSS_INFO_UPDATE 0x20002, EDCA_UPDATE 0x20004); fw61e grew
  the parse_response skip list to 14 WM-domain commands (STA_REC,
  TXPOWER, SET_POWER_LIMIT, POWER_CTRL, HIF_CTRL, RX_HDR_TRANS added
  predictively; PATCH_SEM/FINISH stay out — the patch answers those).
  The `wm0_diag` param (0644, default 0) keeps the fw61 enumeration
  mode available (skip-all-resets + the timeout log = command-surface
  enumeration = the FW-1 responder spec). **fw61e production result:
  probe → phy + netdev → ifup → netdev UP (NO-CARRIER; the radio stays
  dead until a WM responder exists) in ~21 s, zero reload cycles.**
  Capture + restore + vendor flow all verified healthy.

- **fw62–fw64 (2026-12-30): the command-transport observer — the
  patch touches NOTHING monitorable during a command storm.** w1700k
  pins the MT7996 transport (patch forwards host commands to the WM by
  s2d_index over CCIF mailboxes, peer1 0x7c019000 / peer3 0x820a1000,
  48 channels, wa2wm ISR), so wm0 v60/v61 grew a diff-monitor: 26
  words (fw62), then 366 (fw63: FULL CCIF peer blocks, the ULM2 RX2/RX3
  rings + payload head/tail + TX6 descriptors, SW_DEF/FW_STATE, the
  SYSRAM/probe mailboxes) + the full mip word, ~4-7 ms passes, ring
  log at 0x00414000. **fw62 result (26 words, 11328 passes over the
  fw61e probe+ifup storm): ZERO changes; MSIP edges = 1 (boot).**
  fw63 froze at pass 0 — NOT a bus hang: the v61 edit left `prev`
  sized 26 against MON's 366 (runtime OOB panic on bare metal — the
  fw64 stamp build (st[93]/[94]/[95]) both fixed the size and would
  have localized a hang; 4568 passes clean, total=1). **fw64 full
  storm (366 words, 11200 passes, probe + ifup): the ONLY logged
  change = mip 0x0→0x8 (the boot-time MSIP edge).** The patch writes
  no CCIF mailbox word, no ULM2 ring/payload/descriptor word, no
  SW_DEF word, no SYSRAM/probe-mailbox word while DEV_INFO/BSS_INFO/
  EDCA/BAND_CONFIG commands time out. The command transport (or the
  WM-ready gate) lives somewhere else: patch-private sec-1 (0xe0020000,
  224 KiB, undumped), the CONN_INFRA DIC mailboxes / semaphores
  (0x7c000xxx — host-visible, never diffed under vendor), TOP_MISC
  FW_STATE (0x80020000 domain), or the mechanism is register-space
  (0x83xxxxx). Next: vendor-side register-window scan (fw65) +
  patch sec-1 RE.

- **fw65 (2026-12-30): the vendor-side register-window scan — no
  transport, only counters.** Read-only, vendor RUNNING: TOP_MISC_OFF/ON
  (0x0b0000-0x0cffff), the CONN window (0x0e0000-0x0e0fff, incl.
  MT_CONN_ON_MISC/FW_STATE), CONN_INFRA2 (0x0f0000-0x0fffff, the DIC
  mailboxes/semaphores) — 50176 words pre/post across a rescan+ping
  burst: **9 changed words, all free-running counters/status bits**
  (0x0bef18, 0x0c1104, 0x0c6200-08, 0x0c6f18, 0x0e0a00/08, 0x0fea04).
  No mailbox or handshake structure. Combined with fw51 (SYSRAM+pool
  static) and fw62-64 (wm0 monitor static): the WM→patch command
  transport is in none of the host-visible memory/register windows.
  Remaining candidates: patch-private sec-1 (0xe0020000, 224 KiB,
  undumped), deep-ULM2 state the patch READS (writes invisible to the
  monitor), or an internal WM-alive gate. The two-fire ULM2 footprint
  diff (wm0-after-wm0 vs wm0-after-vendor dumps of the same regions —
  ULM2 survives warm resets) is the designed next probe.

- **fw66–fw67 (2026-12-30): the export fallback prototype WORKS —
  the ping-pong triple-buffer exporter streams ~0.8 MB/s under wm0;
  the mailbox handshake died at the root (host SYSRAM writes do not
  stick).** fw66 built the mailbox design (host writes a request
  counter to the probe mailbox 0x00404020, wm0 captures + acks
  0x00404024) — **all 60 chunks timed out: wm0 never saw a single
  write**. Root cause: host writes to SYSRAM do not stick (exp27's
  "the window is read-only on the write side", re-confirmed — the
  module docs even reserve a dead test slot for exactly this
  question). fw67 (v64) went WM-autonomous instead: one bounded
  capture per heartbeat pass, the three proven 4 KiB regions cycling
  k=0→1→2→0 (all below the living block — the fw14 k=3+ rule), the
  per-chunk grant dance (GRANT_B held for the engine, released for
  the host — granted banks freeze host reads AND drop wm0 stores, so
  the ST signals land after release), ST signaling (st[110] counter,
  st[113] region). The host polls st[110] and reads region k at
  0x094000 + k*0x1000; the ~4 ms pass spin is the host-read gap.
  **Result: ~200 chunks/s ≈ 0.8 MB/s sustained (counter 4090→4831
  in 3.6 s; 4090 chunks in the first 22 s), frozen-skips = 0, all
  completion flags ok=1.** Content: DC-idle-marker class (mean I/Q
  ≈ -47/-63, the known pedestal — live RF still awaits tuning);
  chunks 1-2 (k=0/1) carry clean 14-bit IQ packing (zero dirty spare
  bits), **chunk 3 (k=2) shows 498/1024 words with spare-bit garbage
  — a k=2-region content anomaly banked for follow-up** (stale
  fw14-25-era gain-capture residue or the CR9=0x7fc coverage). The
  prototype proves the plumbing: capture → region → host read → IQ
  decode, lossless (counter+region protocol), at a measured rate.

- **fw68 (2026-12-30): the two-fire ULM2 footprint diff — STATIC
  across vendor boots; sec-1 readable and stable.** v65 dump
  observer: fire B (wm0 after vendor boot N) + fire A2 (wm0 after
  vendor boot N+1, same image — wm0's own writes cancel), three ULM2
  pages (0x02200000 base / 0x02210000 adapter / 0x0226c000 rings)
  readback-verified to 0x00414000 (mism=0 both fires, 3080 words).
  **Result: 0/3072 words changed B-vs-A2** — the vendor WM rewrites
  NOTHING on those pages between boots (no handshake/counter words
  there; the only delta = the three never-written header words 5-7 =
  stale capture residue). The vendor's live per-boot state is the
  SW_DEF block alone (fw68a-vs-c SYSRAM diff: swdef 242/256 words
  change in the fw33/34 bit-flip family, mb 0/256, s8 0/320). The
  sec-1 probe (4 words each at 0xe0020000/0xe0028000/0xe0037ff0):
  **readable, no bus hang (st[96]=75), identical across both fires**
  — the 224 KiB patch section 1 is wm0-readable for the first time;
  the probe words decode as compressed-instruction pairs (code-like).

- **fw69 (2026-12-30): the patch-code constant scanner — sec-0 =
  IRQ/reset machinery (no transport); sec-1 code-like with the ONLY
  ULM2 reference in either section.** v66: in-register sweep of
  sec-0 (0x00900000-0x00915fff) + sec-1 (0xe0020000-0xe0037fff),
  47104 words, full coverage, 32 hits: 18 lui transport constants
  (CCIF peers, SW_DEF, WFDMA view, mailboxes, CIRQ/assert, PDA, DMA,
  ULM2 bases) + system-CSR words. **sec-0 (4 hits, all decoded
  offline from the exp28 3-pass dump — runtime = exp28 + 0x876000):**
  (1) 0x009014e4 reads **HOST_INT_STA** (0x7c024200 =
  MT_UWFDMA0(0x200), the host WFDMA interrupt status, MCU view) →
  log call (a0 = 0x0090c4ac, string table) → **arms 0x89050100/
  0x89050200 bit0** — the arm side of the very registers the live IRQ
  handlers RMW-clear (fw52-58), completing the arm/clear pair;
  (2) 0x009024b8 writes -1 to the mirror pair [0x8105010c] AND
  [0x8901810c] (mask-all, same offset two blocks) then pokes the
  0x70025 block; (3) 0x00902920 `csrwi mie,0` + depth-counter bump =
  critical-section entry; (4) 0x00902cfa pulses [0x89018108] bit5
  (set→clear = hardware strobe) after three ROM calls — a
  reset/trigger sequence. No mailbox/transport constant among the 18
  in sec-0; the absence of ULM2 lui hits there is explained by the
  patch's gp-relative addressing (lwgp/swgp dominate). **sec-1 (28
  hits): 16× lui 0xe0020 + 11× lui 0xe0021 (self-referential address
  building, dense 12-byte-spaced cluster at 0xe00209d4-0xe00209f8) +
  1× lui 0x02200 @ 0xe0030b3c — the only ULM2-base reference in
  either section: sec-1 code touches ULM2 0x02200xxx = the prime
  command-path candidate.** Bonus: the exp28 chunks are three passes
  of the same 24 KiB; runtime 0x00901e00-0x00902000 is
  pass-dependent (still-encrypted region — the static-RE wall holds
  there); one pass shows a register-block table (0x89018000/0x89018100,
  0x89050000/090/100/1fc/300). Next (fw70): dump the three sec-1 hit
  windows (0xe0020000 / 0xe0020800 / 0xe0030800) and decode the ULM2
  reference = the FW-1 SERVICE "command location" RE step.

- **fw70 (2026-12-30): sec-1 IDENTIFIED — the SCIF UART command
  channel; the fw62-65 blindness is EXPLAINED (serial register-space
  link, not memory).** v67 dumped the three sec-1 hit windows
  (0xe0030800 / 0xe0020800 / 0xe0020000; 1018-1024/1024 nonzero,
  mism=0, no hang). The head page is a string table:
  `"%s()\n"`, **`"Feature_Patch_init"`, `"Feature_Function_Pointer_
  Update"`, `"patch/common/cacheable/sys_patch_common_scif_uart.c"`**
  — sec-1 = the **SCIF UART feature module**, init logging its own
  names via a ROM printf-style API. The strings carry the full packet
  protocol: `Tx/Rx: cmd[%x] seq[%x] crc[%x] src[%x] dst[%x] msg[%x]`,
  TX/RX queues (`tx queue_full`, `Tx pending`), **power coordination
  (`dropping slp cmd`, `ignore cmd_wake`)**, retry/timeout
  (`tx/ack timeout`, `idle timeout`, `rx retry limit exceed`), seq
  checks (`seq: exp[%d] rel[%d]`), an RX callback (`rxcb`), and an
  `anti-poking timer`. Register map decoded from the code:
  **0x7c08f02c = irqmsk, 0x7c08f054 = TX FIFO portal** (a 256-
  iteration loop pushes an array word-by-word to the fixed offset),
  **0x7c08f05c = status**, **0x7c08e010 = MCR** (the workaround log
  names it), **0x7c05b150 = ctl_state** (scif reset() reads it),
  **0x70013014 bit9 = "otherOn" = the LINK PEER's power state**,
  0xe00264fc = the local SCIF state word. The e0030800 page = a
  256-iteration memory-op engine calling ROM API slots (gp-table
  thunks at ROM 0x843634-0x84363e = `lwgp a5,[gp-0x26xx]; c.jalr
  a5`) with op selectors 0/2/0x10/0x11/0x115/0x116 over addresses
  0x80000000 / 0x82000000 / 0x02200000 (ULM2) / 0xC4BEF41C, plus
  blocks 0x09fa4000 / 0x40040000 / 0x40fbc000. The dense e00209d4
  cluster = gp-relative function-pointer registration (sec-1
  registering its own handlers). **FW-1 synthesis: fw23's MSIP
  (patch asserts at boot) = the SIGNAL; SCIF = the PAYLOAD channel —
  fw0s's "MCU→WM command delivery = MSIP" + fw62-65's memory
  blindness + fw70's serial link = one mechanism. The FW-1 responder
  must speak SCIF packets (cmd/seq/crc/src/dst/msg).** Next (fw71):
  wm0 SCIF register snapshots ×3 bracketing the driver storm — prove
  WM-core readability of 0x7c08e/f000 and capture the patch's SCIF
  state (idle/timeout/reset behavior when the WM side stays silent).

- **fw71 (2026-12-30): SCIF snapshots — WM-core readability PROVEN,
  SCIF state static under wm0.** v68 snapshots five blocks three
  times (S1 after 1<<24, S2/S3 after 1<<25 each): B0 0x7c08f000 64w
  (skip 0x50–0x5c = RX-pop/TX-portal read hazard, placeholder
  0xDE7900xx), B1 0x7c08e000 64w, B2 0x7c05b100 64w, B3 0x70013000
  32w, B4 0xe00264c0 32w; 256w/snapshot + 8-word header at 0x414000
  (host 0x94000, magic 0xDE793000, gen 0x420068, mismatch=0,
  st[96]=74, st[100]=4). **No hang, mism=0 — the WM core reads the
  SCIF blocks cleanly; S1/S2/S3 are word-for-word identical (0
  changes across 256 words), so the patch's SCIF state does not
  advance/time out while the WM side stays silent.**
  - B0 0x7c08f000: **two identical 32-word mirror copies**
    (0x7c08f000–0x7c08f07c == 0x7c08f080–0x7c08f0fc); 30 nonzero
    words, e.g. +0x00=0x34, +0x04=1, +0x10=0x3f003f, +0x18=0x10001000,
    +0x34=0x401, +0x64=0x4441, +0x70=0x00ff00ff.
  - B1 0x7c08e000: 16 nonzero (+0x08=0xc1, +0x0c=3, +0x14=0x60,
    +0x18=0xc0, +0x1c=0x5f, +0x24=3, +0x28=0x37, +0x2c=0x1b,
    +0x38=0xd, +0x3c=0xf, +0x40=0xdb, +0x44=1, +0x50=0x14,
    +0x54=0x55, +0x5c=0xf7, +0x60=3).
  - B2 0x7c05b100: 11 nonzero (+0x04=0x30, +0x08=1, +0x20=0x15,
    +0x28=0x40404005, +0x2c=0x404040, +0x30=0x40, +0x38=0x3e360000,
    +0x44=0xc1100133, +0x48=0x101, +0x58=+0x5c=0x000a000b);
    ctl_state 0x7c05b150 = 0.
  - B3 0x70013000: 0x70013000=1, +0x10=0x74080800,
    **0x70013014=0x300 (bit9 "otherOn" SET)**, +0x24=0x94db,
    +0x30=1. B4 0xe00264c0 block = all zero (the patch's local
    SCIF state word 0xe00264fc = 0). Next: decode the SCIF state
    machine/RX path from the already-dumped sec-1 pages, then design
    the TX experiment — still offline until the next fire window.

- **fw73 (2026-12-30): SCIF protocol decoded offline (TX half).** From
  the fw71 sec-1 pages (`0xe0020000-0xe00217ff`) the SCIF UART wire
  format is now fully specified in `docs/protocol.md` §8 and coded in
  `firmware/proto/src/scif.rs`: 16-byte header (`0x44` magic, u16 time,
  u16 len=7, u16 cmd, u16 seq, u16 crc, src/dst/msg), the non-reflected
  CRC16 from `0xe0021318` (seed `0xffff`, check `0x7584`), API ids 0–7
  (seq source split: 0/1/3/5/7 counter `+0x270`, 2/4/6 signed `+0x18`;
  API 2 = cmd_wake, API 4 = SLP ack, API 5 = payload chunks), the
  21-slot/28-byte queue at `0xe00264fc`, and the state machine
  (`0xe00215ac`: states 2/3/6) + TX engine/callback flow (FIFO portal
  `0x7c08f054`, free-space `0x7c08f048[23:16]`, MCR workaround
  `0x7c08e010`, ctl_state `0x7c05b150 == 2`). Init/hook flow also
  decoded: feature dispatcher `0xe0020a9e` (api 0 =
  `_scif_init_internal` `0xe002099c`, api 2 → gp-0x12464, api 3 →
  gp-0x12460), gp hooks (gp-0x122fc → patch FIFO writer `0xe00200b0`,
  gp-0x122e4 → LISR logger `0xe002015e`), and the three timer callbacks
  (`0xe00264e4` idle, `0x4e8` tx/ack, `0x4ec` read state) dispatched by
  `0xe0020c08`. **The patch init never runs under wm0** (fw71 B4 all
  zero) — the silent SCIF link under wm0 is explained. The RX parser at
  `0xe0021800+` remains undumped (only its log strings are visible);
  `validate_rx()` in `scif.rs` models the header/CRC/seq checks. Next:
  dump the RX page and design the first SCIF TX experiment for a later
  fire window.

- **fw101/fw102 (2026-12-31, FIRED): vendor-service delegation
  (wm0 v96/v97).** The ROM trap entry 0x80AA00's contract (save area
  0x022086AC + CSRs 0x02208698, dispatch [0x0220025C] -> ROM
  trampoline 0x80B93A -> sec-0 handler 0x901966 -> service 0x80E0CC)
  is mirrored by wm0's ecall path with a re-entrancy guard; the
  pointer-filtered delegation ENTERED the real service, which blocks
  waiting for the dormant MCU's ACK — the delivery leg ends at an
  MCU round-trip (§8.28). The ROM is AndeStar V5 mixed — use
  `tools/rom_disasm.py` (custom GP loads + EXEC.IT decode).

- **fw97-fw100 (2026-12-31, FIRED): intake call chain autopsy (wm0
  v92-v95).** The call executes: 5 M-mode ecall services attempted
  (trap ring: epc 0x807092/0x8094a6, a0 = 1/0x80a0d8/hook-slot ×3 =
  retry loop), but delivery blocks after retry exhaustion — the
  responder RX leg sits behind the monitor service boundary that
  vendor WM firmware implemented in its own ecall handler (§8.27).
  Also: the init async tail races the sections (tail poll added),
  the plant has two wipe sources, and the ecall skip-resume + mie
  banking + trap ring are now permanent handler features.

- **fw95/fw96 (2026-12-31, FIRED): live RX baseline + loopback
  verdict final (wm0 v90/v91).** fw95: the init chain re-triggers the
  ICAP capture engine — its IQ-sample DMA swept the window and
  clobbered the living block (race). fw96: 8x CR0=IDLE phase-boundary
  hardening + header self-heal = fully clean run; queue = {state 1,
  +0x20=2}; api2 hook = 0xe0022718 (RX-side init ran live);
  staging/pool zeroed; the planted test message survives idle
  (engine gated; its +12 word gets a pool-end pointer from the
  init's async tail); own TX never loops back, peer 0x300 never
  drains/answers (§8.26).

- **fw94 (2026-12-31, FIRED): PhyAction control loop mapped (wm0
  v89).** `0xe0044000` = TxFlatness/PhyAction CAL strings (ANT/TSSI/
  D0-D3, LNA/PA/FEM, eFuse gain, LinkBudget DPC/RFGC, BK/RS);
  `0xe0045000` = zero at rest; `0xe004b000` = 10-handler dispatch
  table (command counter 0xe0054f9c, `ucCmd` branch) + u16 cal-record
  streams (§8.25). 3080 words, 0 mismatches, zero traps.

- **fw93 (2026-12-30, FIRED): ULM2 CAL context mapped (wm0
  v88).** The four CAL status bytes (0x02210271-74) read {0,1,0,1} —
  what the ULM2-registered reader returns to the WM side; a
  callback-registry pointer table (ROM + sec-0 + wm0's own entry
  0x0091c000!) sits at 0x02210240/0x02210500-0x02210550; ULM2
  0x02210000-0x022105ff is dense active memory (§8.24). 1544 words,
  0 mismatches, zero traps.

- **fw91/fw92 (2026-12-30, FIRED): the patch area = the MT6639 PHY
  CALIBRATION subsystem (wm0 v86/v87).** All three pages dumped
  readback-verified (0xe004xxxx/0xe005xxxx WM-readable):
  `0xe0043000` = hal_cal_flow/hal_cal_manu strings (eFuse, CAL_VER,
  backup cal data, DPD/EPA gain, trace loss, TX downlink protection,
  cal function names); `0xe0043c18` = {4 ULM2 pointers + status
  pointer}; `0xe0055000` = cal status (0x00115577 sync-like,
  0x08xx22xx record table, flag 0xe0054b6e=1). fw91's st clobber was
  a block-replacement leftover tail (fw92 refire fully clean, §8.23).
  The RF control plane for IQ SDR is located.

- **fw90 (2026-12-30, FIRED): RX static + TX FIFO holds the frame +
  the registered MCU functions identified (wm0 v85).** The portal
  write counted (+12 bytes, +4-word quirk reproduced); `0x7c08f054`
  reads back our frame's last word (held, no peer drains); three
  observation time points word-for-word static (no loopback). Both
  dumped pages (0xe0029000/0xe002a000, 100% nonzero code) decode as
  **PHY/DFE config + status accessors**: gp-slot stubs, a 5-entry
  config table reader at `0xe0043c18`, and a status-block readout
  (`0xe0055xxx`) + DFE/PHY poke (`0x830ad400`) — the WM→MCU RF
  command surface (§8.22). Done-magic collateral lesson recorded
  (avoid `0x004150xx`/st[121]).

- **fw88/fw89 (2026-12-30, FIRED): the wm0-driven SCIF TX
  primitive is LIVE (wm0 v83/v84).** fw87's engine main path hangs on
  flow control (patch FIFO writer waits for free space, peer dormant);
  its reload storm reset the SCIF block, which fw88 saw (writes held,
  not counted) and fw89 saw recovered (vendor restore re-inits the
  block; fw88's held bytes flushed late-counted: f078 52→64 + magic
  latch). fw89's own 3-word direct portal write counted immediately:
  **f078 +12 bytes, f058 0→4** (counting quirk), clean dump, zero
  traps, wm0 alive. The direct portal write is the responder's TX
  path; the engine's progress/timer layer stays parked (§8.21).

- **fw86 (2026-12-30, FIRED): stability probe — CLEAN (wm0
  v81).** The fw84/85 garbage was a transient capture-DMA
  disturbance: gentle delayed probing at four checkpoints is perfectly
  clean (queue=1 stable, slot store landed mism=0, living-block/.bss
  self-tests correct, done magic intact, zero traps, wm0 alive).
  New finding: **the TX engine early-returned — f058=0 at every
  checkpoint (no FIFO push)**; fw87 targets the engine's
  early-return preconditions (ctl_state / TX idx / free space / lock)
  after an offline RE of `0xe0020f04` (§8.20).

- **fw84/fw85 (2026-12-30, FIRED): first responder transaction —
  the engine call completes, readback corrupted (wm0 v79/v80).** The
  TX-engine call `0xe0020f04` ran to completion (st[96]=144/147, zero
  traps, wm0 alive) after silent init re-verified (4/4 slots, queue
  state 1) and a correctly-logged manual slot write. But post-init
  register reads and all post-engine words return the f32-range
  [1.4,1.9] 0x3fcx3fxx pattern — identical across two passes (re-disarm
  + rewrite). Candidates: broken read path / active writer / window DMA
  sweep; fw86's four-checkpoint interleaved stability reads separate
  them (§8.19).

- **fw83 (2026-12-30, FIRED): silent init fully verified (wm0
  v78).** Post-call ICAP disarm (CR0=IDLE, write-safe post-init) kept
  the dump clean: queue state 1 stable, **ctl_state 2** (TX-engine
  gate), all four hook slots = predicted sec-1 addresses, logger/
  notify/pointer untouched, notify ring reset by the hardware-init
  hooks (benign), zero traps, wm0 alive. The SCIF protocol stack is
  now callable as a library from open firmware; fw84 stages the first
  responder transaction (manual slot + TX-engine call) (§8.18).

- **fw81/fw82 (2026-12-30, FIRED): SILENT INIT WORKS (wm0 v76/v77).**
  fw81's hardening derailed the call (no return, no trap — gp-timer
  pre-zero suspect). fw82 (fw79's returning context + notify no-op
  `0x80eb6e` + pointer scratch `0xe0027368`): **call returned, all four
  hook slots = predicted sec-1 addresses, queue state 1 clean, ring idx
  unchanged**. The window's 0x3fcx3fxx pattern = **ICAP capture-engine
  DMA samples (I/Q pairs near mid-rail DC) re-triggered by the init
  chain** — static double-read proved it; fw80's "MCU spray" theory
  retired. Strategic opening: init chain can trigger capture → wm0 +
  silent init + capture trigger = first potential open-FW IQ path
  (protocol.md §8.17).

- **fw80 (2026-12-30, FIRED): hardened patch call (wm0 v75) — the
  init NOTIFIES the MCU.** wm0 survived (CR9 heartbeat trap removed,
  HB ~235/s), before-state pristine, but the call enqueued the wake
  doorbell record (gp-0x12190 → ROM `0x81d412` ring enqueuer,
  (0x5014, 0x11111111), ring base `0x0220baf4`): the woken MCU sprays
  evolving 0x3fcx3fxx garbage over queue/timers/slots/logger/window and
  wm0's post-call flow derails (st[96] stuck at 112, no trap). Init
  also writes through the uninitialized pointer at `0xe0024038`. fw81
  will run a SILENT init (notify → ROM no-op, pointer → scratch)
  (protocol.md §8.16).

- **fw79 (2026-12-30, FIRED): THE FIRST DIRECT PATCH CALL (wm0
  v74).** gp = `0x02212800` (solved offline from the fw57 ULM2 anchor,
  §8.14) confirmed live: before-values matched the stock ROM
  predictions exactly; calling dispatcher `0xe0020a9e` api 0 overwrote
  the FIFO-writer/LISR/API3 hook slots with the predicted sec-1
  addresses (`0xe00200b0/0xe002015e/0xe0020182`) and API2 with the RX
  intake `0xe0022718`. **Patch code executes on the WM core.** Side
  effects (queue/logger/living-block corruption, wm0 trapped after the
  call) → fw80 will harden the call context (§8.15).

- **fw78 (2026-12-30, FIRED): trust-the-MCU probe (wm0 v73).** Five
  legs, 0 mismatches: init/irqmsk/bit30 = 0 diffs; TX = word counter
  0→4 + byte counter 36→52. Hazard range `0x7c08f050-57` read-safe
  (`0x55`=`0x4441` constant); irqmsk RW; `f040` bit30 RO; nothing
  consumes TX without patch code — FW-1 reframe: call patch functions
  directly (gp-base question open) (protocol.md §8.13).

- **fw78-prep (2026-12-30, offline): RX pipeline + link lifecycle
  decoded (§8.12).** `ccif_callback` (`0xe0020ae6`) identified as the
  SCIF init trigger wm0 never fires (ctl_state 2 → queue state=1);
  `scif_uart_reset` (`0xe002074e`) + queue state 4; dispatcher
  (`0xe0020a9e`) and `parse_next_packet`'s 12-byte CRC stage (sets the
  `0xe0026774` staging flag) confirmed; the fw56 ULM2 mixed pointer
  table proves WM-side dispatch into MCU sec-1 code exists
  (`0xe0022ab4` registered). proto gained the lifecycle constants.

- **fw77 (2026-12-30, FIRED): coupling test + magic-variation TX
  (wm0 v72).** Wake coupling resolved as **type-internal** (ch2-only
  strip moved exactly `0x14/0x94`; A↔A, B↔B — the four sub-blocks are
  mirrored views of two physical SCIF ports); wake registers plain RW;
  `0x7c08f078` decoded as [magic latch `0x44` | cumulative TX byte
  counter] (+16 per frame across fires; `0x45`-magic frame did not
  update the latch); `0x58/d8` per-boot TX counter; **patch SRAM fresh
  per boot, SCIF registers persist** (protocol.md §8.11). 0 mismatches,
  `st[96]=96`.

- **fw76 (2026-12-30, FIRED): SCIF per-leg isolation + RX probing
  (wm0 v71).** Answers fw75's open unknowns one variable per
  leg: full `0x7c08f000` block snapshotted after init-replication /
  wake RMW / portal TX separately (S0-S3, 64 words each), read-only
  probes of `0x7c08f070/074/078/058/048` (2 rounds; `0x7c08f074` read
  for the first time), 32x32 RX echo poll of `0x7c08f078/070`, final
  state log. 384-word dump, magic `0xDE793300`, gen `0x00480071`;
  builds clean (code 2908 B), packed 3272 B, `build/fire/fw76.sh`
  passes `sh -n` and prints per-leg diff counts. **Fired: 0 mismatches,
  `st[96]=88`** — init/wake legs produced ZERO diffs; the TX leg alone
  moved `0x7c08f058/d8: 0→0x0c` (12 = header length) and
  `0x7c08f078/f8: 4→0x44000014` (magic-byte RX latch, one-shot). SCIF
  registers persist across fires (fw75's writes were fw76's baseline) —
  the fw75 wake-coupling claim is unsubstantiated pending a
  single-channel test (protocol.md §8.11).

- **fw75 (2026-12-30, FIRED): SCIF transport experiment
  (wm0 v70).** First live attempt at the SCIF UART from open firmware:
  baseline snapshot → `_scif_init_internal` replicated with pure SRAM
  writes → wake setup (`0x7c08f014/044 |= 0xff00`, `0x7c08f05c &=
  ~0x20`) → one 16-byte API-0 frame (in-firmware CRC16, expected words
  `07123444 00000000 28ea0000 00000000`) through the `0x7c08f054`
  portal → post snapshot; 624 words readback-verified to `0x00414000`
  (magic `0xDE793200`, gen `0x00470070`), `build/fire/fw75.sh` passes
  `sh -n`. Rationale: the host HIF L2 dance is dead on MT6639, wm0 is
  the only proven path to the SCIF registers. proto gained
  `scif_build_tx_frame()` + the RX-side responder model (pool/intake/
  wf_dispatch/staging/register mirror; 31 tests). **FIRED 2026-12-30:
  all five legs completed, 0 readback mismatches** — TX portal accepted
  the frame (word counter `0x7c08f058`: 0→4), firmware CRC16 matched
  the host (`0x28ea`), wake RMW worked, queue init verified, otherOn
  set; `0x7c08f000` decoded as four coupled SCIF channels (stride 0x40,
  types A/B; protocol.md §8.10). The WM-side SCIF hardware path is
  proven without any patch code running.

- **fw74 (2026-12-30, FIRED + decoded): SCIF RX parser dump (wm0 v69)
  and the RX-side decode.** Fired after fixing the image pipeline (raw
  ELF must be packed via `tools/build_fw_image.py` — first attempt made
  the driver execute the ELF header; chip unharmed, clean vendor
  restore). Retry (packed 2472 B): `st[96]=74`, `st[100]=0x800`,
  `st[107]=0` mismatches, header `DE793100 00430069 E0021800 00000800`,
  network restored, vendor `.xz` hashes intact. Decode (protocol.md
  §8.6): RX staging buffer `0xe0026774` (u16 flag/size, 0x110 B), WF
  message pool `0xe0027368` (20 x 0x50 B, scan `0xe0022680`), RX-side
  init `0xe00227fc` repoints `gp-0x12464` (feature API-2) to message
  intake `0xe0022718` which drops all in new queue state 5
  ("resetting"), `scif_uart_wf_dispatch_scif_msg` `0xe00225de`, name
  registry `0xe002248c-0xe0022560`, register table `0xe002256c-0xa0`
  (RX FIFO family `0x7c08f070/074/078`, `0x7c08f018`, `0x7c08e068/06c`).
  proto gained the RX-side constants; the host `ScifResponder` model
  covers the TX side with 26 passing tests.

- **fw74 (2026-12-30, offline-prepared, superseded): SCIF RX parser
  dump (wm0 v69).** Replaces the fw71 register-snapshot block with an
  8 KiB readback-verified dump of sec-1 `0xe0021800-0xe00237ff` (the
  RX half beyond the fw73 TX pages) to `0x00414000` (host `0x094000`,
  magic `0xDE793100`, gen marker `0x00430069`, 8-word header + 2048
  words). Progress `st[96]=70` dumping / `74` done, `st[100]` source
  word index, `st[107]` mismatch count, `st[121]` done magic. Builds
  release (`8200` bytes < `0x3d10` budget, entry `_start`), `sh -n`
  clean on `build/fire/fw74.sh`, lint pass. **No SCIF register writes
  yet** — the TX experiment follows the RX decode. Blocked on an
  explicit fire window.

- **fw72 (driver, 2026-12-30): vendor-mode gate + 6 GHz restored.**
  No wm0 image change: `mt7925_run_firmware` now branches on the RAM
  trailer `fw_ver` — `___wm` keeps the synthetic NIC_CAPA/CLC-skip/
  fw-log-skip path, vendor takes stock NIC_CAPA → CLC → fw_log.
  Vendor mode regains Band 4 / 50 6 GHz channels, real MAC, CLC table;
  lab 6 GHz Wi-Fi association verified (6595 MHz, 320 MHz EHT, itx).
  **This is Wi-Fi connectivity only — the IQ SDR path is still
  untuned/no 6 GHz IQ (ICAP follows association, FW-1 blocks live RF).**
  Details: `kernel/mt7925e-wm0/README.md` §fw72.

  **FW-1 work items** (MT6639-specific addresses via ROM-dump RE,
  the gitignored local analysis dump `research/mt6639_rom_800000.bin`
  + `tools/rom_disasm.py`):
  1. Find the MT6639 `fwDownloadWifiStart` handler + download-event
     routine + mask/seq/entry words (ROM is the same family; the
     MT6639 FW_STATE setter/getter were found at 0x837d1c/0x837d32,
     API table slots 0x825368/0x82536c).
  2. wm0 v3: at entry, call the event routine with the pending
     FW_START (seq, status=0) → driver's FW_START wait completes.
  3. wm0 v4: command-receive loop (ring/IRQ mechanism per the
     MT6639 ROM) answering at least CHIP_CONFIG NIC_CAPA + WSYS
     fw-log so `run_firmware` completes and wiphy registers.
  4. Fallback if RE stalls: patch the driver's
     `mt76_connac_mcu_start_firmware` to `wait_resp=false`
     (mt7922-sdr's proven pattern) — trades the FW_START ack for
     proceeding; the NIC_CAPA wall then defines FW-1's scope exactly.
- **FW-1:** command subset (protocol.md §6) answered from wm0 side if
  the patch does not already cover post-load commands (CHIP_CONFIG/
  NIC_CAPA, WSYS fw-log); RE of patch section 0 command handlers first.
- **FW-2:** DFE/ICAP bring-up owned by wm0 — replace the pump's knob
  pokes with a full priming sequence; target: live RF at the tap
  (roadmap item 1 unblocked).
- **FW-3:** pool ring + WFDMA export → continuous streaming (item 2).
- **FW-4:** tuning/gain registers (item 4), wideband widths (item 5).

## Build

```sh
# host-side core
(cd firmware/proto && cargo test)

# responder firmware
cd firmware/wm0 && cargo build --release   # riscv32imac via .cargo/config.toml
# -> target/riscv32imac-unknown-none-elf/release/wm0  (ELF; linker wm0.ld @0x0091c000)
```

## Safety notes

- Vendor `.xz` files on the lab host are NEVER written (diskless overlay only;
  same discipline as the pump path).
- First fires run with the wired-SSH recovery path (enp11s0) and a
  power-cycle fallback: a responder that fails to come up leaves the
  driver polling N9_RDY until timeout — recoverable by `rmmod/modprobe`.
- The heartbeat word gives a host-visible liveness signal before any
  command handling exists.
- Trailer CRC: the driver never checks it; `proto::build` writes 0. If
  FW-0b fires show a loader-side rejection, the CRC algorithm becomes a
  RE target (MtkWifiTools in the gitignored local `research/` tree is
  the first place to look).
