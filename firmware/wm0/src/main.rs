//! wm0 — open WM-responder firmware for MT6639 (FW-2a diagnostics, v29).
//!
//! v11 (fw0w-validated): one-shot diagnostics in STRIDE-8 mailbox slots
//! (the dead slots are pair-aliased, fw0v — slot k = 0x004083c0 + 8k =
//! a distinct physical word); fw0w proved the layout: step=0x0B (loop),
//! zero traps, disarm readback IDLE, CR8=0 clean, magic fresh.
//! v12 (fw0w follow-up): the living block moves BACK to the fw0s-proven
//! marker page 0x00417740 — fw0w falsified the v11 status page (0x00415000:
//! wm0 alive and rewriting every pass, yet the host read stale stream
//! residue — that page DROPS wm0-context stores; exp255's acceptance was
//! pump/vendor-WM context). Capture flow unchanged (priming + k=0
//! capture + free-run test + early disarm). fw0w also banked: the
//! capture engine is NON-DETERMINISTIC across boots (fw0v: free-run to
//! ADDR0_END; fw0w/fw0x: stuck busy, zero beats) — window content can
//! be stale residue from an earlier boot (power reset does not clear
//! SYSRAM).
//! v13 (fw0x follow-up): RELEASE ROUTE_GRANT_B after the disarm. While
//! the grant is held ("ICAP0 owns the window") MCU stores to the window
//! DROP — only the ICAP engine writes (fw0w/fw0x: wm0 alive, living
//! block rewritten every pass, host still read stale residue; fw0s's v7
//! markers landed clean with no route primed). Releasing returns the
//! window to normal SYSRAM so the living block lands.
//! v14 (fw0z): BN_CLK0/1 = 0x01b63840 (MT7996-WM value 0x01b60000 +
//! gates + capture bit) instead of the mt7922-style 0x02003840 — tests
//! whether the missing beat-clock gates caused the engine stalls
//! (3/4 fires) / free-runs (1/4). Single variable; everything else
//! identical to v13.
//! v15 (fw10): two ROM-RE-driven changes — (1) BN_CLK0/1 back to the
//! v8-proven bit25-only 0x02000000 (the ROM RMWs these registers as
//! "keep [31:24], set bit10" — the mt7922-style low gates 0x3840 are not
//! part of the MT6639 pattern, and the full writes correlate with the
//! engine stalls); (2) the guarded MAC-clock probe (0x820e3000 |= 0x100,
//! mt7922-sdr's receive-only op) after the grant release — the old
//! "store traps" conclusion was an inference invalidated by the
//! grant-gating discovery, and the ROM's MACCLK cluster does direct
//! lw/sw RMW on 0x820e3xxx.
//! v16 (fw11): the MAC-clock op moves INTO priming (after CAPTRIG arm,
//! before TRIGGER — mt7922-sdr's position). fw10 proved the page
//! wm0-writable+readable (readback exactly 0x100) but v15 wrote it after
//! the disarm — too late to feed the engine. Single variable vs v15.
//! v17 (fw13): manual CSD gain (mt7922-sdr template, both chains,
//! digital max +31) inside priming — the fw12 noise floor (std ~11
//! counts) should scale visibly if the gain applies to the capture
//! path. Single variable vs v16.
//! v18 (fw14): 3-region gain bisection — k=0 baseline / k=1 +0x108
//! digital max / k=2 restore, one offset per fire (fw13's four-offset
//! battery produced dropouts; regions k=3+ would clobber the marker
//! page, so each fire stays at k<=2). Per-region CR9 -> st[14..16].
//! v19 (fw15): +0xc4 RXGAIN force two-sided test (k=1 min LNA=0/LPF=0,
//! k=2 max LNA=4/LPF=9). fw14 established +0x108 (AGC_RFDGC) BLANKS the
//! path and +0x108=0 restores; the fw12 noise floor is pegged at ~99.8%
//! of 14-bit FS, so min-gain should un-peg it if the force path is live.
//! v20 (fw16): +0xc4 mid-gradient FORCE_AB(1,2) / FORCE_AB(2,4) — fw15
//! proved the force path live (max widened the capture) but FORCE_AB(0,0)
//! blanks; mid values hunt the usable window (un-peg the ~99.8% FS floor).
//! v21 (fw17): long settling (2^20 spins) after the force writes — fw16
//! decoded the blank as a force-TRANSIENT (first capture after transition
//! blanks at any value; the second sequence shows the force effect).
//! v22 (fw18): CHAIN-0-ONLY force writes — fw17 killed the settling
//! theory; 0x83010000 (mt7922's chain-1) is not a CSD base on MT6639
//! (ROM dispatcher: 0x20000 spacing), so the chain-1 writes are the
//! prime blanking suspect.
//! v23 (fw19): +0xc4 force DURING PRIMING (fw13-style, +0xc4-only
//! chain-0 AB(2,4)) + single capture — fw14-18 proved mid-stream force
//! writes blank the next capture at any value/chain/settling, while
//! fw13 (priming-time force) got data. Tests whether priming-time
//! +0xc4-only is the usable gain state.
//! v24 (fw20): RATE0 m-sweep (4 regions, m=3,2,1,0) with poll-spin-count
//! timing — the bounded engine makes the relative rate law measurable
//! again (the pump-era OP_PCOUNT saw a two-level {m3,m2} vs {m1,m0}
//! split, not the MT7996 8:4:2:1 law). No CSD writes (pure sweep).
//! v25 (fw21): POOL-mode capture per the cap_route.h recipe (+0x28[0]=1
//! alone, no grant bit) — GRANT_B=0, WPATH bit0 (pool) instead of bit10
//! (window). Single bounded capture; the fire script reads the ICAP0 pool
//! buffer at host 0x070000 (= MCU 0xe0400000) to validate the FW-3
//! pool-landing path. Pool mode also lifts the window grant gating.
//! v26 (fw22): 64->128 packer (CR10 bit16) in WINDOW mode — packs path
//! 0's t..t+3 into w0..w3, so the odd (path-1) region gets path-0 data
//! (was zero) and each beat carries 4 samples (2x density). Tests the
//! iq_format.h packer mechanism + the odd-region resolution.
//! v27 (fw23): FW-1 MSIP observation — unmask machine software
//! interrupts (mie MSIE) before the heartbeat loop; the trap handler
//! masks mie first (clean park) and records cause+mepc into the mailbox.
//! An MSIP (0x80000003, the fw0r MCU->WM signal) => mailbox[4]=0xA0000003
//! and mailbox[5]=mepc; none => HB keeps ticking, mailbox[4]/[5]=0.
//! v28 (fw24): gain-amplification test — packer OFF (clean baseline),
//! k=0 baseline then +0xc4 AB(4,2) force (chain 0, LNA max) then k=2
//! capture; compare std. MSIE left masked (fw23's MSIP observation done).
//! v29 (fw25): SX tuning probe + MCU-side 0x83 READ map. Two questions:
//! (1) can wm0 READ the 0x83 space? exp254's "0x83 reads gated" was a
//! HOST-side (BAR0) result; mt7922-sdr's sdr_mcu_op pure-read (clear=0,
//! set=0) proves the WM MCU reads 0x83 on MT7922, and the ROM's CSD
//! field-insert service RMWs 0x830001ac. The probe reads 8 addresses
//! into mailbox slots [8..15] (controls first, unknowns last; each
//! stamped STEP_RD+i so a bus hang pinpoints the fatal address).
//! (2) does the w1700k SX0_FREQ_KHZ record (0x8300fc00, band-0 chain-0,
//! "storage, not control" per phy.h — but the only public synth handle)
//! tune the LO when written? Sequence: k=0 baseline, write 2437000 kHz
//! (ch6) + readback st[17], k=1 capture, write 5180000 (ch36) + readback
//! st[18], k=2 capture, restore 0 + readback st[19]. Packer ON (CR10
//! bit16) so the odd region k=1 carries path-0 data (fw22); m=3, spins
//! ~157 expected. Compare std(k0)/std(k1)/std(k2): a change beyond the
//! boot spread => the SX write moved the LO; readbacks discriminate
//! write-landed vs read-gated. MSIE stays masked.
//! v30 (fw26): read-map sweep + MSIP resume proof. fw25 unlocked
//! MCU-side 0x83 reads — this fire maps the synth-adjacent space: 38
//! reads (controls, w1700k-documented RFINTF offsets, three speculative
//! mt7922 A-die mirrors at +0x7184/+0x7c04/+0x7c68, SX chain-0
//! 0xfc00..0x3c, SX chain-1 0x8301fc00..0x1c READ-only) into living
//! block st[20..57], per-read progress st[58] (hang => fatal index).
//! Plus: one k=0 baseline capture (packer ON, m=3 — same config as
//! fw25's k=0) to test whether fw25's clipped/bimodal state was
//! transient; and MSIE unmasked after the sweep so fw23's boot-pending
//! MSIP traps into the NEW handler: interrupts record the full context
//! (mcause/mepc/mscratch/a0-a3 -> st[59..65], count st[66]) and MRET-
//! resume (the FW-1 "park vs resume" answer); exceptions still park.
//! v31 (fw27): SELF-MSIP — fw26's boot had no MSIP (the assertion is
//! intermittent/MCU-driven), so the record+resume path stayed dormant.
//! v31 self-asserts mip.msip (csrrs, bit 3) before unmasking MSIE: if
//! the WM core's MSIP is software-writable, the trap is deterministic —
//! st[66]=1 + st[59]=0x80000003 + HB still advancing = the FW-1
//! park-vs-resume answer on silicon; st[66]=0 = MSIP is MCU-only
//! (software writes ignored), and command-location RE stays the path.
//! v32 (fw28): register-preserving handler — the fw27 crash chain's
//! fix. _start sets sp = _stack_top (wm0.ld's 4 KiB .stack above .bss)
//! BEFORE installing mtvec; the handler saves x1-x31 sp-relative
//! (-4..-124; sp self-saved by `sw sp, -8(sp)` — below sp is free
//! stack per the ABI) as its FIRST act, reads the interrupted a0-a3
//! from the SAVE AREA (v31's `mv` capture self-clobbered when the
//! compiler allocated the CSR outputs to a0/a1 — fw27's record had
//! a0=mepc, a1=mcause exactly), records, and on the interrupt path
//! RESTORES all registers (sp LAST) before mret. The resumed heartbeat
//! keeps its LICM-hoisted &HB address (x11) intact — pass 2's HB load
//! survives. Disassembly check: the handler must allocate NO compiler
//! frame (a frame at [sp-N, sp) would collide with the save area).
//! Expected fw28: st[66]=1, st[59]=0x80000003, HB ADVANCING across
//! reads (loop runs freely = safe resume proven), st[62..65] = true
//! a0-a3 (no longer aliased to mepc/mcause).
//! v33 (fw29): deterministic handler test — fw28 ran v32 clean but
//! produced NO trap (st[66]=0, HB advancing, handler dormant):
//! mip.msip software-writes are a no-op on this core and fw27's MSIP
//! was the MCU's intermittent assertion. Exceptions trap regardless of
//! mie/mstatus, so v33 tests the handler deterministically: (1) mip
//! writability probe (self-assert + readback -> st[15], bit3); (2)
//! deliberate one-shot load fault at 0x89020068 (the established
//! trapping TIMER page) with TEST_ARM set — the handler records it
//! (st[59..66] + duplicate st[17]/st[18]), FIXES UP mepc to the saved
//! ra (deliberate_fault's return point), restores and mrets; st[16] =
//! 0xFA927AA1 is written only if the resume landed; (3) MSIE unmask —
//! if mip is writable, part 1's assert is pending and the interrupt
//! path fires too (st[66] -> 2). Expected: st[16]=marker, st[66]>=1,
//! st[17]=5 (load fault), HB advancing across reads = the full
//! save->record->fixup->restore->mret->resume path proven.
//! v34 (fw30): the deliberate trap becomes an ILLEGAL INSTRUCTION
//! (lw with reserved funct3=7 => cause 2, guaranteed regardless of the
//! address map). fw29's TIMER-page load (0x89020068) did NOT trap on
//! the WM core (st[66]=0, st[15]=0: the call returned normally, AND
//! mip.msip is software-read-only — fw27's MSIP was the MCU's
//! intermittent assertion, confound resolved). NOT ebreak: a debug
//! module with dcsr.ebreakm=1 could route it to debug-mode HALT (core
//! dead => the fire's restore can't reload the WM => itx WiFi lost);
//! illegal instructions never route to debug mode. Expected fw30:
//! st[16]=0xFA927AA1 (resume landed), st[17]=2 (illegal instruction),
//! st[18]=epc in deliberate_fault, st[66]>=1, HB advancing.
//! v35 (fw31): fw30's trap never fired — the compiler DELETED the call
//! to deliberate_fault (`nomem` + no outputs = side-effect-free-looking
//! asm; disassembly: zero `jal ra` in _start, the marker was written by
//! the normal return). Fix: drop `nomem` (the asm may touch memory =>
//! the call is kept; verified in the disassembly before firing).
//! v36 (fw32): FW-1 command-location probe + TIMER rate lead. After
//! the 0x83 sweep, a READ-ONLY probe of the mcu_irq.h-documented
//! MT7996 interrupt/mailbox map (CIRQ 0x89010040/80/90/c0/d8,
//! DBGIF_SW_IRQ 0x8905009c, WF_SW_DEF 0x00401400+, mt7922-sdr mailbox
//! 0x00407c00+, CCIF 0x7c019000/0x820a1000, ULM2 IRQ-desc 0x022086dc/
//! 0x0220877c/0x02208780, DMA descs 0x0223fd40) -> st[71..95], and
//! TIMER 0x89020068 x3 with 2^20 spins between -> st[68..70]
//! (monotonic => counter => absolute-rate timebase). Progress st[96]
//! (1..3 TIMER, 11+i probe, 99 done), magic st[97]. fw26 proved the
//! MT7996 map applies to MT6639's 0x83 space; fw25/fw29 proved MCU-side
//! reads + the 0x89 space are readable. If the MCU wrote a command
//! before asserting MSIP, residuals show here.
//! v37 (fw33): RISK-ORDERED probe — fw32 hung the core on the FIRST
//! 0x89 access (TIMER read: st[96]=1, no trap record => bus stall;
//! fw29's single 0x89 read had worked => the 0x89 domain's
//! accessibility is BOOT-DEPENDENT, clock-gating suspect). v37 probes
//! the 18 SAFE-space addresses first (0x004 SYSRAM / 0x7c / 0x82 /
//! 0x022 ULM2 — all proven readable), then the 7 0x89 probes (CIRQ/
//! DBGIF/ASSERT), then the 3 TIMER reads LAST. Progress st[96]:
//! 11+i safe, 31+j 0x89, 41..43 TIMER, 99 done; safe -> st[71..88],
//! 0x89 -> st[89..95], TIMER -> st[68..70]. A hang now costs only the
//! reads after the fatal index.
//! v38 (fw34): TIMER reads REMOVED — 0x89020068 bus-hung the core in
//! fw32 AND fw33 (st[96] frozen at 1/41, no trap record; fw29's single
//! read worked => boot/state-dependent gating, 2 of 3 hangs). The 25
//! probes now complete every boot (fw33: all 25 landed before the
//! TIMER hang). fw34's goal: cross-boot DIFF of the probe values —
//! stable => real vendor state (command-location candidates); random
//! => uninitialized SYSRAM. fw33 harvest: CIRQ SEL (0x89010040) =
//! 0x37363534 = consecutive index bytes (the MT7996 signature pattern
//! — CIRQ EXISTS on MT6639); IRQ_NUM = 0x100; IRQ5 slot (0x02208780)
//! = 0x0080eb6e (code-space pointer — the w1700k exec-primitive slot
//! structure exists); WF_SW_DEF + mailbox regions nonzero high-entropy
//! (vendor residuals or random — the diff decides); CCIF peers zero.
//! v39 (fw36): DMA0 probe, wm0 side — fw35 proved MCU_DMA0 exists at
//! 0x54000000 (host-side survey: INFO 0xBC001008, rings in reset) but
//! the host write allowlist does not cover the 0x54 window, so the
//! WM->host export path hinges on WM-core access. After MSIE unmask
//! (LAST — a hang costs only this block): 9 reads (INFO/INT_STA/
//! GLO_CFG/TX0 BASE-CNT-CIDX-DIDX/HIF_RST/MEM_DMA INFO) -> st[98..106],
//! progress st[96] = 50 (FW-1 done) / 55 (MSIE on) / 61+k / 99, magics
//! st[97] (FW-1) + st[107] (DMA0). Expected: st[98]=0xBC001008,
//! st[100]=0x1010b870, st[101..104]=0/0x200/0/0, st[106]=MEM_DMA INFO.
//! A hang at 61 => 0x54 is host-only => export closed from both sides.
//! v40 (fw37): the TX0 publish test — fw36 proved wm0 reaches DMA0,
//! so configure the MCU-side TX0 ring (RST_DTX_PTR bit0; BASE = the
//! vendor ULM2 descriptor area 0x0223fd40; CNT = 8) and publish one
//! descriptor (w0 = pool 0xe0400000, w1 hi = LS0|64, fence w,w, CIDX=1),
//! then read DIDX x3 (0->1 = consumed+delivered) + every readback
//! (BASE/CNT/CIDX/GLO_CFG/INT_STA/EXT_CTRL/RST + descriptor words).
//! Safety: MCU-side TX0 regs are a separate context from the driver's
//! host rings (fw36 saw BASE=0 at fire time). Progress st[96] 71..81,
//! magic st[121]. Known unknowns: BASE/CNT encoding, prefetch (EXT_CTRL
//! = 0) — a stalled DIDX records the state for iteration.
//! v41 (fw39): the publish target moves TX0 -> TX ring 6. fw37's TX0
//! publish stalled (engine fetched, DIDX=0, TX_BUSY=1) because TX0
//! delivers to host RX0 — which nothing configures. fw38's ring map:
//! the driver's event ring = host RX6 (MT7927_RXQ_MCU_WM=6,
//! BASE=0x0b066000, CNT=512, DIDX=7 vendor-era residue); rings pair
//! symmetrically (TX N -> RX N). v41 configures MCU TX6 (RST_DTX_PTR
//! bit6; BASE/CNT/CIDX/DIDX @ 0x54000360-36c) and publishes the same
//! descriptor (pool payload, ULM2 ring). DIDX 0->1 = EXPORT PROVEN.
//! v42 (fw40): ~4.4 s publish delay (1<<25 spins) + in-boot bracketing
//! — fw39 proved the MCU side (TX6 DIDX 0->1, TX_BUSY cleared, INT_STA
//! clean) but host RX6's DIDX=7/CIDX=6 was identical to fw38's
//! no-delivery boot, so the host-side landing needs a same-boot
//! before/after baseline: the script reads RX6 at T=2s (pre-publish)
//! and T=14s (post-publish).
//! v43 (fw42): fw41's full RX scan showed ZERO host-ring changes across
//! the publish — the TX6 descriptor consumed + DDONE-completed but
//! landed NOWHERE on the host. Two probes after the publish block:
//! (a) dump the MCU patch's own TX6 descriptor ring (0x0226cf00, the
//! patch configured BASE=0x0226cf00 CNT=0x40 pre-publish; wm0 only
//! redirected the BASE register, the memory survives) -> st[122..153]:
//! the working-descriptor format reference; (b) probe the host-RX6 MCU
//! view (0x7c024560-6c — mcu_dma.h's MT7996 "MCU view 0x7c024500" for
//! host RX0; the patch's 7 RX6 events may have arrived through this
//! view directly) -> st[155..158]. Magics st[154]/st[159].
//! v44 (fw43): the two-suspect publish. fw42's dump = the Rosetta
//! Stone: the patch's working TX6 descriptors carry w1 = 0xc0400000
//! (LOW halfword ZERO) + ULM2 payloads; ours had a dirty w1 low
//! halfword (0xc16a residue) and a pool payload — and fw41 proved the
//! publish lands in NO host RX ring despite DDONE completion. v44:
//! desc0 = pool + clean w1, desc1 = ULM2 scratch (0x0223fe00) + clean
//! w1, both published (CIDX=2); the host RX6 MCU view is read BEFORE
//! (st[157..160]) and AFTER (st[161..164]) — wm0 observes the landing
//! itself (RX6 DIDX delta = delivered count). The fw40 delay is dropped
//! (no script timing needed). Magic st[165] = view bracket.
//! v45 (fw44): fw43 REGRESSED (CIDX=2 at once + no delay -> DIDX=0,
//! TX_BUSY=1, the fw37 stall signature) — two variables changed at once.
//! v45 restores the 4.4 s delay (the MCU patch configures TX6 at T~2 s;
//! an early publish races its TX-engine init) and STAGES the publish:
//! desc0 (pool + clean w1) with CIDX=1, read DIDX; then desc1 (ULM2 +
//! clean w1) with CIDX=2, read DIDX x2. DIDX 1->2 = clean w1 and
//! staged CIDX both fine (fw43's stall was the race); 1->1 = the second
//! publish needs a re-arm; 0 = the delay or clean w1 broke consumption.
//! v46 (fw45): fw44 REGRESSED TOO (delay restored + staged, still
//! DIDX=0/TX_BUSY=1) — the delay is exonerated; the only remaining
//! delta vs the consuming fw39-41 is the w1 LOW halfword: zeroed
//! ("production format") vs nonzero ULM2 residue (0xc16a/0xc56a). The
//! production ring's CIDX was 0 — those zero-low descriptors were never
//! proven consumed. v46: single variable — explicit w1 = 0xc040c16a on
//! both descriptors, everything else identical to fw44. DIDX 1->2 =
//! the low halfword must be nonzero (engine quirk); 0 = bisect toward
//! the exact fw39 sequence (control fire).
//! v47 (fw46): fw45 stalled TOO — the low halfword is exonerated. The
//! real pattern across the six fires is w1's BIT 15: fw39-41 consumed
//! (wrote upper halfword 0x4040, bit15 CLEAR); fw43-45 stalled (wrote
//! bit15 SET: 0xc0400000 / 0xc040c16a). Bit15 = DDONE — the engine SETS
//! it on completion (the post-consume readbacks 0xc040c16a/0xc040c56a
//! are the writeback; the production dump's 0xc0400000 descriptors are
//! completed-but-never-cleared, explaining their CIDX=0). Publishing
//! with DDONE set = the engine skips the slot. v47 = four-phase
//! bisection in one fire: A = the fw40 control (bit15 clear via RMW),
//! B = +w2/w3 zero, C = +desc1/pattern, D = +staged CIDX=2; pre-reads
//! (st[166..170]) capture the patch's TX6 state, post-RST DIDX reads
//! (st[172..174]) verify each reset. A=1 confirms the DDONE hypothesis.
//! v48 (fw47): CONFIRMED — A/B/C consumed (bit15 clear), fw43-45's
//! stall was DDONE-already-set. But consumption landed in NO host ring
//! (view DIDX frozen at 7). New suspect: every fire runs with the netdev
//! DOWN — if mt76 refills RX rings only when the interface is up, host
//! RX6 has no DMA-owned descriptors. The script brings wlp10s0 up at
//! T~4 s; the delay grows to ~8.8 s so the refill precedes the publish.
//! Three attempts of the proven recipe (settling between) also settle
//! fw46's Phase D anomaly: 1->1->1 = re-publish fine; 1->0->0 = a
//! consumed phase does not re-arm.
//! fw47 result: 1->1->1 (re-publish fine; RST clears DIDX but NOT CIDX
//! — a same-value CIDX write still fires when DIDX=0), DDONE
//! writeback proven (st[155]=0xc040c57a, bit15 set post-consume), but
//! the ifup NEVER RAN — the netdev was not registered 2 s after
//! modprobe returned. v49 (fw48): the delay grows to ~17.6 s (1<<27)
//! so the script's netdev poll + ifup + refill reliably precede the
//! publish; the landing test finally runs.
//! fw48 result: the ifup can NEVER run — the probe loops on a 0x2002d
//! timeout (WM never "ready"; the netdev stays down with a random MAC)
//! and 1<<27 overshot the read window (wm0 still spinning at T~34 s,
//! st[96]=70 from the pre-delay stamp). v50 (fw49): the delay returns
//! to 1<<26; the refill lever moves host-side — the script pokes host
//! RX6's cpu_idx (0x0d4568 = 511, the driver's own refill doorbell)
//! via the extended rawbar wr allowlist, and per-attempt view DIDX
//! reads (st[178..180]) attribute any landing.
//!//! v53 (fw52): fw49/50 sealed the verdict — the TX6 delivery never
//! touches a host ring (cpu_idx poke + vendor-format descriptor refill:
//! slot diff EMPTY). fw51 (host-side observation, vendor running) then
//! proved the WM->patch interface is host-invisible: 266 events under
//! load, zero SYSRAM/pool/MCU_DMA0 movement. v53 = the ULM2 residue
//! dump observer: three pages (0x0226c000 patch ring cluster,
//! 0x0226d000 TX6 ring tail, 0x0223f000 the fw33/34 bit-flip TX0 ring
//! region) land in the free capture-window region 0x00414000 with
//! per-word readback verification (mismatch count -> st[108]). The
//! host reads the dump at 0x094000.
//!//! v54 (fw53): fw52's dump decoded — RX2/RX3/TX6 are contiguous
//! rings (40/40/64 entries; RX entries w0 = payload ptr descending
//! 0x02269700-0x0226b960, w1 = 0x40940000; TX6 = DDONE residue;
//! 0x0226d300+ / 0x0223f000 = vendor residue, pure entropy). The
//! pages move to the COMMAND PAYLOAD region (0x02269000/a000/b000):
//! the actual host commands (0x2002d loop traffic) + any patch-side
//! response staging — the WM→patch interface candidates.
//!//! v55 (fw54): fw53 found the command-payload region ZERO under wm0
//! (RX2/RX3 payload pointers = ring pre-fill, not live data) and NO
//! MSIP fires during the probe loop (st[59..66] clean, MSIE unmasked)
//! — the interface is still unfound. v55 maps the space instead of
//! blind-dumping: every 4 KiB page of patch SRAM (0x00900000-0x00915fff)
//! and ULM2 (0x02200000-0x022fffff) gets a metrics word (nonzero count
//! | pointer-like count) -> st[200..477]. Structured pages (tables /
//! adapters / mailboxes) = high pointer counts; the 0x0226c000 ring
//! page calibrates the metric (~80+ pointers expected).
//!//! v56 (fw55): fw54 died in the fw29 handler-test block — the
//! deliberate_fault word trapped this boot and the handler did not
//! recover (a new failure mode; the fault vehicle is boot-dependent
//! per fw36/37). Parts 2+3 (deliberate fault + MSIE unmask) are
//! REMOVED from the observer flow: the survey needs neither, MSIE
//! stays masked, the handler stays installed as a safety net.
//!//! v57 (fw56): fw55's survey hit — 0x02210000-0x02212fff is the
//! densest-pointer ULM2 region (the MT7996 gp/adapter analog), the
//! IRQ descriptor table sits at 0x02208000-0x02209000, and 0x0228xxxx
//! mirrors 0x0220xxxx word-for-word (+0x80000 alias). v57 dumps the
//! adapter region (3 pages, readback-verified) + probes the alias
//! (16 words, 0x02210000 vs 0x02290000 -> st[109]).
//!//! v58 (fw57): fw56 decoded the adapter region = the patch's
//! 64-byte command-buffer allocator (linked lists, back-pointers,
//! stride-4 pointer arrays) + register-config records; the +0x80000
//! alias confirmed 16/16 (ULM2 effective = 512 KiB). v58 dumps the
//! last WM->patch-interface candidates: the IRQ descriptor table
//! (0x02208000), the allocator hub (0x0220f000), and the ULM2 base
//! (0x02200000).
//!//! v59 (fw58): fw57's IRQ page decoded — a stride-0x20 dispatch
//! table with THREE live patch-code handlers (0x00901da4, 0x00901280,
//! 0x00901f0e + contexts 0x0090e020/0x0090c52c/0x0090e1c4). The
//! patch's sec-0 is DECRYPTED at runtime (0x00900000, code-like
//! structure) — the static-RE wall does not apply to the SRAM image.
//! v59 dumps the handler page + the two context pages for local
//! disassembly: where the handlers read = the WM->patch interface.
//!//! v60 (fw62): the CCIF command-transport observer. w1700k pins the
//! MT7996 transport: the patch forwards host commands to the WM by
//! s2d_index over the CCIF mailboxes (peer1 0x7c019000 / peer3
//! 0x820a1000, 48 channels, ACK +0x14, wa2wm ISR). v60 monitors 26
//! words (CCIF peers + SYSRAM mailbox + probe mailbox), diffs every
//! ~7 ms pass into a ring log at 0x00414000 (host 0x094000), counts
//! MSIP edges — watching a real command storm (fw61e driver probe +
//! ifup) to see how WM-domain commands reach the WM core.
//!//! v61 (fw63): fw62's 26-word monitor saw ZERO changes across the
//! whole command storm (11328 passes; MSIP edges = 1, boot-time) —
//! the transport is NOT the CCIF peer-block heads, the SYSRAM mailbox
//! 0x00407c00, or the probe mailbox. v61 widens the monitor to 366
//! words: FULL CCIF peer blocks (64+64 — 48 channels live past the
//! first 8 words), the ULM2 RX2/RX3 rings (64+64 — the patch's
//! command staging), the payload head/tail (32+32), the TX6
//! descriptors (16), SW_DEF/FW_STATE candidates (20), the SYSRAM +
//! probe mailboxes (10), plus the full mip word. Entry format:
//! {pass, idx, old, new}.
//! v62 (fw64): v61 FROZE at pass 0 — a baseline read bus-hung (the
//! unprobed ranges: CCIF 0x7c019020-0fc / 0x820a1020-0fc, SW_DEF
//! 0x00401440-4c; the TIMER 0x89020068 precedent). Diagnostic
//! stamps: st[94] = baseline word index (frozen at the fatal word),
//! st[93] = main-loop pass, st[95] = in-pass word index /32.
//!//! v63 (fw66): the chunked mailbox exporter — free-run+poll tears at
//! rate (pool wraps ~400 us at 40 MSps), so export = CHUNKED BOUNDED
//! captures: host writes a request to the probe mailbox (0x00404020),
//! the heartbeat loop runs one capture per request (grant dance per
//! chunk), acks 0x00404024, host reads the window. Lossless plumbing;
//! the rate law starts mattering only once tuning unlocks live RF.
//!//! v64 (fw67): fw66's mailbox handshake died at the root — host
//! writes to SYSRAM do not stick (exp27 re-confirmed: 60 writes to
//! 0x084020, wm0 never saw one). v64 = the WM-autonomous ping-pong
//! exporter: cycle the three proven 4 KiB regions (k=0/1/2, all below
//! the living block), per-chunk grant dance, ST signaling (st[110]
//! counter + st[113] region); the host polls ST and reads the region
//! at 0x094000 + k*0x1000. No host->wm0 channel; the ~4 ms spin is
//! the host-read gap.
//!//! v65 (fw68): the two-fire ULM2 footprint diff — fire B (after a
//! vendor boot) dumps 0x02200000/0x02210000/0x0226c000 readback-
//! verified to 0x00414000 (magic 0xDE792D00); fire A' (after the
//! NEXT vendor boot, same image) dumps the same pages; the diff = the
//! vendor WM's per-boot footprint = handshake/counter candidates.
//! Then the patch sec-1 probe (12 words at 0xe0020000/0xe0028000/
//! 0xe0037ff0 — first-ever reads of the 224 KiB section 1; a hang
//! costs only the probe).
//!//! v66 (fw69): fw68's verdict — the ULM2 3-page footprint is
//! byte-identical across vendor boots (0/3072); the vendor's live
//! state = the SW_DEF block (242/256 words change per boot); sec-1
//! probe words stable. v66 = the patch-code constant scanner: an
//! in-register sweep of sec-0 (0x00900000-0x00915fff) + sec-1
//! (0xe0020000-0xe0037fff) for lui transport constants (CCIF/SW_DEF/
//! MCU-view/mailboxes/CIRQ/DMA/ULM2) + system-CSR words; hits log at
//! 0x00414000 (cap 1500).
//! v67 (fw70): fw69's scanner verdict — sec-0 = IRQ/reset machinery
//! (no transport); sec-1 code-like with the ONLY ULM2-base lui in
//! either section (0xe0030b3c). v67 dumps the three sec-1 hit windows
//! (0xe0030800 / 0xe0020800 / 0xe0020000) readback-verified to
//! 0x00414000 (magic 0xDE792F00) — the FW-1 SERVICE command-location
//! RE step.
//! v68 (fw71): fw70 identified sec-1 = the SCIF UART feature — the
//! WM<->patch transport is a serial FIFO link in register space
//! (0x7c08f054 TX portal, 0x7c08f02c irqmsk, 0x7c08f05c status,
//! 0x7c08e010 MCR, 0x7c05b150 ctl_state, 0x70013014 bit9 "otherOn").
//! v68 snapshots five SCIF blocks three times (mid-storm / post-storm
//! / idle) to prove WM-core readability and capture the patch's SCIF
//! state with the WM side silent.
//! v69 (fw74): dump the sec-1 SCIF RX parser region 0xe0021800-0xe00237ff
//! (8 KiB) readback-verified to 0x00414000 (magic 0xDE793100) — fired
//! 2026-12-30 with 0 mismatches; the RX half decoded (protocol.md §8.6:
//! staging buffer 0xe0026774, msg pool 0xe0027368, RX init 0xe00227fc ->
//! intake 0xe0022718, queue state 5 = resetting).
//! v70 (fw75): the SCIF transport experiment. The host-side HIF L2 dance
//! is dead on MT6639 (quirks), so wm0 drives the SCIF UART directly:
//! baseline snapshot -> _scif_init_internal replicated with pure SRAM
//! writes -> wake setup (0x7c08f014/044 |= 0xff00, 0x7c08f05c &= ~0x20)
//! -> one 16-byte API-0 frame (CRC16 in firmware) through the TX FIFO
//! portal 0x7c08f054 -> post snapshot. Dump magic 0xDE793200, gen marker
//! 0x00470070, 624 words at 0x00414000. Fired 2026-12-30: TX path
//! proven (counter 0x7c08f058: 0->4), 0x7c08f000 = four coupled SCIF
//! channels (stride 0x40, types A/B), 0x7c08f070 = status latch.
//! v71 (fw76): per-leg isolation + RX probing. Full 0x7c08f000 block
//! (64 words) snapshotted after EACH leg — S0 baseline, S1 post
//! init-replication (pure SRAM), S2 post wake RMW, S3 post portal TX —
//! isolating which action causes the +0x30/+0x38 (0x7c08f070/f8)
//! status reactions; then read-only probes of 0x7c08f070/074/078/058/
//! 048 (2 rounds with delays) and a 32x32 poll of 0x7c08f078/070 for
//! an MCU-less RX echo. Magic 0xDE793300, gen 0x00480071, 384 words.
//! Fired 2026-12-30: init/wake legs = 0 diffs; TX leg alone moved
//! 0x7c08f058/d8 -> 0x0c (header-length latch) and 0x7c08f078/f8 ->
//! 0x44000014 (magic-byte RX latch); SCIF registers persist across
//! fires (fw75's writes were fw76's baseline).
//! v72 (fw77): single-channel coupling test + magic-variation TX.
//! Fired 2026-12-30: coupling is type-internal (A<->A 0x14/0x94,
//! B<->B 0x44/0xc4 = two physical SCIF ports mirrored); wake RW;
//! 0x7c08f078 = [magic latch 0x44 | cumulative TX bytes]; patch SRAM
//! fresh per boot, registers persist.
//! v73 (fw78): trust-the-MCU probe. Fired 2026-12-30: hazard range
//! read-safe (0x55=0x4441 const), irqmsk RW, f040 bit30 RO, nothing
//! consumes TX without patch code running.
//! v74 (fw79): THE FIRST DIRECT PATCH CALL — succeeded: gp = 0x02212800
//! confirmed live, three hook slots overwritten with the predicted sec-1
//! addresses, API2 = RX intake 0xe0022718. Side effects: queue/logger
//! corrupted and wm0 trapped in the heartbeat's CR9 re-read (the patch
//! init gates the 0x8002 ICAP space; mcause 5 at the CR9 load, HB
//! frozen — an infinite trap-retry loop).
//! v75 (fw80): hardened patch call. Fired 2026-12-30: wm0 SURVIVED
//! (HB ticking — the CR9 heartbeat trap fix works), but init notified
//! the MCU via the gp-0x12190 ROM ring doorbell (0x81d412, record
//! (0x5014, 0x11111111) -> ring 0x0220baf4) — the woken MCU sprayed
//! evolving 0x3fcx3fxx garbage and wm0's post-call flow derailed
//! (st[96] stuck pre-call, no trap).
//! v76 (fw81): SILENT init (notify no-op + pointer scratch) with the
//! fw80 hardening. Fired 2026-12-30: the call did NOT return (sentinel
//! 0, st[96] stuck at calling, no trap) while the heartbeat ran — and
//! the window's after-region held 0x3fcx3fxx-pattern data the call
//! never wrote: reinterpreted as ICAP capture samples (I/Q u16 pairs
//! near mid-rail DC) DMA-written by the capture engine, re-triggered by
//! the init chain. fw79's call DID return (st[96]=109, valid slot
//! readbacks) — the fw80/81 hardening (IRQ mask / extended stack /
//! gp-timer pre-zero) is the derailment suspect, the timer pre-zero
//! most of all (installer writes zero timer handles).
//! v77 (fw82): back to fw79's returning context (no irq mask, no
//! extended stack, no timer pre-zero) while keeping the two
//! silent-init pre-sets (notify slot to ROM no-op 0x80eb6e, init
//! pointer slot 0xe0024038 to pool scratch). Adds the return sentinel
//! st[95]=0xCAFE, a boot counter in st[93] (reset-loop detector) and
//! a ring-idx pre-read. Fired 2026-12-30: SILENT INIT WORKS — call
//! returned, all four slots = predicted sec-1 addresses, queue state
//! 1 clean. The window's 0x3fcx3fxx pattern = ICAP capture-engine DMA
//! samples re-triggered by the init chain (static double-read).
//! v78 (fw83): disarm the capture engine right after the call returns
//! (ICAP_CR0 = IDLE 0x400 at 0x80023090 — the boot recipe; no CR0
//! readback, post-init reads of the 0x8002 space can fault). Fired
//! 2026-12-30: silent init FULLY verified — queue state 1 stable,
//! ctl_state 2, 4/4 slots = predicted, logger/notify/ptr untouched,
//! notify ring reset by the hw-init hooks, zero traps.
//! v79 (fw84): THE FIRST RESPONDER TRANSACTION. After fw83's silent
//! init + disarm, manually write one 28-byte queue slot at 0xe0026520
//! (pending=1, progress=0, API-0 header 07123444/0/28ea0000/0, payload
//! ptr 0), then call the TX engine 0xe0020f04 with gp = 0x02212800.
//! Fired 2026-12-30: the engine call COMPLETED (st[96]=144, no trap,
//! wm0 alive) and silent init re-verified (4/4 slots, queue 1) — but
//! the TX engine call RE-TRIGGERS the capture engine, whose DMA
//! clobbered the window's post-engine reads ([32..57)). The living-
//! block clobbers (st[121]=0xe0027958 identical across fw79/82/84) are
//! deterministic patch-code writes through uninitialized pointers, not
//! DMA.
//! v80 (fw85): fw84 + a post-engine RE-DISARM (CR0=IDLE again), delay,
//! then a second-pass re-read/rewrite of the post-engine words. Fired
//! 2026-12-30: full sequence completed (st[96]=147, no traps, wm0
//! alive) but the post-init register reads and all post-engine words
//! returned the f32-range [1.4,1.9] 0x3fcx3fxx pattern IDENTICAL
//! across both passes, while the pre-init and post-init SRAM/ULM2
//! reads stayed clean — three candidates (broken read path / active
//! writer / window DMA sweep), protocol.md §8.19.
//! v81 (fw86): the separation probe. Fired 2026-12-30: CLEAN — the
//! fw84/85 garbage was a transient capture-DMA disturbance; gentle
//! delayed probing is stable everywhere (slot store landed mism=0,
//! self-tests pass, zero traps). New finding: the TX engine
//! EARLY-RETURNED (f058=0).
//! v82 (fw87): set queue state 3 + engine call. Fired 2026-12-30:
//! pre-reads clean (ctl=2, q=1, state3 3/3/3, f078=0x44000034 —
//! 36 residual + fw84's 16 direct-write bytes, perfectly accounted),
//! but the engine call HUNG in its main path (st[96] stuck at 162,
//! no trap, HB frozen, living block clobbered by patch garbage-
//! pointer writes, capture DMA sweep re-triggered). Offline RE of the
//! patch FIFO writer 0xe00200b0 (the gp-0x122fc hook the engine
//! main path calls): it reads the hardware free-space field
//! 0x7c08f048[23:16] (reads 0 always), budgets ((free-128)&0xff,
//! chunk = min(budget, len)) and can wait for space — with the peer
//! dormant the FIFO never drains: a flow-control deadlock.
//! v83 (fw88): the direct portal write. Fired 2026-12-30: the whole
//! dump CLEAN (no sweep, double-read SAME, magic intact) and silent
//! init fine (ctl=2, q=1, ring=0x23) — but the SCIF block was fully
//! reset (f048/f070/f078 all 0; fw87's hang triggered the driver's
//! recovery reloads which reset the block) and the portal write was
//! NOT counted: fw88 skipped the wake setup. fw75/77/78's counted
//! portal writes all followed the wake RMW (0x14/044 |= 0xff00,
//! 0x5c &= ~0x20) — the TX FIFO only responds when the block is
//! awake.
//! v84 (fw89): fw88 + the wake RMW before the portal write. Fired
//! 2026-12-30: THE TX PRIMITIVE IS LIVE — f078 +12 bytes (0x40->0x4c,
//! magic latch 0x44), f058 0->4 (counting quirk), clean dump, zero
//! traps. Also: fw88's held writes flush-count across fire boundaries.
//! v85 (fw90): RX-side observation + the registered-function pages.
//! Fired 2026-12-30: RX static (no peer/loopback), the TX FIFO HOLDS
//! the frame (portal 0x54 reads back the CRC word), counters +12/+4
//! reproduced, and the pages decode as PHY/DFE config+status
//! accessors (config table 0xe0043c18, status block 0xe0055xxx, DFE/
//! PHY poke 0x830ad400 — protocol.md §8.22).
//! v86 (fw91): the read-only config/status page dump. Pages
//! 0xe0043000 (the 5-entry config table at 0xe0043c18 + the format
//! string at 0xe0043a38), 0xe0054000 (the status block's low half,
//! incl. the 0xe0054b6e flag) and 0xe0055000 (its high half,
//! +0x29/+0x2b) — readback-verified, 3 x 1024 words + 8 header =
//! 3080 (the proven cap). NO init call: no patch code runs, so no
//! collateral writers. Fired 2026-12-30: all three pages dumped
//! (0xe004xxxx/0xe005xxxx ARE WM-core readable) — but a fw90 block
//! LEFTOVER tail (a cut that matched an earlier duplicate stw anchor)
//! executed after the block and clobbered st[96]/st[100]/st[121]
//! back to fw90's values plus 9 words of page 3. Removed in v87.
//! v87 (fw92): the same dump, leftover removed, fresh magic
//! 0xDE794300 / gen marker 0x00580087. Fired 2026-12-30: fully
//! clean — the patch area decoded as the MT6639 PHY calibration
//! subsystem (§8.23).
//! v88 (fw93): the ULM2 calibration-context dump. Fired 2026-12-30:
//! clean; the four CAL status bytes read {0,1,0,1}, the callback
//! registry (ROM + sec-0 + wm0's own entry) sits at 0x02210240/
//! 0x02210500-50 (§8.24).
//! v89 (fw94): the CAL DATA pages. Fired 2026-12-31: PhyAction
//! control loop mapped (§8.25) — 0xe0044000 TxFlatness/PhyAction CAL,
//! 0xe004b000 10-handler dispatch table (counter 0xe0054f9c, ucCmd
//! branch) + u16 cal-record streams, 0xe0045000 zero at rest.
//! v90 (fw95): the LIVE RX-infrastructure baseline. Fired
//! 2026-12-31: the init chain RE-TRIGGERED the ICAP capture engine —
//! its sample DMA (IQ pairs ~0x3fcx3fxx) swept the 0x00414000 window
//! AND clobbered the living block (st[3..5]/st[100]/st[107]/HB);
//! st[96] froze at 211 (init HAD returned — sentinel 0xCAFE was
//! written). One post-init CR0=IDLE write lost the race; fw89/90's
//! identical sequence won it. v91 (fw96) hardens: CR0=IDLE re-written
//! at EVERY phase boundary (pre-init, post-sentinel, post-settle,
//! between dump sections, around plant/portal/done) + a post-settle
//! header self-heal (rewrite dst[0..8) if the magic was swept). Same
//! experiment otherwise. Magic 0xDE794700, gen marker 0x005c0091,
//! 480 words. Fired 2026-12-31: fully clean (§8.26).
//! v92 (fw97): THE INTAKE CALL. Fired 2026-12-31: the init's
//! ASYNC TAIL raced the experiment — at section 3 the api2 hook slot
//! still read 0 (the tail order is pool-memset -> counters -> slot
//! write -> hook installer), the tail's pool memset WIPED the planted
//! message before the post-plant readback, and the call went to
//! address 0 (hang/runaway; the re-armed capture engine then swept
//! the window — post-call sections 90%+ IQ-score). Live region
//! 0xe0022700 confirmed = the " due to cache full:%d" string tail
//! and fw7x-identical bytes (prologue 0xe0026937 at 0xe002271a).
//! v93 (fw98): tail-aware sequencing — POLL the hook slot until it
//! lands in 0xe0022700-0xe00227ff (the tail's completion marker,
//! 64 polls x 2^22 spins), then re-disarm (the tail RE-ARMS capture),
//! settle, header self-heal, THEN pre-reads/plant/call. The call is
//! skipped (0x5A5A5A5A marker) unless the target is in range.
//! Magic 0xDE794900, gen marker 0x005e0093, 296 words. Fired
//! 2026-12-31: the tail poll WORKED (hook 0xe0022718 at poll 0,
//! target 0xe002271a chosen correctly), but the intake call trapped:
//! st[8]=0x2000000b (cause 0xb = ECALL-FROM-M), st[9]=0x30807092
//! (mepc = ROM 0x00807092) — the call chain entered a ROM service
//! routine that executes an ecall, and the handler PARKED (exceptions
//! park). ALSO: the planted message was wiped AGAIN (post-plant
//! readback all-zero) despite polls=0 — a second wipe source beyond
//! the tail's memset.
//! v94 (fw99): (a) trap_handler gains an ecall skip-resume: cause
//! 0xb records the full context (st[59..66], st[17]/st[18]) then
//! resumes at mepc+4 instead of parking — the ROM service call is
//! skipped, the patch code continues past it; (b) the block RE-PLANTS
//! entry 0 immediately before the call (the wipe raced the plant in
//! fw97/98); (c) the fire script prints st[17]/st[18]/st[59..67].
//! Magic 0xDE794A00, gen marker 0x005f0094, 296 words.
//! v95 (fw100): fw99's skips ran with mie=0 (the handler masks all
//! interrupts before the cause check) — if the resumed code waits on
//! an interrupt it never wakes (fw99 froze at the call with st[66]=5
//! skips counted). v95: (a) bank mie at trap entry, restore it on
//! the ecall skip path; (b) an 8-deep trap ring st[40..47]=epc /
//! st[48..55]=a0 records every skip (fw99 showed the LAST ecall's
//! a0 = 0x0220039c, the api2 hook slot — a ROM notify/doorbell
//! service bridge); (c) the block dumps three ROM windows
//! (0x00807000/0x00809400/0x00813D00, 64 words each) before the
//! call for offline disassembly. Magic 0xDE794D00, gen marker
//! 0x00620097, 488 words.
//! v96 (fw101): THE VENDOR-SERVICE DELEGATION. Offline RE closed the
//! loop: the ROM trap entry 0x80AA00 saves the full context to ULM2
//! (regs at 0x022086AC, mstatus/mepc/mcause/mtval at 0x02208698) and
//! dispatches via slot [0x0220025C] = ROM trampoline 0x80B93A
//! (lwgp [gp-0x12598] -> [0x02200268] = 0x00901966, the SEC-0
//! handler — fw57 live). The sec-0 handler runs the ecall-a7=0
//! service (ROM 0x80E0CC: 0x8905xxxx RMW, [0x022003E4](1) = ROM
//! 0x80D802 callback, record builds at 0x02209F85+, results to
//! 0x0220838C/0x02200DF4/[0x02209E4C]=1) — all slots verified live
//! in fw57 (lock slot 0x02200354 = 0 = no-op guard). v96: the ecall
//! path DELEGATES instead of skipping — writes the ROM save-area
//! contract, sets gp, jalr [0x0220025C], fixes mepc (ecall+4 if the
//! handler left it), restores mie/sp, then the normal register
//! restore + mret. A DELEGATING re-entrancy guard parks nested
//! ecalls (st[120] = 0xFEEDxxxx marker). The block adds section 16:
//! post-run reads of the save area (0x02208698/0x022086AC+0x18) and
//! the service-written areas (0x02209F80, slots). Magic 0xDE794D00,
//! gen marker 0x00620097, 512 words.
//! v97 (fw102): the delegation filter. fw101 proved the delegation
//! mechanism works (the service was entered) but the FIRST ecall
//! (0x807092, a0=1 — a service query, not a context pointer) was
//! delegated: the sec-0 handler passed a0=1 to ROM helper2 (0x80DE1A)
//! which dereferenced it -> LOAD ACCESS FAULT (cause 5) at 0x80DE1C
//! -> nested trap -> park. v97 delegates ONLY pointer-like a0
//! (>= 0x00400000: ROM/SYSRAM/ULM2/patch ranges); the a0=1 query
//! ecall skips as before, so the chain reaches the dispatcher's
//! retry-loop ecalls (a0 = 0x80a0d8 / the hook slot — real pointers)
//! which the sec-0 handler can process. Magic 0xDE794D00, gen
//! marker 0x00620097, 512 words.
//!//! FW_START jumps here (override address 0x0091c000, decoded from the
//! vendor region table; `.text.entry` placement is LOAD-BEARING — fw0t).
//!
//! fw0t/fw0u findings (v8/v9): wm0-native priming CAPTURES — the window
//! fills with I/Q-format constant pairs — but the ICAP engine FREE-RUNS
//! after the trigger (nobody bounds it the way the vendor WM did): it
//! writes the whole 16 KiB window (region-dependent DC constants, slow
//! analog drift), clobbering the in-window marker block, the HB page and
//! even wm0's own trap record. wm0 v9's self-healing rewrite never
//! showed → wm0 died between the captures and the loop (prime suspects:
//! the untested 0x820e3000 store or the CR8 read — both now stamped).
//!
//! v10 = pure diagnostics + one boundedness fix:
//! - **Markers/trap/stamps move to the v110 responder mailbox**
//!   (MCU 0x004083c0 = host BAR0 0x0883c0, "dead test slots" — nothing
//!   on either side touches them, exp264-proven chip-writable and
//!   rawbar-readable, and OUTSIDE the capture window 0x414000-0x417fff).
//! - **Step trace** (mb[10]) stamped BEFORE each risky op, so a trap
//!   pinpoints the dying instruction even though the trap record itself
//!   now survives in the mailbox.
//! - **Free-run test**: CR9 sampled twice around a short delay (mb[11]/
//!   mb[12]) — movement = the engine keeps strobing after the capture.
//! - **Early disarm**: CR0 = IDLE right after the capture, CR0 readback
//!   stamped (mb[13]); per-pass CR9/CR0 re-reads (mb[16]/[17]) show
//!   whether the disarm stopped the engine.
//! - **BN_CLK full write 0x02003840** (mt7922 chain-clock gates 0x3840 +
//!   capture bit) replaces the read-0-degenerate RMW (bit25 only): the
//!   pump-era bounded captures ran with the vendor WM keeping the PHY
//!   clocks alive; under wm0 the gates may be the missing boundedness.
//! - The 0x820e3000 MAC-clock write is DROPPED (fw0t: k=0/k=1 constants
//!   identical — no effect; pure trap risk).
//!
//! Build:  cargo build --release --target riscv32imac-unknown-none-elf
//!         (linker script wm0.ld; then wrap into a RAM image with
//!          tools/build_fw_image.py)

#![no_std]
#![no_main]
#![allow(static_mut_refs)]

use core::arch::asm;
use core::panic::PanicInfo;

/// MT_CONN_ON_MISC — host-visible (BAR0 0x7c space); the driver polls
/// bits [1:0] == 3 (FW_PWR_ON | FW_N9_ON, i.e. N9_RDY) for 1500 ms after
/// FW_START (mt792x_core.c). Vendor WM/patch sets this; wm0 sets it
/// itself so the stock driver believes the device is ready.
const MT_CONN_ON_MISC: *mut u32 = 0x7c06_00f0 as *mut u32;
const FW_PWR_ON: u32 = 1 << 0;
const FW_N9_ON: u32 = 1 << 1;

/// Call the ROM API FW_STATE setter at 0x837d1c (found by disassembling
/// the MT6639 ROM: `lw 0xf0(0x7c060); a0 &= 7; merge; sw` — writes the
/// low three bits of MT_CONN_ON_MISC). Registered in the ROM API pointer
/// table at 0x825368 (getter 0x837d32 at 0x82536c). The fw0d kprobe
/// trace shows the MCU acking FW_START only ~3.02 s late with wm0 —
/// the handler waits for the WM to advance FW_STATE; a direct store from
/// the N9 core may use a different bus view of the CONN aperture than
/// the ROM API uses, so call the ROM function instead (the vendor WM
/// does the same via the table). ALL caller-saved registers are declared
/// clobbered: the ROM function uses a4/a5 internally, and fw0r proved an
/// undeclared clobber misrouted a marker store.
#[inline(always)]
fn rom_fw_state_set(_value: u32) {
    // Value is fixed at 3 (FW_PWR_ON | FW_N9_ON) — hardcoded so the asm
    // block is self-contained.
    unsafe {
        // lui 0x838 + addi -740 = 0x837d1c; leaf call.
        core::arch::asm!(
            "li a0, 3",
            "lui t0, 0x838",
            "addi t0, t0, -740",
            "jalr ra, t0, 0",
            out("a0") _,
            out("ra") _,
            out("t0") _,
            out("a1") _,
            out("a2") _,
            out("a3") _,
            out("a4") _,
            out("a5") _,
            out("a6") _,
            out("a7") _,
            out("t1") _,
            out("t2") _,
            out("t3") _,
            out("t4") _,
            out("t5") _,
            out("t6") _,
            options(nostack),
        );
    }
}

/// One-shot diagnostics: the v110 responder mailbox "dead test slots"
/// (BEACON2+240..255, MCU 0x004083c0..0x004083df = host BAR0 0x0883c0),
/// OUTSIDE the capture window — the fw0t/fw0u free-run stream cannot
/// reach them. fw0v proved the slots are PAIR-ALIASED (consecutive 32-bit
/// stores land on one physical word, last-write-wins at both addresses),
/// so v11 uses STRIDE-8: slot k lives at 0x004083c0 + 8k (8 distinct
/// physical words). The trap record and step trace survive every failure
/// mode; the host reads them through the rawbar window node (allowlist
/// 0x080000-0x08ffff).
///
///   mb[0]  step trace (see STEP_* — stamped BEFORE each risky op)
///   mb[1]  CR9 after capture k=0, | 0x40000000 on poll timeout
///   mb[2]  CR9 after capture k=2 (v28/fw24 onward; | 0x40000000 timeout)
///   mb[3]  CR0 readback after the disarm write (IDLE)
///   mb[4]  trap cause | 0x20000000
///   mb[5]  trap epc    | 0x30000000
///   mb[6]  ICAP CR8 readback (band/AFE selection wm0 inherits; never
///          written — exp233)
///   mb[7]  magic 0xDE7927AA (v11; fresh-run stamp — the load-cycle power
///          reset does NOT clear SYSRAM, fw0q/fw0s)
///   mb[8]..mb[15]  fw25 (v29) read-probe slots — cleared at fresh-run
///          by v30+ (the fw26 sweep moved to living-block st[20..67])
const MB: u32 = 0x0040_83c0;

/// Living marker block: MCU 0x00417740 = host BAR0 0x097740 — the
/// fw0s-PROVEN marker page (v7's M1-M6 + generation landed clean there
/// under wm0). v11 tried the status page (0x00415000 = host 0x095000,
/// "accepted" in the pump era, exp255) and fw0w falsified it: wm0 was
/// alive (mailbox step=0x0B) and rewrote the block every pass, yet the
/// host kept reading stale stream residue — **the 0x415000 page drops
/// wm0-context stores** (page-level gating differs from 0x417740; the
/// exp255 acceptance was pump/vendor-WM context). Layout stays
/// fw0s-compatible so the old fire scripts read it unchanged:
///
///   st[0]  M1 0x10000001  _start entry (after bss zero)
///   st[1]  M2 0x10000002  after the direct RDY store
///   st[2]  M3 0x10000003  after the ROM FW_STATE setter call
///   st[3]  M4 0x10000004  after the priming sequence
///   st[4]  M5 0x10000005  after capture k=0
///   st[5]  M6 0x10000006  all stamps in, heartbeat loop running
///   st[6]  generation 0x20000027 (v18/fw36)
///   st[7]  HB counter (changing between host reads = alive)
///   st[8]  trap cause | 0x20000000 (local copy; mailbox is primary)
///   st[9]  trap epc    | 0x30000000 (local copy)
///   st[10] CR9, re-read every pass (disarm effectiveness over time)
///   st[11] CR0, re-read every pass
///   st[12] magic 0xDE7927AA
///   st[13] MAC-clock readback (v15/fw10: 0x820e3000 after the guarded
///          0x100 store — 0x100 = write+read work; 0 = reads gated or
///          the store missed; a trap instead parks in the mailbox record)
///   st[14] poll-spin count (v30/fw26: the k=0 baseline capture, packer
///          ON m=3 — ~157 expected, fw22)
///   st[15] fw29 (v33): mip readback after the self-assert (bit3=1 =>
///          mip.msip software-writable; 0 => RO — fw27's MSIP was MCU)
///   st[16] fw29 resume marker 0xFA927AA1 — written ONLY if the
///          deliberate-fault fixup resume landed in _start
///   st[17]/st[18] fw29 exception context duplicate (cause/epc) —
///          survive a later interrupt-path overwrite of st[59..65]
///   st[19] retired (fw25's SX readback; cleared at fresh-run)
///   st[20..57] fw26 (v30) 0x83 read-map sweep values (38 addresses,
///          order in the `sweep` array; controls first, SX chain-1 last)
///   st[58] sweep progress: stamped i BEFORE read i; 38 = all done;
///          a bus hang freezes it at the fatal index
///   st[59..65] trap context (v30/fw26 interrupt path): mcause, mepc,
///          mscratch, a0..a3 — v32/fw28 reads a0..a3 from the register
///          save area (true interrupted values; v31's register capture
///          self-clobbered when the CSR outputs landed on a0/a1)
///   st[66] trap count (v30/fw26+: interrupts AND armed exceptions)
///   st[67] sweep-buffer magic 0xDE7927AA (one-shot, after the sweep)
///   st[68..70] RESERVED (fw33's TIMER reads — removed in fw34/v38:
///          0x89020068 bus-hung 2 of 3 boots; cleared at fresh-run)
///   st[71..88] fw33 SAFE-space FW-1 probes (18: WF_SW_DEF, mt7922-sdr
///          mailbox, CCIF peers, ULM2 IRQ-desc/DMA — order in
///          `fw1_safe`)
///   st[89..95] fw33 0x89-space FW-1 probes (7: CIRQ SEL/MASK_CLR/
///          MASK_SET/SOFT/NUM, DBGIF_SW_IRQ, ASSERT_A — `fw1_89`)
///   st[96] probe progress (11+i FW-1 safe, 31+j FW-1 0x89, 50 FW-1
///          done, 55 MSIE on, 61+k DMA0 read k, 99 all done; a bus
///          hang freezes it at the fatal index)
///   st[97] FW-1 probe-buffer magic 0xDE7927AA (one-shot)
///   st[98..106] fw36 (v39) DMA0 probe values (INFO/INT_STA/GLO_CFG/
///          TX0 BASE/CNT/CIDX/DIDX/HIF_RST/MEM_DMA INFO)
///   st[107] fw36 DMA0-probe magic 0xDE7927AA (one-shot)
///   st[108..110] fw47 (v48) TX6 DIDX after attempts 1/2/3 of the
///          proven recipe (bit15 clear; 1->1->1 = re-publish fine,
///          1->0->0 = a consumed phase does not re-arm). v53 (fw52):
///          st[108] = the dump's readback mismatch count
///   st[111..117] readbacks: TX6 BASE/CNT/CIDX, GLO_CFG, INT_STA,
///          TX6_EXT_CTRL, RST_DTX_PTR
///   st[119]/st[120] desc0 w0/w1 final readback
///   st[121] fw37 publish magic 0xDE7927AA (one-shot); v53 (fw52):
///          the ULM2 dump magic 0xDE792800
///   st[122..153] fw42 patch TX6 descriptor dump (8 x 4 words)
///   st[154] fw42 dump magic
///   st[155]/st[156] desc0 w1 readback after attempts 1/2 (bit15 =
///          engine DDONE writeback after a consumed attempt)
///   st[157..160] host RX6 MCU view BEFORE the attempts
///   st[161..164] host RX6 MCU view AFTER the attempts (DIDX delta
///          = delivered descriptors — the landing observation)
///   st[165] view-bracket magic 0xDE7927AA (one-shot)
///   st[166..169] TX6 pre-reads (BASE/CNT/CIDX/DIDX) — the MCU patch's
///          state before wm0 touches the ring
///   st[170] GLO_CFG pre-read (bit1 = TX_BUSY before wm0's first RST?)
///   st[171] (unused — reserved)
///   st[172..174] post-RST DIDX (attempts 1/2/3) — each reset's effect
///   st[175..177] post-RST CIDX (attempts 1/2/3)
///   st[178..180] host RX6 MCU-view DIDX after attempts 1/2/3 (the
///          per-attempt landing attribution)
/// v55 (fw54) survey slots (dormant in v57 — the map is banked):
///   st[196] survey magic 0xDE792900
///   st[197] survey progress (page counter; 99 = done)
///   st[198] total nonzero words surveyed (sanity)
///   st[200..221] patch SRAM page metrics: 0x00900000 + n*0x1000,
///          word = [15:0] nonzero count | [23:16] pointer-like count
///   st[222..477] ULM2 page metrics: 0x02200000 + n*0x1000, same
///          encoding (st[222+0x6c] = the 0x0226c000 ring cluster —
///          the calibration page)
/// v68 (fw71) reuses: st[96] = 70+snapshot, st[100] = block index
///          (hang localization), st[107] = mismatch count, st[121] =
///          snapshot magic 0xDE793000; the snapshots land at
///          0x00414000 (host 0x094000, 8-word header + 3 x 256).
/// v69 (fw74) reuses: st[96] = 70 (dumping) / 74 (done), st[100] =
///          source-word progress, st[107] = mismatch count, st[121] =
///          dump magic 0xDE793100; the dump lands at 0x00414000 (host
///          0x094000, 8-word header + 2048 words from 0xe0021800).
/// v70 (fw75) reuses: st[96] = 75 start / 76 baseline / 77 init /
///          78 wake / 79 tx / 80 done, st[100] = tagged sub-step (hang
///          localization: 0x1xx f000 block, 0x2xx misc, 0x3xx queue,
///          0x4xx rxbuf, 0x5xx actions), st[107] = mismatch count,
///          st[121] = done magic 0xDE793200; the experiment log lands
///          at 0x00414000 (host 0x094000, 624 words).
/// v71 (fw76) reuses: st[96] = 81 start / 82 S0 / 83 S1 / 84 S2 /
///          85 S3 / 86 probe / 87 poll / 88 done, st[100] = word index
///          inside the current phase (snapshot word, probe slot, poll
///          index), st[107] = mismatch count, st[121] = done magic
///          0xDE793300; the log lands at 0x00414000 (host 0x094000,
///          384 words).
/// v72 (fw77) reuses: st[96] = 89 start / 90 S0 / 91 legA / 92 S1 /
///          93 legB / 94 S2 / 95 probe / 96 done, st[100] = word index
///          in the current phase, st[107] = mismatch count, st[121] =
///          done magic 0xDE793400; the log lands at 0x00414000 (host
///          0x094000, 226 words).
/// v73 (fw78) reuses: st[96] = 97 start / 98 S0 / 99 hazard / 100 S1
///          (init) / 101 S2 (irqmsk) / 102 S3 (bit30) / 103 S4 (tx) /
///          104 done, st[100] = tagged step (0x3xx hazard, 0x5xx
///          actions), st[107] = mismatch count, st[121] = done magic
///          0xDE793500; the log lands at 0x00414000 (host 0x094000,
///          400 words).
/// v74 (fw79) reuses: st[96] = 105 start / 106 slots-before read /
///          107 calling dispatcher (frozen here = trap/hang in patch
///          code) / 108 slots-after read / 109 done, st[121] = done
///          magic 0xDE793600; the log lands at 0x00414000 (host
///          0x094000, 32 words).
/// v75 (fw80) reuses: st[96] = 110 start / 111 before-reads / 112
///          calling (frozen = trap in patch code) / 113 after-reads /
///          114 delayed re-reads / 115 done, st[121] = done magic
///          0xDE793700; the log lands at 0x00414000 (host 0x094000,
///          48 words).
/// v76 (fw81) reuses: st[96] = 116 start / 117 before-reads / 118
///          calling / 119 after-reads / 120 delayed / 121 done;
///          st[95] = 0xCAFE return sentinel (written immediately
///          after the dispatcher call returns); st[121] = done magic
///          0xDE793800; the log lands at 0x00414000 (host 0x094000,
///          56 words).
/// v77 (fw82) reuses: st[96] = 122 start / 123 before / 124 calling /
///          125 after / 126 delayed / 127 done; st[95] = 0xCAFE
///          sentinel; st[93] = BOOT COUNTER (incremented every _start
///          pass — >1 at read time proves a reset loop); st[121] =
///          done magic 0xDE793900; log at 0x00414000, 56 words.
/// v78 (fw83) reuses: st[96] = 128 start / 129 before / 130 calling /
///          131 sentinel / 132 disarming (stuck = CR0 write faulted) /
///          133 after-reads / 134 delayed / 135 done; st[95] sentinel,
///          st[93] boot counter, st[121] done magic 0xDE793A00.
/// v79 (fw84) reuses: st[96] = 136 start / 137 before / 138 calling
///          init / 139 sentinel+disarm / 140 after-init reads / 141
///          slot written / 142 calling TX engine (stuck = engine
///          faulted) / 143 after-engine reads / 144 done; st[95]
///          sentinel 0xCAFE, st[93] boot counter, st[121] done magic
///          0xDE793B00; log at 0x00414000, 72 words.
/// v80 (fw85) reuses: st[96] = 136 start / 137 before / 138 init /
///          139 sentinel+disarm / 140 after-init / 141 slot written /
///          142 engine call / 143 first-pass reads / 145 re-disarm /
///          146 second-pass rewrite / 147 done; st[121] done magic
///          0xDE793C00.
/// v81 (fw86) reuses: st[96] = 148 start / 149 init / 150 disarm /
///          151 CP-A / 152 slot write / 153 CP-B / 154 engine /
///          155 CP-C / 156 re-disarm / 157 CP-D / 158 done;
///          st[107] = CP-B slot-readback mismatch count (mirrored);
///          st[121] = done magic 0xDE793D00.
/// v82 (fw87) reuses: st[96] = 159 start / 160 pre-reads / 161
///          state3 write / 162 engine call / 163 post-reads /
///          164 delayed / 165 done; st[107] = verdict mirror
///          (1 = f058 moved); st[121] = done magic 0xDE793E00.
/// v83 (fw88) reuses: st[96] = 166 start / 167 init / 168 pre-reads /
///          169 portal write / 170 post-reads / 171 delayed / 172
///          done; st[107] = verdict mirror (bit0 f058+3, bit1
///          f078+12); st[121] = done magic 0xDE793F00.
/// v84 (fw89) reuses: st[96] = 173 start / 174 init / 175 pre-reads /
///          176 wake RMW / 177 portal write / 178 post-reads /
///          179 delayed / 180 done; st[107] = verdict mirror;
///          st[121] = done magic 0xDE794000.
/// v85 (fw90) reuses: st[96] = 181 start / 182 init / 183 pre-reads /
///          184 page dump / 185 portal write / 186 RX observation /
///          187 done; st[100] = page word index / observation tag,
///          st[107] = page readback mismatch count; st[121] = done
///          magic 0xDE794100; log at 0x00414000, 2117 words.
/// v86 (fw91) reuses: st[96] = 188 start / 189 page 0xe0043000 /
///          190 page 0xe0054000 / 191 page 0xe0055000 / 192 done;
///          st[101] = page index, st[100] = word index within page
///          (a frozen pair localizes a bus fault), st[107] = mismatch
///          count; done magic in st[121] AND window word [5]; log at
///          0x00414000, 3080 words. v87 (fw92) reuses the same
///          phases; done magic 0xDE794300.
/// v88 (fw93) reuses: st[96] = 193 start / 194..199 pages / 200
///          done; st[101] = page index (0..5), st[100] = word index,
///          st[107] = mismatch count; done magic in st[121] AND
///          window word [5]; log at 0x00414000, 1544 words.
/// v89 (fw94) reuses: st[96] = 201 start / 202 page 0xe0044000 /
///          203 page 0xe0045000 / 204 page 0xe004b000 / 205 done;
///          st[101] = section, st[100] = word index within section,
///          st[107] = mismatch count; done magic in st[121] AND
///          window word [5]; log at 0x00414000, 3080 words.
/// v90 (fw95) reuses: st[96] = 210..227 phases; st[101] = section,
///          st[100] = word index, st[107] = mismatch count; done
///          magic in st[121] AND window word [5]; log at 0x00414000,
///          480 words. v91 (fw96) reuses the same phases; done magic
///          0xDE794700. v92 (fw97) reuses: st[96] = 230 start / 231
///          init / 233 pre / 234 region dump / 235 slots / 236 pool
///          pre / 237 staging pre / 238 plant / 239 post-plant / 240
///          THE CALL / 241 post entry / 242 post queue / 243 post
///          staging / 244 post regs / 245 region after / 246 settle /
///          248 settle2 / 250 done; st[101] = section, st[100] = word
///          index, st[107] = mismatch count; done magic 0xDE794800 in
///          st[121] AND window word [5]; log at 0x00414000, 296
///          words. A freeze at 240 = the intake call trapped/hung
///          (mailbox st[8]/st[9] localizes a trap). v93 (fw98)
///          reuses the same phases; section 3 now POLLS the hook
///          slot (st[100] = poll count); done magic 0xDE794A00.
///          v94 (fw99): same phases; trap context st[59..66] +
///          st[17]/st[18] now also filled for ecall skips; done
///          magic 0xDE794A00. v95 (fw100): same phases + three
///          ROM-window dumps in section 2; trap ring st[40..47]
///          (epc) / st[48..55] (a0); done magic 0xDE794D00.
///          v96 (fw101): same phases + section 16 (save-area and
///          service-area reads at st[96]=249); st[120] = nested-
///          ecall park marker; done magic 0xDE794D00; log 512 words.
///          v97 (fw102): same; delegation filtered to pointer-like
///          a0 (>= 0x00400000); done magic 0xDE794D00.
///
/// The free-run engine clobbers the page BEFORE the disarm (fw0t/u), so
/// the block is re-written every heartbeat pass (idempotent values;
/// after CR0=IDLE the engine is stopped and the block persists — fw0v).
/// A pre-disarm trap is covered by the mailbox diagnostics.
const ST: *mut u32 = 0x0041_7740 as *mut u32;

// Step trace values (mb[10]).
const STEP_ENTRY: u32 = 0x01;
const STEP_RDY: u32 = 0x02;
const STEP_ROM: u32 = 0x03;
const STEP_PRIMED: u32 = 0x04;
const STEP_TRIGGERED: u32 = 0x05;
const STEP_POLL_TO: u32 = 0x06; // busy poll timed out (free-run signature)
const STEP_POLL_OK: u32 = 0x07; // busy cleared (bounded capture)
const STEP_CR9: u32 = 0x08;
const STEP_DISARMED: u32 = 0x09;
const STEP_CR8: u32 = 0x0a;
const STEP_LOOP: u32 = 0x0b;
const STEP_MAC_PRE: u32 = 0x0c; // about to store 0x820e3000 (guarded)
const STEP_MAC_POST: u32 = 0x0d; // store returned; about to read back
const STEP_MAC_RD: u32 = 0x0e; // readback done

// --- WF register addresses (hardware-confirmed MT6639 map, exp199/exp202;
// transcribed 1:1 from the pump-era proven capture sequence) ---
const ICAP_CR0: *mut u32 = 0x8002_3090 as *mut u32; // control (EN/ARM/TRIGGER/RING)
const ICAP_CR2: *mut u32 = 0x8002_3098 as *mut u32; // ADDR0_START (4-byte units)
const ICAP_CR3: *mut u32 = 0x8002_309c as *mut u32; // ADDR0_END
const ICAP_CR5: *mut u32 = 0x8002_30a4 as *mut u32; // stop cycle
const ICAP_CR8: *const u32 = 0x8002_30b0 as *const u32; // band/AFE/WF_BANK_SEL (diag)
const ICAP_CR9: *const u32 = 0x8002_30b4 as *const u32; // write pointer (read-only)
const ICAP_CR10: *mut u32 = 0x8002_30b8 as *mut u32; // packers / stop counter
const ROUTE_GRANT_B: *mut u32 = 0x8800_9004 as *mut u32; // window bank grants
const ROUTE_OWNER: *mut u32 = 0x8800_900c as *mut u32;
const ROUTE_WINDOW: *mut u32 = 0x8800_9024 as *mut u32;
const ROUTE_WPATH: *mut u32 = 0x8800_9028 as *mut u32;
const DFE_MODE: *mut u32 = 0x830a_d440 as *mut u32; // source domain / mode
const DFE_MUX: *mut u32 = 0x830a_d448 as *mut u32; // SEL0 tap | RATE0 | ACT0
const DFE_MUX2: *mut u32 = 0x830a_d44c as *mut u32;
const DFE_CTRL: *mut u32 = 0x830a_d460 as *mut u32; // EN / FREEZE / PAIR_HOLD
const DFE_LANE: *mut u32 = 0x830a_d468 as *mut u32;
const DFE_C00: *mut u32 = 0x830a_dc00 as *mut u32;
const CAPTRIG: *mut u32 = 0x830a_1000 as *mut u32; // capture trigger (armed word)
const CAPTRIG_CFG: *mut u32 = 0x830a_1004 as *mut u32; // [7:0] SEL_CAPTURE
const CAPTRIG_EVT: *mut u32 = 0x830a_1008 as *mut u32;
const WF_COMM: *mut u32 = 0x830a_3008 as *mut u32; // capture clear bits [22:21]
const BN_CLK0: *mut u32 = 0x8308_0004 as *mut u32; // chain 0 clocks
const BN_CLK1: *mut u32 = 0x8308_0008 as *mut u32; // chain 1

// --- field constants (tools/pump_ops.py) ---
const ICAP_IDLE: u32 = 0x400;
const ICAP_ARM: u32 = 0x401;
const ICAP_TRIGGER: u32 = 0x403;
const ICAP_CAPTURE_BUSY: u32 = 0x2; // CR0 bit1
const ICAP_PACK_MASK: u32 = 0xf_0000; // CR10 packers (ICAP0 uses none)
const GRANT_BITS: u32 = 0xff00_0000; // route GRANT_B window banks
const DFE_MODE_DOMAIN0: u32 = 0x11; // the ONLY strobing mode (exp259/260)
const DFE_SEL0_STOCK: u32 = 0x14; // stock tap (partly filtered)
const DFE_MUX_RATE0_BW20: u32 = 3 << 16; // m=3 -> 40 MSps (reference law)
const DFE_MUX_ACT0: u32 = 1 << 21;
#[allow(dead_code)] // fw20: sub_capture_m computes it from m
const DFE_MUX_STOCK_BW20: u32 = DFE_SEL0_STOCK | DFE_MUX_RATE0_BW20 | DFE_MUX_ACT0;
const DFE_CTRL_EN: u32 = 1 << 1; // FULL write: FREEZE/PAIR_HOLD must clear
const DFE_LANE_DEFAULT: u32 = 0x0302_0100;
const CAPTRIG_CFG_CAPTURE: u32 = 0x10; // SEL_CAPTURE (bit0 STALLS, exp268)
const CAPTRIG_ARMED: u32 = 0x0409_0100; // [26]|[19]|[16]|[8] full write
                                        // BN_CLK0/1 write value. ROM RE (fw10 prep, sites
                                        // 0x84278a/0x8427a8): the ROM services RMW these
                                        // registers as "keep [31:24], optionally set bit10"
                                        // — the mt7922-style low gates (0x3840) are NOT part
                                        // of the MT6639 pattern. Timeline correlation: v8
                                        // (bit25 only, no low bits) LANDED captures; v10-v14
                                        // (full writes 0x02003840/0x01b63840 WITH low bits)
                                        // stalled 4/5. v15 reverts to the v8-proven bit25
                                        // value (0x02000000 = capture bit inside [31:24]).
const BN_CLK_GATES_CAPTURE: u32 = 0x0200_0000;
const POLL_TIMEOUT: u32 = 2_000_000; // pump OP_PCOUNT tos
                                     // fw10 (v15): the MAC-clock page. The "0x820e3000 store traps" conclusion
                                     // (fw0v, from v9's death) was an INFERENCE invalidated by the grant-gating
                                     // discovery (fw0x/fw0y: v9's markers were dropped, not proof of death) —
                                     // and the ROM's MACCLK cluster (66 LUI sites, 0x82a0c0+) does direct
                                     // lw/sw RMW on 0x820e3xxx registers, so the page is normally addressable.
                                     // mt7922-sdr's receive-only MAC-clock op (0x820e3000 |= 0x100) is the
                                     // tap-feed candidate; v15 probes it guarded (step stamps + one readback).
const MAC_CLK0: *mut u32 = 0x820e_3000 as *mut u32;
const MAC_CLK_RXONLY: u32 = 0x100;
// fw13 (v17): CSD gain blocks (mt7922-sdr sdr_rf_gain template — the
// layout "matches the MT7996 map published by w1700k-sdr"; the ROM's
// field-insert service at 0x830001ac confirms the CSD space is live).
// Manual-gain writes, mt7922 order (+0x108, +0x150, +0xd0, then +0xc4
// LAST), BOTH chains. Test values: lna=4, lpf=9, digital=+31 (max — the
// biggest, most unmissable amplitude change; the fw12 noise floor std
// ~11 counts should scale ~35x if digital gain applies to the capture
// path). 0x83 reads are gated (exp254) — verification is the capture
// amplitude itself.
const CSD0: u32 = 0x8300_0000;
#[allow(dead_code)] // fw18: chain-1 suspect — kept for the fw19 comparison
const CSD1: u32 = 0x8301_0000;
#[allow(dead_code)] // fw15: +0xc4 analog-force test
const CSD_FORCE_LNA: u32 = 3 | (4 << 8) | (9 << 12) | (4 << 16) | (9 << 20); // +0xc4
#[allow(dead_code)] // fw14: banked known-bad (+0x108 = AGC_RFDGC BLANKS)
const CSD_DIG_MAX: u32 = 31 << 24; // +0x108 (fw14: BLANKS the path — avoid)
#[allow(dead_code)] // fw16: +0x150 force-D test
const CSD_FORCE_MIN: u32 = 3; // +0xc4: A_EN|B_EN, LNA=0 (UL), LPF=0 (fw15: BLANKS)
/// +0xc4 RXGAIN force word, w1700k RXGAIN_FORCE_AB(lna, lpf): A_EN|B_EN +
/// both chains' LNA [10:8]/[18:16] and LPF [15:12]/[23:20].
#[allow(dead_code)] // fw20: pure rate sweep — the gain line keeps this
const fn csd_force(lna: u32, lpf: u32) -> u32 {
    3 | (lna << 8) | (lpf << 12) | (lna << 16) | (lpf << 20)
}
#[allow(dead_code)] // fw15: +0x150 force-D test
const CSD_FORCE_D: u32 = 0x8000_0000 | (4 << 20); // +0x150

// fw26 (v30): step stamp for the 0x83 read-map sweep (the sweep's own
// per-read progress lives in living-block st[58]; a bus hang freezes it
// at the fatal index).
const STEP_SWEEP: u32 = 0x30;

// fw32 (v36): step stamp for the FW-1 command-location probe; progress
// lives in st[96] (1..3 = TIMER reads, 11+i = probe i, 99 = done).
const STEP_PROBE: u32 = 0x31;
// fw32: the "TIMER" register — 0x89020068, fw29-proven READABLE from
// the WM core once (the deliberate load did not trap; the pump-era
// "TIMER traps" was host-side) — but it bus-HUNG the core in fw32 and
// fw33 (2 of 3 boots; boot/state-dependent gating). Removed from the
// sequence in fw34/v38; kept for reference. If it ever counts, the
// spaced reads would give a tick-rate timebase for absolute capture-
// rate calibration.
#[allow(dead_code)] // fw34: TIMER reads removed (hang-prone); reference only
const TIMER_REG: u32 = 0x8902_0068;

static mut HB: u32 = 0;

/// fw29 (v33): one-shot arm for the handler's exception fixup-resume
/// test path. wm0 sets it around `deliberate_fault()`; the handler
/// reads it — exceptions take the record+restore+mret path when armed
/// and park when clear (production semantics).
static mut TEST_ARM: u32 = 0;
#[allow(dead_code)]
static mut PROBE_BSS: u32 = 0; // fw86 (v81): .bss self-test word

/// Mailbox one-shot diagnostic slot (stride-8: the dead slots are
/// pair-aliased, fw0v — slot k = 0x004083c0 + 8k, a distinct physical
/// word).
unsafe fn mb(slot: usize, value: u32) {
    ((MB + slot as u32 * 8) as *mut u32).write_volatile(value);
}

/// Status-page living-block word (true 32-bit granularity, exp255).
unsafe fn stw(slot: usize, value: u32) {
    ST.add(slot).write_volatile(value);
}

unsafe fn wr(a: *mut u32, v: u32) {
    a.write_volatile(v);
}

/// SCIF CRC16 — the `0xe0021318` routine (seed 0xffff, non-reflected;
/// check value 0x7584 for b"123456789"), mirrored from proto scif.rs.
/// (fw75-78 helper; fw79 does not TX — kept for future probe fires.)
#[allow(dead_code)]
fn scif_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &b in data {
        let x = ((crc >> 8) as u8) ^ b;
        let t = x ^ (x >> 4);
        crc = (crc << 8) ^ (t as u16) ^ (((t as u16) << 5) & 0xff);
    }
    crc
}

/// fw76: snapshot the full 0x7c08f000 SCIF block (64 words = four
/// channel sub-blocks x 0x40). The 0x50-0x57 read-hazard range (RX-FIFO
/// pop / TX portal) is skipped with 0xDE7900xx placeholders; every word
/// is written to `out` and read back (mismatch counted); st[100] carries
/// the word index so a hang localizes. (fw78 helper; kept for future
/// probe fires.)
#[allow(dead_code)]
unsafe fn scif_f000_snap(out: *mut u32, mism: &mut u32) {
    for j in 0..64u32 {
        stw(100, j);
        let v = if (0x50..0x58).contains(&j) {
            0xDE79_0000 | j
        } else {
            ((0x7c08_f000 + j * 4) as *const u32).read_volatile()
        };
        let o = out.add(j as usize);
        wr(o, v);
        if o.read_volatile() != v {
            *mism += 1;
        }
    }
}

/// fw86 (v81): one stability-probe checkpoint — 28 words at `out`:
/// [0..4) queue state 0xe00264fc read 3x (1<<16 spin delays between),
/// [4..8) irqmsk 0x7c08f02c 3x, [8..12) 0x7c08f058 3x, [12..16) slot
/// w0 0xe0026520 3x; [16] ring idx 0x0220855c (control); [17] living
/// block self-test (write+read st[91] = 0x004178ac); [18] .bss
/// self-test (PROBE_BSS); [19] verdict (queue read #1 == 1);
/// [20..28) zeros (checkpoint B fills [20..27] with the slot
/// readback and [27] with the mismatch count — done by the caller).
#[allow(dead_code)]
unsafe fn probe_checkpoint(out: *mut u32) {
    let addrs = [0xe002_64fcu32, 0x7c08_f02c, 0x7c08_f058, 0xe002_6520];
    let mut q1 = 0u32;
    for (g, &a) in addrs.iter().enumerate() {
        for r in 0..3u32 {
            stw(100, g as u32 * 3 + r);
            let v = (a as *const u32).read_volatile();
            wr(out.add(g * 4 + r as usize), v);
            if g == 0 && r == 0 {
                q1 = v;
            }
            for _ in 0..(1 << 16) {
                core::hint::spin_loop();
            }
        }
    }
    wr(out.add(16), (0x0220_855c as *const u32).read_volatile());
    // Living-block self-test (st[91] = 0x004178ac).
    wr(0x0041_78ac as *mut u32, 0xA5A5_A5A5);
    wr(out.add(17), (0x0041_78ac as *const u32).read_volatile());
    // .bss self-test.
    unsafe {
        PROBE_BSS = 0x5A5A_A5A5;
    }
    wr(out.add(18), unsafe { PROBE_BSS });
    wr(out.add(19), (q1 == 1) as u32);
    for i in 20..28 {
        wr(out.add(i), 0);
    }
}

/// fw78: snapshot the 8 misc SCIF registers (ctl_state, peer power,
/// 0x7c08f040 ctrl, MCR, irqmsk, free space, status, RX-A) with
/// readback verification; st[100] tagged 0x200+i. (fw78 helper; kept
/// for future probe fires.)
#[allow(dead_code)]
unsafe fn scif_misc_snap(out: *mut u32, mism: &mut u32) {
    let misc = [
        0x7c05_b150u32,
        0x7001_3014,
        0x7c08_f040,
        0x7c08_e010,
        0x7c08_f02c,
        0x7c08_f048,
        0x7c08_f05c,
        0x7c08_f070,
    ];
    for (i, &a) in misc.iter().enumerate() {
        stw(100, 0x200 + i as u32);
        let v = (a as *const u32).read_volatile();
        let o = out.add(i);
        wr(o, v);
        if o.read_volatile() != v {
            *mism += 1;
        }
    }
}

/// Read-modify-write. On the read-0 spaces (0x83/0x88, exp254) the load
/// returns 0, so this degenerates to the full write of `set` — exactly
/// the pump interpreter's semantics (transcribed faithfully, not
/// "improved": the proven capture configuration IS sequence+read-0).
unsafe fn rmw(a: *mut u32, clr: u32, set: u32) {
    a.write_volatile((a.read_volatile() & !clr) | set);
}

/// Hardware trap handler: record mcause/mepc into the stride-8 mailbox
/// slots (4/5 — distinct physical words despite the pair aliasing), then
/// park. The mailbox is outside the capture window — the fw0t/fw0u
/// free-run stream cannot clobber the record (that is why v10 moved it
/// there and v11 gave it stride-8 addressing).
#[no_mangle]
/// Pointer-like test for the fw54 survey: a word counts as a pointer
/// when it lands in one of the MCU-visible ranges (SYSRAM 0x004xxxxx,
/// patch SRAM 0x009xxxxx, ULM2 0x022xxxxx, UMAC pool 0xe04xxxxx).
unsafe fn is_mcu_ptr(v: u32) -> bool {
    (0x0040_0000..0x0042_0000).contains(&v)
        || (0x0090_0000..0x0092_0000).contains(&v)
        || (0x0220_0000..0x0230_0000).contains(&v)
        || (0xe040_0000..0xe050_0000).contains(&v)
}

/// fw101 (v96): re-entrancy guard for the vendor-service delegation
/// (single core; a nested ecall inside the service parks instead of
/// recursing).
static DELEGATING: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

unsafe extern "C" fn trap_handler() {
    // fw28 (v32): SAVE x1-x31 sp-relative FIRST — before anything
    // touches a register. RISC-V trap entry saves nothing, and fw27
    // proved the consequence: the handler clobbered x11 (the LICM-
    // hoisted &HB address, live across the heartbeat loop), MRET
    // resumed, and pass 2's HB load faulted (cause 5 at 0x91c41a).
    // Below sp is FREE stack space (the interrupted frame sits above
    // sp per the ABI), so [sp-128, sp) is safe — provided this handler
    // allocates no compiler frame (disassembly-verified; a frame would
    // collide). sp self-saves: the stores never modify sp, so
    // `sw sp, -8(sp)` banks the interrupted sp.
    core::arch::asm!(
        "sw ra,   -4(sp)",
        "sw sp,   -8(sp)",
        "sw gp,   -12(sp)",
        "sw tp,   -16(sp)",
        "sw t0,   -20(sp)",
        "sw t1,   -24(sp)",
        "sw t2,   -28(sp)",
        "sw s0,   -32(sp)",
        "sw s1,   -36(sp)",
        "sw a0,   -40(sp)",
        "sw a1,   -44(sp)",
        "sw a2,   -48(sp)",
        "sw a3,   -52(sp)",
        "sw a4,   -56(sp)",
        "sw a5,   -60(sp)",
        "sw a6,   -64(sp)",
        "sw a7,   -68(sp)",
        "sw s2,   -72(sp)",
        "sw s3,   -76(sp)",
        "sw s4,   -80(sp)",
        "sw s5,   -84(sp)",
        "sw s6,   -88(sp)",
        "sw s7,   -92(sp)",
        "sw s8,   -96(sp)",
        "sw s9,   -100(sp)",
        "sw s10,  -104(sp)",
        "sw s11,  -108(sp)",
        "sw t3,   -112(sp)",
        "sw t4,   -116(sp)",
        "sw t5,   -120(sp)",
        "sw t6,   -124(sp)",
        options(nostack, preserves_flags),
    );
    // fw23 (v27): mask ALL per-source interrupts. For exceptions this
    // makes the park stick; for interrupts it guarantees the MRET resume
    // cannot re-trap (a level-pending MSIP needs its per-source enable,
    // which stays clear until something re-arms it).
    // fw100 (v95): bank the interrupted mie BEFORE masking — the
    // ecall skip-resume path restores it (fw99's skips ran with
    // mie=0; if the resumed ROM/patch code then waits on an
    // interrupt (wfi), it never wakes and the core hangs — fw99's
    // freeze at the call with st[66]=5).
    core::arch::asm!(
        "csrr t0, mie",
        "sw t0, -128(sp)",
        options(nostack, preserves_flags),
    );
    core::arch::asm!("csrw mie, zero", options(nostack));
    let cause: usize;
    let epc: usize;
    let scratch: usize;
    let (a0, a1, a2, a3): (usize, usize, usize, usize);
    core::arch::asm!(
        "csrr {cause}, mcause",
        "csrr {epc}, mepc",
        "csrr {scratch}, mscratch",
        // fw28: the interrupted a0-a3 come from the SAVE AREA, not the
        // registers — v31's `mv {a0}, a0` capture self-clobbered when
        // the compiler allocated the CSR outputs to a0/a1 (fw27's
        // record had a0=mepc and a1=mcause exactly).
        "lw {a0}, -40(sp)",
        "lw {a1}, -44(sp)",
        "lw {a2}, -48(sp)",
        "lw {a3}, -52(sp)",
        cause = out(reg) cause,
        epc = out(reg) epc,
        scratch = out(reg) scratch,
        a0 = out(reg) a0,
        a1 = out(reg) a1,
        a2 = out(reg) a2,
        a3 = out(reg) a3,
        options(nostack, preserves_flags),
    );
    ((MB + 4 * 8) as *mut u32).write_volatile((cause as u32) | 0x2000_0000);
    ((MB + 5 * 8) as *mut u32).write_volatile((epc as u32) | 0x3000_0000);
    // Local copies in the living block (primary record = mailbox).
    ST.add(8).write_volatile((cause as u32) | 0x2000_0000);
    ST.add(9).write_volatile((epc as u32) | 0x3000_0000);
    let is_irq = cause & 0x8000_0000 != 0;
    // fw99 (v94): an ECALL-FROM-M (cause 0xb) takes a record +
    // skip-resume path: the patch call chain (fw98's intake at
    // 0xe002271a) reached a ROM service routine whose ecall at
    // 0x00807092 parked the core. Skipping the ecall (mepc+4) lets
    // the ROM code continue past the service call — the service's
    // side effects (an MCU doorbell/notify) are not performable
    // under wm0 anyway, and the peer is dormant. Other exceptions
    // still park.
    let is_ecall = !is_irq && cause == 0xb;
    // fw101 (v96): delegate ecalls to the vendor trap-handler chain
    // ([0x0220025C] -> ROM trampoline 0x80B93A -> [0x02200268] =
    // sec-0 handler 0x00901966 -> the ecall-a7=0 service). The ROM
    // entry's contract: full regs at 0x022086AC, mstatus/mepc/
    // mcause/mtval at 0x02208698, a0/a1 = trapped values, a2-a5 = 0,
    // original t0/t1 in registers, gp = the trapped gp (0x02212800).
    let mut delegate = false;
    if is_ecall {
        let hp = (0x0220_025C as *const u32).read_volatile();
        let guard = DELEGATING.load(core::sync::atomic::Ordering::Relaxed);
        // fw102: only delegate pointer-like a0 — the first ecall's
        // a0=1 is a service query, and delegating it faulted inside
        // ROM helper2 (fw101: cause 5 at 0x80DE1C).
        let a0v: usize;
        core::arch::asm!("lw {a}, -40(sp)", a = out(reg) a0v);
        delegate = guard == 0
            && ((0x0080_0000..0x0092_0000).contains(&hp)
                || (0xe000_0000..0xe010_0000).contains(&hp))
            && a0v >= 0x0040_0000;
        if !delegate && guard != 0 {
            // nested ecall inside the service: park with a marker
            ST.add(120)
                .write_volatile(0xFEED_0000u32 | ST.add(66).read_volatile());
        }
    }
    if is_irq || is_ecall || TEST_ARM != 0 {
        // fw26 (v30): INTERRUPT — record the full trap context into the
        // living block (st[59..65]) + count (st[66]), then MRET-resume:
        // the FW-1 service question "park vs resume" answered on silicon.
        // Per-source mie is already clear above, so resume is safe even
        // with a level-pending MSIP; one capture per boot by design.
        // fw29 (v33): the TEST_ARM-armed EXCEPTION takes the same
        // record+restore+mret path (the deliberate one-shot fault test;
        // exceptions park when TEST_ARM is clear — production).
        ST.add(59).write_volatile(cause as u32);
        ST.add(60).write_volatile(epc as u32);
        ST.add(61).write_volatile(scratch as u32);
        ST.add(62).write_volatile(a0 as u32);
        ST.add(63).write_volatile(a1 as u32);
        ST.add(64).write_volatile(a2 as u32);
        ST.add(65).write_volatile(a3 as u32);
        let n = ST.add(66).read_volatile();
        ST.add(66).write_volatile(n.wrapping_add(1));
        // fw100 (v95): ecall/trap ring — the first 8 traps' epc +
        // a0 land in st[40..47] / st[48..55] (st[20..57] held the
        // stale fw26 sweep values).
        if (n as usize) < 8 {
            ST.add(40 + n as usize).write_volatile(epc as u32);
            ST.add(48 + n as usize).write_volatile(a0 as u32);
        }
        if !is_irq {
            // fw29: duplicate the exception context (st[17]/st[18]
            // survive a later interrupt-path overwrite of st[59..65]).
            // fw99: an ecall resumes at epc+4 (skip the service call);
            // the armed deliberate fault resumes at the saved ra —
            // deliberate_fault's return point — so the resume
            // continues _start after the call instead of re-executing
            // the faulting load.
            ST.add(17).write_volatile(cause as u32);
            ST.add(18).write_volatile(epc as u32);
            if is_ecall && delegate {
                // fw101: the full delegation — mirror the ROM trap
                // entry's save-area writes, move sp clear of the
                // save area, call [0x0220025C] with the ROM entry's
                // argument contract, fix mepc if the handler left it
                // at the ecall, restore mie + sp. Every register is
                // clobberable here: the normal restore+mret below
                // reloads x1-x31 from the save area.
                DELEGATING.store(1, core::sync::atomic::Ordering::Relaxed);
                core::arch::asm!(
                    // 1. regs -> ROM save area 0x022086AC
                    "lui t0, 0x2208",
                    "addi t0, t0, 0x6ac",
                    "lw t1, -20(sp)",
                    "sw t1, 4(t0)",
                    "lw t1, -24(sp)",
                    "sw t1, 8(t0)",
                    "lw t1, -28(sp)",
                    "sw t1, 0xc(t0)",
                    "lw t1, -32(sp)",
                    "sw t1, 0x10(t0)",
                    "lw t1, -36(sp)",
                    "sw t1, 0x14(t0)",
                    "lw t1, -40(sp)",
                    "sw t1, 0x18(t0)",
                    "lw t1, -44(sp)",
                    "sw t1, 0x1c(t0)",
                    "lw t1, -48(sp)",
                    "sw t1, 0x20(t0)",
                    "lw t1, -52(sp)",
                    "sw t1, 0x24(t0)",
                    "lw t1, -56(sp)",
                    "sw t1, 0x28(t0)",
                    "lw t1, -60(sp)",
                    "sw t1, 0x2c(t0)",
                    "lw t1, -64(sp)",
                    "sw t1, 0x30(t0)",
                    "lw t1, -68(sp)",
                    "sw t1, 0x34(t0)",
                    "lw t1, -72(sp)",
                    "sw t1, 0x38(t0)",
                    "lw t1, -76(sp)",
                    "sw t1, 0x3c(t0)",
                    "lw t1, -80(sp)",
                    "sw t1, 0x40(t0)",
                    "lw t1, -84(sp)",
                    "sw t1, 0x44(t0)",
                    "lw t1, -88(sp)",
                    "sw t1, 0x48(t0)",
                    "lw t1, -92(sp)",
                    "sw t1, 0x4c(t0)",
                    "lw t1, -96(sp)",
                    "sw t1, 0x50(t0)",
                    "lw t1, -100(sp)",
                    "sw t1, 0x54(t0)",
                    "lw t1, -104(sp)",
                    "sw t1, 0x58(t0)",
                    "lw t1, -108(sp)",
                    "sw t1, 0x5c(t0)",
                    "lw t1, -112(sp)",
                    "sw t1, 0x60(t0)",
                    "lw t1, -116(sp)",
                    "sw t1, 0x64(t0)",
                    "lw t1, -120(sp)",
                    "sw t1, 0x68(t0)",
                    "lw t1, -124(sp)",
                    "sw t1, 0x6c(t0)",
                    "lw t1, -16(sp)",
                    "sw t1, 0x70(t0)",
                    "lw t1, -12(sp)",
                    "sw t1, 0x74(t0)",
                    "lw t1, -4(sp)",
                    "sw t1, 0x78(t0)",
                    "lw t1, -8(sp)",
                    "sw t1, 0x7c(t0)",
                    // 2. CSRs -> 0x02208698
                    "lui t0, 0x2208",
                    "addi t0, t0, 0x698",
                    "csrr t1, mstatus",
                    "sw t1, 0(t0)",
                    "csrr t1, mepc",
                    "sw t1, 4(t0)",
                    "csrr t1, mcause",
                    "sw t1, 8(t0)",
                    "csrr t1, mtval",
                    "sw t1, 0xc(t0)",
                    // 3. sp clear of the save area, then the call
                    "addi sp, sp, -512",
                    "lui t3, 0x2208",
                    "addi t3, t3, 0x6ac",
                    "lw a0, 0x18(t3)",
                    "lw a1, 0x1c(t3)",
                    "li a2, 0",
                    "li a3, 0",
                    "li a4, 0",
                    "li a5, 0",
                    "lw t4, 4(t3)",
                    "lw t5, 8(t3)",
                    "mv t0, t4",
                    "mv t1, t5",
                    "lw gp, 0x74(t3)",
                    "lui t6, 0x2200",
                    "addi t6, t6, 0x25c",
                    "lw t6, 0(t6)",
                    "jalr ra, t6, 0",
                    // 4. post-call: mepc fixup if the handler left it
                    "csrr t1, mepc",
                    "lui t2, 0x2208",
                    "addi t2, t2, 0x698",
                    "lw t2, 4(t2)",
                    "bne t1, t2, 1f",
                    "addi t1, t1, 4",
                    "csrw mepc, t1",
                    "1:",
                    // 5. mie + sp restore
                    "lw t0, 384(sp)",
                    "csrw mie, t0",
                    "addi sp, sp, 512",
                    options(nostack, preserves_flags),
                );
                DELEGATING.store(0, core::sync::atomic::Ordering::Relaxed);
            } else if is_ecall {
                core::arch::asm!(
                    "csrr t1, mepc",
                    "addi t1, t1, 4",
                    "csrw mepc, t1",
                    // fw100: restore the interrupted mie so resumed
                    // code that waits on interrupts can wake.
                    "lw t0, -128(sp)",
                    "csrw mie, t0",
                    options(nostack, preserves_flags),
                );
            } else {
                core::arch::asm!(
                    "lw t1, -4(sp)",
                    "csrw mepc, t1",
                    options(nostack, preserves_flags),
                );
            }
        }
        // fw28 (v32): RESTORE all registers — sp LAST, because every
        // other load uses sp as its base — then MRET. The interrupted
        // code resumes with its register state intact (the fw27 crash
        // chain: clobbered x11 -> pass-2 HB load fault, is fixed).
        core::arch::asm!(
            "lw ra,   -4(sp)",
            "lw gp,   -12(sp)",
            "lw tp,   -16(sp)",
            "lw t0,   -20(sp)",
            "lw t1,   -24(sp)",
            "lw t2,   -28(sp)",
            "lw s0,   -32(sp)",
            "lw s1,   -36(sp)",
            "lw a0,   -40(sp)",
            "lw a1,   -44(sp)",
            "lw a2,   -48(sp)",
            "lw a3,   -52(sp)",
            "lw a4,   -56(sp)",
            "lw a5,   -60(sp)",
            "lw a6,   -64(sp)",
            "lw a7,   -68(sp)",
            "lw s2,   -72(sp)",
            "lw s3,   -76(sp)",
            "lw s4,   -80(sp)",
            "lw s5,   -84(sp)",
            "lw s6,   -88(sp)",
            "lw s7,   -92(sp)",
            "lw s8,   -96(sp)",
            "lw s9,   -100(sp)",
            "lw s10,  -104(sp)",
            "lw s11,  -108(sp)",
            "lw t3,   -112(sp)",
            "lw t4,   -116(sp)",
            "lw t5,   -120(sp)",
            "lw t6,   -124(sp)",
            "lw sp,   -8(sp)",
            "mret",
            options(nostack, preserves_flags),
        );
        // mret transfers control to mepc; unreachable.
        loop {
            core::arch::asm!("wfi", options(nostack));
        }
    }
    // Exception: park (fw23 behavior — record durable, core halted).
    loop {
        core::arch::asm!("wfi", options(nostack));
    }
}

/// One sub-capture into window region k (words 1024k..1024k+1023) with
/// RATE0 m: stock tap (SEL0 0x14), DFE_MUX = 0x14 | m<<16 | ACT0, bounded
/// busy poll. Returns (CR9, completed, poll-spin count). The spin count
/// is the relative capture duration (fw20: duration proportional to
/// 1/sample-rate; m=3 slowest 40 MSps ... m=0 fastest 320 MSps per the
/// reference law — the pump-era OP_PCOUNT measured {m3,m2}~(34,34) vs
/// {m1,m0}~(6,6), a two-level split, not the MT7996 8:4:2:1 law).
unsafe fn sub_capture_m(k: u32, m: u32) -> (u32, bool, u32) {
    wr(DFE_MUX, DFE_SEL0_STOCK | (m << 16) | DFE_MUX_ACT0);
    wr(ICAP_CR2, k << 10);
    wr(ICAP_CR3, (k << 10) | 0x3ff);
    for _ in 0..4096 {
        core::hint::spin_loop(); // DFE rate/tap settling
    }
    wr(ICAP_CR0, ICAP_IDLE);
    wr(ICAP_CR0, ICAP_ARM);
    mb(0, STEP_TRIGGERED);
    wr(ICAP_CR0, ICAP_TRIGGER);
    let mut n = 0;
    let mut ok = true;
    while ICAP_CR0.read_volatile() & ICAP_CAPTURE_BUSY != 0 {
        n += 1;
        if n >= POLL_TIMEOUT {
            ok = false;
            break;
        }
    }
    mb(0, if ok { STEP_POLL_OK } else { STEP_POLL_TO });
    (ICAP_CR9.read_volatile(), ok, n)
}

/// CSD gain write on BOTH chains + settling delay (mt7922-sdr treats gain
/// as PHY writes; the pump-era DFE settling was ~10 us).
#[allow(dead_code)] // fw18: both-chain version kept for the fw19 comparison
unsafe fn gain_write(off: u32, val: u32) {
    for csd in [CSD0, CSD1] {
        wr((csd + off) as *mut u32, val);
    }
    for _ in 0..4096 {
        core::hint::spin_loop();
    }
}

/// fw18 (v22): CHAIN-0-ONLY CSD write. The MT6639 ROM's CSD dispatcher
/// (0x84403e) uses bases 0x83000000/0x83020000/0x83100000/0x83120000 —
/// 0x20000 spacing — so the mt7922-style chain-1 block at +0x10000
/// (0x83010000) is NOT a CSD base on MT6639: writes there hit unknown
/// territory. fw14-17's invariant (first both-chain gain write blanks the
/// next capture at ANY value and ANY settling; the second 0->force
/// sequence shows the force effect) points at the chain-1 writes as the
/// blanking cause. This helper isolates chain 0.
#[allow(dead_code)] // fw20: pure rate sweep — kept for the gain line
unsafe fn gain_write0(off: u32, val: u32) {
    wr((CSD0 + off) as *mut u32, val);
    for _ in 0..4096 {
        core::hint::spin_loop();
    }
}

/// fw30 (v34): one-shot deliberate ILLEGAL INSTRUCTION for the
/// handler's fixup-resume test. fw29's TIMER-page load (0x89020068)
/// did NOT trap on the WM core (st[66]=0, the call returned normally —
/// the pump-era "TIMER traps" was host-side); whether a memory access
/// traps depends on the address map. An ILLEGAL INSTRUCTION always
/// traps (cause 2), independent of any address map or mie/mstatus.
/// The encoding: `lw` with funct3=7 — reserved per spec (only Zfinx
/// uses it; RV32IMAC does not have it) => guaranteed illegal-instruction
/// exception. NOT ebreak: a debug module with dcsr.ebreakm=1 could
/// route ebreak to debug-mode HALT (no debugger => core dead => the
/// fire's restore can't reload the WM => itx WiFi lost). Illegal
/// instructions never route to debug mode. With TEST_ARM set, the
/// handler records the exception (cause 2), duplicates the context to
/// st[17]/st[18], redirects mepc to this function's return point (the
/// saved ra), restores all registers and mrets — the resume lands in
/// _start after the call.
#[inline(never)]
// fw55: the call site left the observer flow (boot-dependent trap +
// handler non-recovery killed fw54); the vehicle stays for reference.
#[allow(dead_code)]
unsafe fn deliberate_fault() {
    // lw x11, 0(x10) with funct3=7 (reserved) => illegal instruction.
    // NO `nomem` option: fw30's `nomem` + no outputs made the asm look
    // side-effect-free and the compiler DELETED THE CALL (disassembly:
    // zero `jal ra` in _start; the marker st[16] was written by the
    // normal return). Without `nomem` the asm may touch memory => the
    // call is kept. Verify the call exists in the disassembly before
    // firing.
    core::arch::asm!(".long 0x00057583", options(nostack, preserves_flags));
}

/// Set the readiness bits, run the FW-2a capture once with full
/// diagnostics, then heartbeat forever (self-healing mailbox block).
///
/// # Safety
///
/// Entry point: runs once at `0x0091c000` after FW_START with no
/// initialized runtime. Writes MMIO at fixed lab addresses and never
/// returns.
///
/// `.text.entry` placement is LOAD-BEARING: FW_START jumps to the fixed
/// override address 0x0091c000, and wm0.ld puts `*(.text.entry)` first.
/// fw0t proved the hazard — v8 defined priming/sub_capture above _start,
/// the compiler emitted them first, _start landed at 0x91c062 and the
/// jump executed sub_capture with garbage arguments (no markers, RDY=1,
/// 5 reset cycles). Never rely on emission order; keep this attribute.
#[no_mangle]
#[link_section = ".text.entry"]
pub unsafe extern "C" fn _start() -> ! {
    // Zero bss (same contract as pump-fw: the loader does not).
    let bss_start = core::ptr::addr_of!(__bss_start) as usize;
    let bss_end = core::ptr::addr_of!(__bss_end) as usize;
    let mut bss = bss_start as *mut u8;
    while (bss as usize) < bss_end {
        bss.write_volatile(0);
        bss = bss.add(1);
    }

    // fw28 (v32): deterministic stack BEFORE the trap handler goes live —
    // the handler saves x1-x31 sp-relative ([sp-128, sp) = free stack
    // space; the interrupted frame sits ABOVE sp per the RISC-V ABI).
    // wm0.ld reserves .stack (NOLOAD, 4 KiB) above .bss; _stack_top is
    // its top. The bootloader's sp is unknown.
    core::arch::asm!("la sp, {st}", st = sym _stack_top, options(nostack));

    // Install the trap handler FIRST: from here on any fault is recorded
    // in the mailbox instead of killing the core silently (mtvec
    // otherwise holds whatever the bootloader left).
    core::arch::asm!(
        "la t0, {handler}",
        "csrw mtvec, t0",
        handler = sym trap_handler,
        options(nostack, preserves_flags),
    );
    // fw0r: the MCU/patch signals the WM core with machine software
    // interrupts (mcause 0x80000003 — the host-command delivery path,
    // FW-1 territory). Until a proper interrupt service exists, mask all
    // machine interrupts (exceptions still trap and are recorded).
    core::arch::asm!("csrw mie, zero", options(nostack));

    // Fresh-run stamps (the load-cycle power reset does NOT clear SYSRAM).
    // v11: one-shot diagnostics -> stride-8 mailbox; living markers ->
    // status page (self-healed every pass below).
    mb(7, 0xDE79_27AA); // magic (mailbox)
    mb(0, STEP_ENTRY);
    mb(1, 0); // clear stale CR9a
    mb(2, 0); // clear stale CR9b
    mb(3, 0); // clear stale CR0-disarm readback
    mb(4, 0); // clear stale trap cause
    mb(5, 0); // clear stale trap epc
    mb(6, 0); // clear stale CR8
              // fw26 (v30): clear the fw25 read-probe slots (SYSRAM survives the
              // load cycle — stale values would confuse the host decode).
    for slot in 8..16 {
        mb(slot, 0);
    }
    stw(12, 0xDE79_27AA); // magic (living block)
    stw(6, 0x2000_005f); // generation v74 (fw102)
                         // fw82 (v77): boot counter — a reset loop shows st[93] > 1 at read
                         // time (SRAM survives warm resets).
    {
        let n = unsafe { ((0x0041_7740 + 93 * 4) as *const u32).read_volatile() };
        stw(93, n.wrapping_add(1));
    }
    stw(8, 0); // clear stale local trap cause
    stw(9, 0); // clear stale local trap epc
               // fw26 (v30): clear the stale one-shot living-block slots — the
               // retired v29 SX readbacks [15..19], the sweep values [20..57],
               // progress [58], the trap context [59..66], the buffer magic [67]
               // (fw36/v39) the FW-1 probe slots [68..97], DMA0 slots [98..107] and
               // (fw37/v40) the publish slots [108..121], (fw42/v43) the
               // patch-descriptor dump [122..154], (fw43+) the RX6-view
               // bracket [155..165], (fw46/v47) the pre-reads [166..170],
               // and (fw47/v48) the post-RST DIDX/CIDX [172..177].
    for slot in 15..=477 {
        stw(slot, 0);
    }
    stw(0, 0x1000_0001); // M1: entered _start

    // Readiness: FW_PWR_ON | FW_N9_ON so the driver's N9_RDY poll passes.
    // Direct store first (host/MCU view), then the ROM API setter (the
    // view the vendor WM uses to advance FW_STATE — the fw0d trace shows
    // the MCU's FW_START ack waits ~3 s for it).
    MT_CONN_ON_MISC.write_volatile(MT_CONN_ON_MISC.read_volatile() | FW_PWR_ON | FW_N9_ON);
    stw(1, 0x1000_0002); // M2: RDY store done
    mb(0, STEP_RDY);
    rom_fw_state_set(FW_PWR_ON | FW_N9_ON);
    stw(2, 0x1000_0003); // M3: ROM FW_STATE call returned
    mb(0, STEP_ROM);

    // --- priming (pump setup_sequence, MT6639 addresses, window route
    // ICAP0 -> SYSRAM 0x414000; CR8 untouched per exp233) ---
    rmw(CAPTRIG_CFG, 0xff, 0); // capture clear
    rmw(WF_COMM, 0, 1 << 21);
    rmw(WF_COMM, 0, 1 << 22);
    wr(DFE_MUX, 0);
    wr(DFE_MUX2, 0);
    wr(ICAP_CR0, 0); // SW_RST_B pulse + IDLE
    wr(ICAP_CR0, ICAP_IDLE);
    // fw25 (v29): packers ON (CR10 bit16, fw22-proven 2x density) — the
    // SX test needs THREE data-carrying regions (k=0/k=1/k=2); with the
    // packer off the odd region k=1 is the all-zero path-1 page. All
    // three captures share one config, so the k0/k1/k2 comparison is
    // internally consistent (spins ~157 each at m=3, fw22).
    rmw(ICAP_CR10, ICAP_PACK_MASK, 1 << 16);
    // fw22 (v26): back to WINDOW mode (fw21 validated the pool recipe;
    // this fire tests the packer in the window's even/odd regions, which
    // pool mode's stride-4 layout would obscure).
    wr(ROUTE_GRANT_B, GRANT_BITS); // route type 1: ICAP0 owns the window
    rmw(ROUTE_OWNER, 0x38, 0);
    rmw(ROUTE_WINDOW, 0, 0x0200_0000);
    rmw(ROUTE_WPATH, 0x401, 0x400); // ICAP0 window path, no pool
    wr(ICAP_CR5, 0x400); // stop cycle (does not bound the landing)
                         // v10: BN_CLK FULL write (gates + capture) — boundedness hypothesis.
    wr(BN_CLK0, BN_CLK_GATES_CAPTURE);
    wr(BN_CLK1, BN_CLK_GATES_CAPTURE);
    wr(DFE_CTRL, DFE_CTRL_EN); // FULL write (FREEZE/PAIR_HOLD must clear)
    rmw(DFE_C00, 0xc_0000, 0); // domain-0
    rmw(WF_COMM, 0x60_0000, 0);
    rmw(CAPTRIG_CFG, 0xff, CAPTRIG_CFG_CAPTURE);
    wr(DFE_MODE, DFE_MODE_DOMAIN0);
    wr(DFE_LANE, DFE_LANE_DEFAULT);
    wr(CAPTRIG, CAPTRIG_ARMED); // ONE full write of the armed value
    wr(CAPTRIG_EVT, 0);
    // fw11 (v16): the receive-only MAC-clock op INSIDE priming — mt7922-
    // sdr places 0x820e3000 |= 0x100 right before the capture trigger
    // (fw10 proved the page is wm0-writable AND readable: the guarded
    // post-disarm probe read back exactly 0x100). v15 wrote it after the
    // disarm — too late to feed the engine; here it precedes TRIGGER.
    wr(MAC_CLK0, MAC_CLK_RXONLY);
    stw(3, 0x1000_0004); // M4: priming sequence issued
    mb(0, STEP_PRIMED);

    // --- fw26 (v30): clean re-baseline capture. k=0 with the SAME
    // config as fw25's k=0 (packer ON, m=3): the comparison says whether
    // fw25's clipped/bimodal capture state was transient boot-state (its
    // prime suspect: residual analog gain from fw24's LNA=4 force) or
    // persistent. No CSD/SX writes this fire — pure baseline + sweep.
    let (cr9, ok, s0) = sub_capture_m(0, 3);
    let c0 = cr9 | if ok { 0 } else { 0x4000_0000 };
    mb(1, c0);
    stw(14, s0);
    stw(4, 0x1000_0005); // M5: baseline capture done
    mb(0, STEP_CR9);

    // Early disarm: CR0 = IDLE (EN=0), then readback. Per-pass st[9]/
    // st[10] re-reads show whether it stopped the engine.
    wr(ICAP_CR0, ICAP_IDLE);
    for _ in 0..4096 {
        core::hint::spin_loop();
    }
    mb(3, ICAP_CR0.read_volatile());
    mb(0, STEP_DISARMED);

    // CR8 diagnostic (band/AFE selection wm0 inherits; read-only). If
    // this read traps, the mailbox record + step trace pinpoint it and
    // the capture stamps above survive.
    mb(6, ICAP_CR8.read_volatile());
    mb(0, STEP_CR8);
    stw(5, 0x1000_0006); // M6: all stamps in

    // fw0x: RELEASE the window grant. While ROUTE_GRANT_B is held
    // ("route type 1: ICAP0 owns the window"), MCU stores to the window
    // DROP — only the ICAP engine writes (fw0w/fw0x: wm0 provably alive,
    // living block rewritten every pass, yet the host read stale stream
    // residue at 0x097740 on both reads; fw0s's v7 markers landed clean
    // at the same address with NO route ever primed). The engine is
    // disarmed (CR0=IDLE), so releasing the grant only returns the
    // window to normal SYSRAM: MCU stores land again and the win-node
    // reads keep working (fw0s-era behavior, grant-free).
    wr(ROUTE_GRANT_B, 0);

    // fw10 (v15): guarded MAC-clock probe — AFTER the grant release, so
    // even if the store/read traps, the living block persists (window is
    // normal SYSRAM again) and the mailbox records cause+epc+step. The
    // readback is cached and re-stamped every pass (st[13]).
    mb(0, STEP_MAC_PRE);
    wr(MAC_CLK0, MAC_CLK_RXONLY);
    mb(0, STEP_MAC_POST);
    let mac_rd = MAC_CLK0.read_volatile();
    mb(0, STEP_MAC_RD);
    stw(13, mac_rd);

    // --- fw26 (v30): 0x83 read-map sweep (fw25's unlock: the WM MCU
    // reads 0x83 fine). 38 addresses -> living block st[20..57]; progress
    // st[58] stamped BEFORE each read (a bus hang freezes it at the fatal
    // index; 38 = all done). Controls first, then the w1700k-documented
    // RFINTF offsets (chain+0x7000 block), three speculative mt7922 A-die
    // mirrors (0x184 LO-kHz / 0xc04 VCO-band / 0xc68 synth-word mapped
    // into RFINTF as +0x7184/+0x7c04/+0x7c68), then the SX block:
    // chain-0 0x8300fc00..0x3c (fw25: 0xfc00 = SX0_FREQ_KHZ storage) and
    // chain-1 0x8301fc00..0x1c (the CHSET-trigger/DPD-scratch page —
    // READ-only; the HAZARD is on leaving WRITE values there).
    let sweep: [u32; 38] = [
        0x820e_3000,
        0x8300_00c4, // 0-1 controls: MAC clock, CSD +0xc4
        0x8300_7240,
        0x8300_7254,
        0x8300_7258,
        0x8300_7268,
        0x8300_726c,
        0x8300_728c,
        0x8300_72f0,
        0x8300_72f4,
        0x8300_730c, // 2-10 RFINTF
        0x8300_7184,
        0x8300_7c04,
        0x8300_7c68, // 11-13 A-die mirrors (guess)
        0x8300_fc00,
        0x8300_fc04,
        0x8300_fc08,
        0x8300_fc0c, // 14-17 SX c0
        0x8300_fc10,
        0x8300_fc14,
        0x8300_fc18,
        0x8300_fc1c,
        0x8300_fc20,
        0x8300_fc24,
        0x8300_fc28,
        0x8300_fc2c,
        0x8300_fc30,
        0x8300_fc34,
        0x8300_fc38,
        0x8300_fc3c, // 14-29 SX c0
        0x8301_fc00,
        0x8301_fc04,
        0x8301_fc08,
        0x8301_fc0c, // 30-37 SX c1
        0x8301_fc10,
        0x8301_fc14,
        0x8301_fc18,
        0x8301_fc1c,
    ];
    mb(0, STEP_SWEEP);
    for (i, &a) in sweep.iter().enumerate() {
        stw(58, i as u32);
        stw(20 + i, (a as *const u32).read_volatile());
    }
    stw(58, sweep.len() as u32);
    stw(67, 0xDE79_27AA); // sweep-buffer magic

    // --- fw33 (v37): FW-1 command-location probe, RISK-ORDERED.
    // fw32 (v36) hung the core on the FIRST 0x89-space access (the
    // TIMER read at 0x89020068: st[96]=1, no trap record => bus stall,
    // not an exception) — while fw29's single 0x89 read had worked. The
    // 0x89 (MCU/CIRQ/DBGIF) domain's accessibility is BOOT-DEPENDENT
    // (clock-gating suspect). So: the 18 SAFE-space probes first (0x004
    // SYSRAM / 0x7c / 0x82 / 0x022 ULM2 — all proven readable from wm0),
    // then the 7 0x89 probes (CIRQ SEL/MASK_CLR/MASK_SET/SOFT/NUM,
    // DBGIF_SW_IRQ, ASSERT_A — the mcu_irq.h MT7996 map; fw26 proved
    // MT6639's 0x83 matches MT7996 register-for-register, so these are
    // the prime candidates), then the 3 TIMER reads (also 0x89) LAST.
    // Progress st[96]: 11+i = safe probe i, 31+j = 0x89 probe j,
    // 41..43 = TIMER, 99 = done — a hang pinpoints the fatal read.
    // Values: safe -> st[71..88], 0x89 -> st[89..95], TIMER ->
    // st[68..70] (2^20 spins between the TIMER reads; monotonic =>
    // counter => absolute-rate timebase lead). Magic st[97].
    // If the MCU wrote a command before asserting MSIP (fw23: pending
    // during priming/capture), residuals show here.
    mb(0, STEP_PROBE);
    let fw1_safe: [u32; 18] = [
        0x0040_1400,
        0x0040_1404,
        0x0040_1408,
        0x0040_143c, // WF_SW_DEF: trace/+/action/FWOPMODE
        0x0040_7c00,
        0x0040_7c04,
        0x0040_7c08, // mt7922-sdr mailbox base/+4/+8
        0x0040_7c1c,
        0x0040_7c3c,
        0x0040_7c54, // MB_STATE / MB_CMD / MB_DONE
        0x7c01_9000,
        0x7c01_9014, // CCIF peer1 base + ACK
        0x820a_1000,
        0x820a_1014, // CCIF peer3 base + ACK
        0x0220_86dc,
        0x0220_877c,
        0x0220_8780, // ULM2 IRQ desc / IRQ5 desc / IRQ5 slot
        0x0223_fd40, // DMA descriptor live config (mcu_dma.h)
    ];
    for (i, &a) in fw1_safe.iter().enumerate() {
        stw(96, 11 + i as u32);
        stw(71 + i, (a as *const u32).read_volatile());
    }
    let fw1_89: [u32; 7] = [
        0x8901_0040,
        0x8901_0080,
        0x8901_0090,
        0x8901_00c0,
        0x8901_00d8,
        0x8905_009c,
        0x8901_8108, // CIRQ SEL/MASK_CLR/MASK_SET/SOFT/NUM, DBGIF_SW_IRQ, ASSERT_A
    ];
    for (j, &a) in fw1_89.iter().enumerate() {
        stw(96, 31 + j as u32);
        stw(89 + j, (a as *const u32).read_volatile());
    }
    // fw34 (v38): the TIMER reads (0x89020068 x3) are REMOVED — they
    // bus-hung the core in fw32 AND fw33 (st[96] frozen at 1/41, no
    // trap record) while fw29's single read worked: the TIMER page is
    // boot/state-dependent (2 of 3 hangs). Dropping them keeps the
    // handler test + MSIE + heartbeat running; the rate lead is
    // revisited separately. (TIMER_REG kept for reference.)
    stw(96, 50); // FW-1 probes complete
    stw(97, 0xDE79_27AA); // FW-1 probe-buffer magic

    // fw29 (v33): deterministic handler tests — replacing v31's
    // self-MSIP as the PRIMARY proof vehicle. fw28 showed the
    // self-assert produced no trap (st[66]=0, HB advancing, handler
    // dormant): mip.msip software-writes are a no-op on this core and
    // fw27's MSIP was the MCU's intermittent assertion. Exceptions
    // trap regardless of mie/mstatus — deterministic.
    //
    // Part 1: mip.msip writability probe — self-assert, read back,
    // record to st[15] (bit3=1 => writable; 0 => RO, confirming fw27's
    // MSIP was MCU-origin). The assert also arms part 3.
    core::arch::asm!("li t0, 8", "csrrs x0, mip, t0", out("t0") _, options(nostack));
    let mip_rd: usize;
    core::arch::asm!("csrr {m}, mip", m = out(reg) mip_rd, options(nostack, preserves_flags));
    stw(15, mip_rd as u32);
    // v56 (fw55): Parts 2+3 REMOVED from the observer flow. fw54 died
    // here: st[97] landed, st[16] did not — the deliberate_fault word
    // TRAPPED this boot (the boot-dependent lenient-decoding lesson,
    // fw36/fw37) and the handler did NOT recover (st[59..66]/st[17]/
    // [18] clean — a new failure mode; the mailbox was not read, so
    // the diagnosis is incomplete). The fault vehicle is a fw29-37
    // diagnostic relic, not needed for the survey: drop it, keep the
    // handler installed as a safety net, and leave MSIE MASKED during
    // the survey (fw52/53 already answered the MSIP question: no MCU
    // assertion during the probe loop — st[59..66] clean with MSIE
    // unmasked). deliberate_fault/TEST_ARM stay in the code for
    // reference (the handler's TEST_ARM path is unchanged).

    // --- fw36 (v39): DMA0 probe, wm0 side. fw35 (host-side survey)
    // proved MCU_DMA0 exists at 0x54000000 (INFO 0xBC001008: 8 TX /
    // 16 RX rings, PDA present) but the rings sit in reset and the
    // host write allowlist does NOT cover the 0x54 window — the
    // WM->host export path hinges on whether the WM CORE can reach
    // 0x54 at all. This block probes 9 DMA0/MEM_DMA reads from wm0
    // (values -> st[98..106], progress st[96] = 61+k, magic st[107]).
    // Placed LAST (after the handler test + MSIE) so a bus hang costs
    // only this block; every earlier record survives. Expected if
    // reachable: st[98] = 0xBC001008 (INFO), st[100] = 0x1010b870
    // (GLO_CFG), st[101..104] = TX0 BASE/CNT/CIDX/DIDX (0/0x200/0/0
    // per fw35), st[106] = MEM_DMA INFO (0x58000284 — engine-1
    // existence). A hang at 61 => the 0x54 space is host-only; the
    // export path is then closed from both sides (document it).
    stw(96, 55); // MSIE enabled, DMA0 probe starting
    let dma0_probe: [u32; 9] = [
        0x5400_0284, // INFO: [7:0] TX rings, [15:8] RX rings, [31] PDA
        0x5400_0110, // INT_STA (0 = clean)
        0x5400_0208, // GLO_CFG
        0x5400_0300, // TX0_BASE
        0x5400_0304, // TX0_CNT
        0x5400_0308, // TX0_CIDX
        0x5400_030c, // TX0_DIDX
        0x5400_0100, // CONN_HIF_RST
        0x5800_0284, // MEM_DMA (engine 1) INFO
    ];
    for (k, &a) in dma0_probe.iter().enumerate() {
        stw(96, 61 + k as u32);
        stw(98 + k, (a as *const u32).read_volatile());
    }
    stw(96, 70); // DMA0 probe complete
    stw(107, 0xDE79_27AA); // DMA0-probe magic

    // --- fw39 (v41): TX ring 6 configuration + one-descriptor publish.
    // fw37 published TX0 and the engine fetched the descriptor (TX_BUSY)
    // but stalled (DIDX=0): TX0 delivers to host RX0, which NOTHING
    // configures (fw38's ring map: the driver's event ring = RX qid 6,
    // MT7927_RXQ_MCU_WM=6, BASE=0x0b066000 CNT=512 — RX0 stays at the
    // reset default). Rings pair symmetrically (TX N -> RX N), so the
    // correct target is MCU TX ring 6 (registers 0x54000360-36c), which
    // delivers to the driver-configured host RX6. Same recipe: reset
    // pointers (RST_DTX_PTR bit6), BASE = the vendor ULM2 descriptor
    // area 0x0223fd40 (safe under wm0, non-cacheable), CNT = 8, publish
    // one descriptor (w0 = pool 0xe0400000 — TX reads the pool directly;
    // w1 halfword = LS0|64, DDONE clear; fence w,w; CIDX = 1), then
    // watch DIDX x3. DIDX 0->1 = consumed AND delivered = EXPORT
    // PROVEN; host RX6's DIDX advancing past the vendor-era residue
    // (fw38 saw 7) = the host-side confirmation. Read back everything (BASE/CNT/CIDX/GLO_CFG/
    // INT_STA/EXT_CTRL/RST + the descriptor words). Progress st[96]:
    // 71 RST, 72 BASE, 73 CNT, 74 desc w0, 75 desc w1, 76 fence,
    // 77 CIDX, 78..80 DIDX reads, 81 readbacks, 99 done; magic st[121].
    // Known unknowns: BASE/CNT encoding and whether prefetch matters
    // (EXT_CTRL reads 0) — a non-advancing DIDX records the full state
    // for the next iteration.
    // --- fw100 (v95): THE INTAKE CALL, ecall-aware. fw99 proved
    // the tail poll works (hook 0xe0022718, target 0xe002271a) and
    // the intake call chain executes ROM ecall services (5 skips;
    // the last had a0 = 0x0220039c = the api2 hook slot — a
    // notify/doorbell bridge) — but froze after the skips, most
    // likely because the handler's `csrw mie, zero` left interrupts
    // masked on the resume path (a wfi wait then never wakes).
    // v95: mie is banked at trap entry and restored on the ecall
    // skip; an 8-deep trap ring (st[40..47] epc / st[48..55] a0)
    // records every skip; and three ROM windows (0x00807000,
    // 0x00809400, 0x00813D00 — the fw98/fw99 ecall sites and the
    // FIFO-writer-hook region intake calls) are dumped read-only
    // before the call for offline disassembly.
    // Layout: 488 words at 0x00414000 (host 0x094000, magic
    // 0xDE794D00, gen 0x00620097): [0..8) header; [8..16) pre-reads;
    // [16..32) region dump 0xe0022700 (16 w); [32..39) slots {hook
    // first, polls, hook final, target, q_w0, q_w8, ctl};
    // [39..103) ROM 0x00807000 (64 w); [103..167) ROM 0x00809400
    // (64 w); [167..231) ROM 0x00813D00 (64 w); [231..251) entry0
    // pre-plant (20 w); [251..319) staging pre (68 w); [319..339)
    // entry0 post-plant; [339..341) counters {alloc, cur};
    // [341..361) post-call entry0 (0x5A5A5A5A at [341] = call
    // skipped); [361..377) post-call queue (16 w); [377..445)
    // post-call staging (68 w); [445..453) post-call regs {alloc,
    // cur, f058, f078, f070, f074, f05c, hook}; [453..469) region
    // dump after the call; [469..477) settle re-read; [477..485)
    // settle2 re-read; [485..489) ROM save-area CSRs (mstatus/
    // mepc/mcause/mtval @ 0x02208698); [489..497) save-area a0-a7
    // (@ 0x022086C4); [497..505) service record area 0x02209F80;
    // [505..509) slots {0x0220025C, 0x02200268, 0x022003E4,
    // 0x0220838C}; [509..511) {0x02200DF4, 0x02209E4C}; [511]
    // save-area sp slot (0x02208728). Word [5] = second done magic
    // (written last).
    for _ in 0..(1 << 25) {
        core::hint::spin_loop();
    }
    stw(96, 230);
    let dst = 0x0041_4000 as *mut u32;
    wr(dst, 0xDE79_4D00); // experiment magic
    wr(dst.add(1), 0x0062_0097); // gen marker (v95/fw100)
    wr(dst.add(2), 0xe002_2700); // region dump base
    wr(dst.add(3), 0xe002_7368); // entry0
    wr(dst.add(4), 0x0220_039c); // api2 hook slot
    wr(dst.add(5), 0); // second done magic (written last)
    wr(dst.add(6), 512);
    wr(dst.add(7), 0);

    // silent-init pre-sets (fw83 recipe) + pre-init disarm
    wr(0x0220_0670 as *mut u32, 0x0080_eb6e);
    wr(0xe002_4038 as *mut u32, 0xe002_7368);
    wr(0x8002_3090 as *mut u32, 0x400); // fw96: CR0=IDLE before init

    // init call (fw79's returning context)
    stw(96, 231);
    unsafe {
        core::arch::asm!(
            "addi sp, sp, -64",
            "sw ra, 0(sp)",
            "sw gp, 4(sp)",
            "sw s0, 8(sp)",
            "sw s1, 12(sp)",
            "sw s2, 16(sp)",
            "sw s3, 20(sp)",
            "sw s4, 24(sp)",
            "sw s5, 28(sp)",
            "sw s6, 32(sp)",
            "sw s7, 36(sp)",
            "sw s8, 40(sp)",
            "sw s9, 44(sp)",
            "sw s10, 48(sp)",
            "sw s11, 52(sp)",
            "lui t0, 0x2213",
            "addi t0, t0, -0x800",
            "mv gp, t0",
            "li a0, 0",
            "li a1, 0",
            "lui t0, 0xe0021",
            "addi t0, t0, -0x562",
            "jalr ra, t0, 0",
            "lw gp, 4(sp)",
            "lw ra, 0(sp)",
            "lw s0, 8(sp)",
            "lw s1, 12(sp)",
            "lw s2, 16(sp)",
            "lw s3, 20(sp)",
            "lw s4, 24(sp)",
            "lw s5, 28(sp)",
            "lw s6, 32(sp)",
            "lw s7, 36(sp)",
            "lw s8, 40(sp)",
            "lw s9, 44(sp)",
            "lw s10, 48(sp)",
            "lw s11, 52(sp)",
            "addi sp, sp, 64",
            out("t0") _,
            out("a0") _,
            out("a1") _,
        );
    }
    stw(95, 0xCAFE);
    // fw96 hardening #1: immediate post-init disarm
    wr(0x8002_3090 as *mut u32, 0x400);
    // wake RMW (fw75 recipe — keeps the block enabled)
    let wa = (0x7c08_f014 as *const u32).read_volatile() | 0xff00;
    wr(0x7c08_f014 as *mut u32, wa);
    let wb = (0x7c08_f044 as *const u32).read_volatile() | 0xff00;
    wr(0x7c08_f044 as *mut u32, wb);
    let stt = (0x7c08_f05c as *const u32).read_volatile() & !0x20u32;
    wr(0x7c08_f05c as *mut u32, stt);
    for _ in 0..(1 << 18) {
        core::hint::spin_loop();
    }
    // fw96 hardening #2: re-disarm + header self-heal
    wr(0x8002_3090 as *mut u32, 0x400);
    if dst.read_volatile() != 0xDE79_4D00 {
        wr(dst, 0xDE79_4D00);
        wr(dst.add(1), 0x0062_0097);
        wr(dst.add(2), 0xe002_2700);
        wr(dst.add(3), 0xe002_7368);
        wr(dst.add(4), 0x0220_039c);
        wr(dst.add(6), 512);
        wr(dst.add(7), 0);
    }

    stw(107, 0);
    let mut mism = 0u32;
    macro_rules! dump {
        ($off:expr, $src:expr, $n:expr, $sec:expr) => {{
            stw(101, $sec);
            for j in 0..$n {
                stw(100, j);
                let v = (($src + j * 4) as *const u32).read_volatile();
                wr(dst.add($off + j as usize), v);
                if dst.add($off + j as usize).read_volatile() != v {
                    mism += 1;
                }
            }
        }};
    }
    macro_rules! rd {
        ($off:expr, $addrs:expr, $sec:expr) => {{
            stw(101, $sec);
            for (i, &a) in $addrs.iter().enumerate() {
                stw(100, i as u32);
                wr(dst.add($off + i), (a as *const u32).read_volatile());
            }
        }};
    }

    // pre-reads (section 1)
    stw(96, 233);
    rd!(
        8,
        &[
            0x7c08_f058u32,
            0x7c08_f078,
            0x7c08_f048,
            0x7c08_f05c,
            0x7c08_f070,
            0x7c08_f074,
            0x7c08_f014,
            0x7001_3014,
        ],
        1
    );

    // live region dump 0xe0022700 (section 2)
    stw(96, 234);
    dump!(16, 0xe002_2700, 16, 2);

    // ===== TAIL-AWARE: poll the api2 hook slot (section 3) =====
    stw(96, 235);
    wr(0x8002_3090 as *mut u32, 0x400);
    stw(101, 3);
    let hook0 = (0x0220_039c as *const u32).read_volatile();
    wr(dst.add(32), hook0);
    let mut hook = hook0;
    let mut polls = 0u32;
    while polls < 64 && !(0xe002_2700..0xe002_2800).contains(&hook) {
        for _ in 0..(1 << 22) {
            core::hint::spin_loop();
        }
        hook = (0x0220_039c as *const u32).read_volatile();
        polls += 1;
        stw(100, polls);
    }
    wr(dst.add(33), polls);
    wr(dst.add(34), hook);
    // the tail RE-ARMS the capture engine — re-disarm + settle +
    // header self-heal now that the tail's memset phase is done
    wr(0x8002_3090 as *mut u32, 0x400);
    for _ in 0..(1 << 18) {
        core::hint::spin_loop();
    }
    wr(0x8002_3090 as *mut u32, 0x400);
    if dst.read_volatile() != 0xDE79_4D00 {
        wr(dst, 0xDE79_4D00);
        wr(dst.add(1), 0x0062_0097);
        wr(dst.add(2), 0xe002_2700);
        wr(dst.add(3), 0xe002_7368);
        wr(dst.add(4), 0x0220_039c);
        wr(dst.add(6), 512);
        wr(dst.add(7), 0);
    }
    // runtime target choice from the CONFIRMED hook value
    let mut target = 0u32;
    if (0xe002_2700..0xe002_2800).contains(&hook) {
        let lo = ((hook + 2) as *const u16).read_volatile() as u32;
        let hi = ((hook + 4) as *const u16).read_volatile() as u32;
        target = if lo | (hi << 16) == 0xe002_6937 {
            hook + 2
        } else {
            hook
        };
    }
    wr(dst.add(35), target);
    wr(dst.add(36), (0xe002_64fc as *const u32).read_volatile());
    wr(dst.add(37), (0xe002_6504 as *const u32).read_volatile());
    wr(dst.add(38), (0x7c05_b150 as *const u32).read_volatile());

    // ROM window dumps (sections 16/17/18) — read-only; a load
    // fault here parks with st[96]=234 (ROM readability question)
    dump!(39, 0x0080_7000, 64, 16);
    dump!(103, 0x0080_9400, 64, 17);
    dump!(167, 0x0081_3D00, 64, 18);

    // entry0 pre-plant (section 4) + staging pre (section 5)
    stw(96, 236);
    dump!(231, 0xe002_7368, 20, 4);
    stw(96, 237);
    dump!(251, 0xe002_6774, 68, 5);

    // plant the test message (section 6)
    stw(96, 238);
    wr(0x8002_3090 as *mut u32, 0x400);
    let e0 = 0xe002_7368 as *mut u32;
    wr(e0, 0x0020_0001); // in_use=1, size=0x20
    wr(e0.add(1), 0); // w4=0
    wr(e0.add(2), 2); // type=2
    wr(e0.add(3), 0xCA51); // w12 marker (u16 at +12 = low halfword)
    for j in 4..20 {
        wr(e0.add(j), 0);
    }
    // post-plant readback (section 7) + counters
    stw(96, 239);
    dump!(319, 0xe002_7368, 20, 7);
    rd!(339, &[0xe002_64f8u32, 0xe002_64f4], 7);

    // fw99: RE-PLANT entry 0 immediately before the call (fw97-99
    // saw the plant wiped between section 6 and the section-7
    // readback — a second wipe source beyond the tail's memset).
    wr(e0, 0x0020_0001);
    wr(e0.add(1), 0);
    wr(e0.add(2), 2);
    wr(e0.add(3), 0xCA51);

    // ===== THE INTAKE CALL (section 8) — only with a valid target =====
    stw(96, 240);
    wr(0x8002_3090 as *mut u32, 0x400);
    if (0xe002_2700..0xe002_2800).contains(&target) {
        unsafe {
            core::arch::asm!(
                "addi sp, sp, -64",
                "sw ra, 0(sp)",
                "sw gp, 4(sp)",
                "sw s0, 8(sp)",
                "sw s1, 12(sp)",
                "sw s2, 16(sp)",
                "sw s3, 20(sp)",
                "sw s4, 24(sp)",
                "sw s5, 28(sp)",
                "sw s6, 32(sp)",
                "sw s7, 36(sp)",
                "sw s8, 40(sp)",
                "sw s9, 44(sp)",
                "sw s10, 48(sp)",
                "sw s11, 52(sp)",
                "lui t0, 0x2213",
                "addi t0, t0, -0x800",
                "mv gp, t0",
                "mv a0, t2",
                "jalr ra, t1, 0",
                "lw gp, 4(sp)",
                "lw ra, 0(sp)",
                "lw s0, 8(sp)",
                "lw s1, 12(sp)",
                "lw s2, 16(sp)",
                "lw s3, 20(sp)",
                "lw s4, 24(sp)",
                "lw s5, 28(sp)",
                "lw s6, 32(sp)",
                "lw s7, 36(sp)",
                "lw s8, 40(sp)",
                "lw s9, 44(sp)",
                "lw s10, 48(sp)",
                "lw s11, 52(sp)",
                "addi sp, sp, 64",
                in("t1") target,
                in("t2") 0xe002_7368u32,
                out("t0") _,
                out("a0") _,
            );
        };
    } else {
        wr(dst.add(341), 0x5A5A_5A5A);
    }
    // the call returned (or trapped/hung — the trap ring st[40..55]
    // + st[59..66] record every skip; the pre-call log is complete)
    stw(96, 241);

    // post-call entry0 (section 9) + queue (10) + staging (11)
    dump!(341, 0xe002_7368, 20, 9);
    stw(96, 242);
    dump!(361, 0xe002_64fc, 16, 10);
    stw(96, 243);
    dump!(377, 0xe002_6774, 68, 11);

    // post-call regs (section 12) + region after (13)
    stw(96, 244);
    rd!(
        445,
        &[
            0xe002_64f8u32,
            0xe002_64f4,
            0x7c08_f058,
            0x7c08_f078,
            0x7c08_f070,
            0x7c08_f074,
            0x7c08_f05c,
            0x0220_039c,
        ],
        12
    );
    stw(96, 245);
    dump!(453, 0xe002_2700, 16, 13);

    // settle + re-read (section 14)
    for _ in 0..(1 << 21) {
        core::hint::spin_loop();
    }
    stw(96, 246);
    wr(0x8002_3090 as *mut u32, 0x400);
    rd!(
        469,
        &[
            0xe002_7368u32,
            0xe002_736c,
            0xe002_7370,
            0xe002_7374,
            0xe002_64f8,
            0xe002_64f4,
            0xe002_64fc,
            0xe002_6774,
        ],
        14
    );

    // settle2 + re-read2 (section 15)
    for _ in 0..(1 << 21) {
        core::hint::spin_loop();
    }
    stw(96, 248);
    rd!(
        477,
        &[
            0xe002_7368u32,
            0xe002_736c,
            0xe002_7370,
            0xe002_7374,
            0xe002_64f8,
            0xe002_64f4,
            0xe002_64fc,
            0xe002_6774,
        ],
        15
    );

    // fw101 section 16: the ROM save area + the service-written
    // areas (what the delegated vendor service saw and left)
    stw(96, 249);
    rd!(
        485,
        &[
            0x0220_8698u32, // mstatus
            0x0220_869C,    // mepc
            0x0220_86A0,    // mcause
            0x0220_86A4,    // mtval
            0x0220_86C4,    // a0
            0x0220_86C8,    // a1
            0x0220_86CC,    // a2
            0x0220_86D0,    // a3
            0x0220_86D4,    // a4
            0x0220_86D8,    // a5
            0x0220_86DC,    // a6
            0x0220_86E0,    // a7
            0x0220_9F80,    // service record area (8 words)
            0x0220_9F84,
            0x0220_9F88,
            0x0220_9F8C,
            0x0220_9F90,
            0x0220_9F94,
            0x0220_9F98,
            0x0220_9F9C,
            0x0220_025C, // handler slot (ROM trampoline)
            0x0220_0268, // sec-0 handler pointer
            0x0220_03E4, // service callback slot
            0x0220_838C, // service result slot
            0x0220_0DF4, // service result slot 2
            0x0220_9E4C, // service flag
            0x0220_8728, // save-area sp slot
        ],
        16
    );

    stw(107, mism);
    // done: double-placed magic (st[121] + window word [5])
    wr(dst.add(5), 0xDE79_4D00);
    stw(121, 0xDE79_4D00);
    stw(100, 512);
    stw(96, 250);

    // Heartbeat loop: SELF-HEALING living block (fw0s-proven page
    // 0x417740) — every pass rewrites the idempotent words (M1-M6/gen/
    // HB/magic) and re-reads CR9/CR0. After the disarm the engine is
    // stopped, so the block persists; a pre-disarm clobber is healed on
    // the next pass, and a pre-disarm TRAP is covered by the stride-8
    // mailbox diagnostics. A changing st[7] between host reads proves
    // wm0 is alive.
    mb(0, STEP_LOOP);
    loop {
        HB = HB.wrapping_add(1);
        stw(0, 0x1000_0001);
        stw(1, 0x1000_0002);
        stw(2, 0x1000_0003);
        stw(3, 0x1000_0004);
        stw(4, 0x1000_0005);
        stw(5, 0x1000_0006);
        stw(6, 0x2000_005f);
        stw(7, HB);
        // fw80 (v75): the CR9/CR0 re-reads are GONE — the patch init
        // (fw79+) gates the 0x8002 ICAP space, and re-reading CR9 every
        // pass trapped wm0 in an infinite fault-retry loop (mcause 5 at
        // the CR9 load, HB frozen at 1). st[10]/st[11] stay one-shot.
        stw(12, 0xDE79_27AA);
        stw(13, mac_rd);
        stw(14, s0);
        // fw26 (v30): the sweep buffer (st[20..57]), progress (st[58]),
        // trap context (st[59..66]) and magic (st[67]) are one-shot —
        // written after the disarm, when the page is stable; not re-stamped.
        // Spin delay instead of `wfi`: with no interrupt sources wired
        // in FW-0 a wfi would park the core and freeze the heartbeat,
        // making liveness unobservable from the host. fw66 (v63): the
        // spin drops 2^20 -> 2^15 (~4 ms/pass measured in fw64) so the
        // chunk mailbox polls at ~250 Hz — the heartbeat stays
        // observable (st[7] changes ~250x/s) and chunk latency stays
        // low.
        for _ in 0..(1 << 15) {
            core::hint::spin_loop();
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { asm!("wfi") };
    }
}

unsafe extern "C" {
    static __bss_start: u8;
    static __bss_end: u8;
    /// fw28 (v32): top of wm0.ld's .stack (NOLOAD, 4 KiB above .bss) —
    /// an absolute linker symbol; `la sp, _stack_top` initializes the
    /// stack for the register-saving trap handler.
    static _stack_top: u8;
}
