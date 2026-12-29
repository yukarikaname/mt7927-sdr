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
//!
//! FW_START jumps here (override address 0x0091c000, decoded from the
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
///   st[6]  generation 0x2000001F (v15/fw27)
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
///   st[15..19] retired (fw25's spins/SX readbacks; cleared at fresh-run)
///   st[20..57] fw26 (v30) 0x83 read-map sweep values (38 addresses,
///          order in the `sweep` array; controls first, SX chain-1 last)
///   st[58] sweep progress: stamped i BEFORE read i; 38 = all done;
///          a bus hang freezes it at the fatal index
///   st[59..65] trap context (v30/fw26 interrupt path): mcause, mepc,
///          mscratch, a0..a3
///   st[66] interrupt count (v30/fw26: MSIP fires recorded)
///   st[67] sweep-buffer magic 0xDE7927AA (one-shot, after the sweep)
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

static mut HB: u32 = 0;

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
unsafe extern "C" fn trap_handler() {
    // fw23 (v27): mask ALL per-source interrupts first. For exceptions
    // this makes the park stick; for fw26's interrupts it also guarantees
    // the MRET resume cannot re-trap (a level-pending MSIP needs its
    // per-source enable, which stays clear until something re-arms it).
    core::arch::asm!("csrw mie, zero", options(nostack));
    let cause: usize;
    let epc: usize;
    let scratch: usize;
    let (a0, a1, a2, a3): (usize, usize, usize, usize);
    core::arch::asm!(
        "csrr {cause}, mcause",
        "csrr {epc}, mepc",
        "csrr {scratch}, mscratch",
        "mv {a0}, a0",
        "mv {a1}, a1",
        "mv {a2}, a2",
        "mv {a3}, a3",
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
    if cause & 0x8000_0000 != 0 {
        // fw26 (v30): INTERRUPT — record the full trap context into the
        // living block (st[59..65]) + count (st[66]), then MRET-resume:
        // the FW-1 service question "park vs resume" answered on silicon.
        // Per-source mie is already clear above, so resume is safe even
        // with a level-pending MSIP; one capture per boot by design.
        ST.add(59).write_volatile(cause as u32);
        ST.add(60).write_volatile(epc as u32);
        ST.add(61).write_volatile(scratch as u32);
        ST.add(62).write_volatile(a0 as u32);
        ST.add(63).write_volatile(a1 as u32);
        ST.add(64).write_volatile(a2 as u32);
        ST.add(65).write_volatile(a3 as u32);
        let n = ST.add(66).read_volatile();
        ST.add(66).write_volatile(n.wrapping_add(1));
        core::arch::asm!("mret", options(nostack));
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
    stw(6, 0x2000_001F); // generation v14 (fw26)
    stw(8, 0); // clear stale local trap cause
    stw(9, 0); // clear stale local trap epc
               // fw26 (v30): clear the stale one-shot living-block slots — the
               // retired v29 SX readbacks [15..19], the sweep values [20..57],
               // progress [58], the trap context [59..66] and the buffer magic [67].
    for slot in 15..=67 {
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

    // fw27 (v31): SELF-MSIP — assert mip.msip (bit 3) ourselves, then
    // unmask MSIE. fw26's boot had no MSIP (the MCU's assertion is
    // intermittent), leaving the handler's record+resume path dormant.
    // If the core's MSIP is software-writable the trap is deterministic:
    // st[66]=1 + st[59]=0x80000003 + HB advancing across reads = the
    // FW-1 "park vs resume" answer (resume works). If st[66]=0, MSIP is
    // MCU-only (software writes ignored) and the command-location RE
    // stays the FW-1 path. One capture by design: the handler clears
    // per-source mie; nothing re-arms it this boot.
    core::arch::asm!("li t0, 8", "csrrs x0, mip, t0", out("t0") _, options(nostack));
    core::arch::asm!("li t0, 8", "csrw mie, t0", out("t0") _, options(nostack));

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
        stw(6, 0x2000_001F);
        stw(7, HB);
        stw(10, ICAP_CR9.read_volatile());
        stw(11, ICAP_CR0.read_volatile());
        stw(12, 0xDE79_27AA);
        stw(13, mac_rd);
        stw(14, s0);
        // fw26 (v30): the sweep buffer (st[20..57]), progress (st[58]),
        // trap context (st[59..66]) and magic (st[67]) are one-shot —
        // written after the disarm, when the page is stable; not re-stamped.
        // Spin delay (~2^20 iterations) instead of `wfi`: with no
        // interrupt sources wired in FW-0 a wfi would park the core and
        // freeze the heartbeat, making liveness unobservable from the
        // host.
        for _ in 0..(1 << 20) {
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
}
