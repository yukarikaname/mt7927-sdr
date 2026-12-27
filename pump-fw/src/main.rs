//! MT6639 pump firmware — clean-room RISC-V op-table interpreter.
//! (docs/architecture.md; op-table: tools/pump_ops.py)
//!
//! Runs BESIDE the stock vendor WM: loaded inside the rebuilt patch
//! section 0 at 0x911b80 (ULM gap, census-verified free), entered by the
//! gated stub hooked into the patch event-dispatch slot [gp-0xa3a0].
//! Executes the ICAP capture op-table against WF registers, reporting
//! progress to the host-readable status block at MCU 0x00415000 = host
//! BAR0 0x095000 (host reads via rawbar while the WM runs).
//!
//! Context contract: the dispatcher calls us like any C handler. _start
//! saves sp/ra/mtvec/mie/mstatus into the status block, switches to a
//! dedicated pump stack (in the ULM gap), masks interrupts, and installs
//! a recording trap vector. MODE=HALT (ops.bin header): spin forever —
//! the WM freezes; the host collects evidence then power-cycles.
//! MODE=RET: restore every saved register/CSR and return a0=0 — WiFi
//! survives and the pump is re-triggerable.
//!
//! CLEAN-ROOM: original code from this project's own register sequence,
//! the hardware-confirmed MT6639 map and the MIT w1700k reference order.
//! No Kismet GPL code.

#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;

// --- status block (MCU 0x00415000 = host 0x095000) ---
const STATUS: u32 = 0x0041_5000;
const S_MAGIC: u32 = 0; // 0xDE7927A7 once entered
const S_VERSION: u32 = 4; // pump-fw version
const S_PHASE: u32 = 8; // see PH_* below
const S_OPIDX: u32 = 12; // current op index
const S_OPCODE: u32 = 16; // current op code
const S_OPADDR: u32 = 20; // current op a0
const S_OPARG: u32 = 24; // current op a1
const S_CR9: u32 = 28; // ICAP CR9 (beat count) snapshot at done
                       // The following offsets are written/read by the _start / pump_trap asm
                       // (hardcoded there); the consts document them for the host-side reader.
#[allow(dead_code)]
const S_CAUSE: u32 = 32; // trap mcause
#[allow(dead_code)]
const S_EPC: u32 = 36; // trap mepc
#[allow(dead_code)]
const S_MTVEC: u32 = 40; // saved caller mtvec
#[allow(dead_code)]
const S_MIE: u32 = 44; // saved caller mie
#[allow(dead_code)]
const S_MSTATUS: u32 = 48; // saved caller mstatus
#[allow(dead_code)]
const S_SP: u32 = 52; // saved caller sp
#[allow(dead_code)]
const S_RA: u32 = 56; // saved caller ra
const S_POLLS: u32 = 60; // poll-timeout count
#[allow(dead_code)]
const S_RUNS: u32 = 64; // entry counter (ops run per entry; host observability)

const MAGIC: u32 = 0xDE79_27A7;
const VERSION: u32 = 1;

// phases
const PH_ENTERED: u32 = 1;
const PH_RUNNING: u32 = 2;
const PH_DONE: u32 = 0xEE;
const PH_TRAPPED: u32 = 0xFF;
const PH_BADHDR: u32 = 0xBB;
const PH_POLLTO: u32 = 0xDD; // set on poll timeout (ops continue; S_POLLS counts)

const ICAP_CR9: u32 = 0x8002_30B4; // write-pointer / beat counter (read-only)
const ICAP_CR0: u32 = 0x8002_3090; // control (OP_PCOUNT busy poll)
const ICAP_CAPTURE_BUSY: u32 = 0x2; // CR0 bit1

// ops blob header (tools/pump_ops.py --emit-blob): {magic, mode, count}
const OPS_MAGIC: u32 = 0x3150_4F4D; // "MOP1" LE
#[allow(dead_code)]
const MODE_RET: u32 = 0;
const MODE_HALT: u32 = 1;

static OPS_BLOB: &[u8] = include_bytes!("ops.bin");

// K-gate (ONE-SHOT), SYSRAM-BASED: the op-table runs on entry K_GATE
// exactly — every other entry takes the skip path (fast; the GP-service hook
// fires thousands of times per second under traffic).
//
// WHY NOT .data: the in-section pump lives in the PATCH area (ILM) — writes
// to its .data are silently DROPPED at runtime (exp232e: 636k entries,
// .data RUNS stuck at 0+1, K_GATE=30k never reached; exp232a's K_GATE=1
// "worked" only because the stuck counter (always reads 0 -> 1) matched).
// The status block (SYSRAM 0x415000+) is proven writable (magic/phase/
// runs/marker all land), so the gate lives there too:
//   word17 0x415044 = baseline magic 0xC0DEB002 (set on first entry)
//   word18 0x415048 = baseline status-runs value
//   word19 0x41504C = done flag (ops ran)
// delta = status_runs - baseline. exp247 CYCLIC RE-ARM gate (three
// checks, in order):
//   (1) MIN-GAP: skip when fewer than MIN_GAP entries since the last
//       completion (G_LAST word, stamped at ops end) — bounds the burst
//       re-calls the stub's modulo window would otherwise make. First
//       run: G_LAST is garbage -> g random huge -> passes.
//   (2) FLOOR: never before delta >= K_GATE-1 — the modulo alone would
//       fire mid-boot-burst (delta~847); the floor keeps ops out of WM
//       boot (ops during boot collide with WM init and kill the load ->
//       hardware init failed).
//   (3) MODULO: fire when (delta-(K_GATE-1)) mod CYC_PERIOD < CYC_RANGE
//       — ONE capture window per CYC_PERIOD entries, forever. The stub
//       mirrors checks (2)+(3) exactly (build_patch_image2), so pump
//       calls only happen inside a window; the gap gate turns the
//       window's burst into ops-once.
// After the ops, the pump stamps G_LAST = runs (word46 0x4150B8 — clear
// of the OP_LOG readback words 24-45). Churn resilience: re-baseline
// restarts delta (floor holds until K again); a clobbered G_LAST makes
// g random -> passes (P(false skip) ~ MIN_GAP/2^32).
// K_GATE=50_000 (exp244/245/246 proven): > worst boot burst ~40k; the
// fire script drives entry flow (kicks/scans) to carry delta through.
// THE CONSTANTS MUST MATCH build_patch_image2.STUB_K_GATE / .CYC_PERIOD
// / .CYC_RANGE.
const K_GATE: u32 = 50_000;
// Cyclic window — MUST match build_patch_image2.CYC_PERIOD / .CYC_RANGE.
const CYC_PERIOD: u32 = 4_096;
const CYC_RANGE: u32 = 32;
// Minimum entries between captures (burst + per-kick rate bound).
const MIN_GAP: u32 = 2048;
// runs-at-last-completion (word46; clear of OP_LOG w24-45).
const G_LAST: u32 = 0x0041_50B8;
const PH_SKIPPED: u32 = 0xF0;
const G_BASE_MAGIC: u32 = 0x0041_5044;
const G_BASE_RUNS: u32 = 0x0041_5048;
const G_DONE: u32 = 0x0041_504C;
const BASE_MAGIC_VAL: u32 = 0xC0DE_B002;
// TAGGED done flag — exp232f lesson: SYSRAM is RANDOM garbage after
// mcu_restart, so an untagged `!= 0` done check skipped EVERY entry
// (635k entries, phase 0xF0 forever, baseline never set).
const DONE_VAL: u32 = 0xC0DE_B003;
// Diagnostics (written once at baseline setup / every 4096 entries):
const G_DIAG_DONE0: u32 = 0x0041_5054; // word21: initial G_DONE value
const G_DIAG_MAGIC0: u32 = 0x0041_5058; // word22: initial G_BASE_MAGIC value
const G_DIAG_DELTA: u32 = 0x0041_505C; // word23: delta progress (every 4096)

// _start: save caller context -> mask IRQs -> dedicated stack -> trap
// vector -> run. STATUS base via lui 0x415 (0x00415000). The RET path
// (fall-through after pump_run returns) restores everything and jumps to
// the caller's ra with a0=0. HALT never reaches it.
global_asm!(
    ".section .text.entry, \"ax\"",
    ".globl _start",
    ".type _start, @function",
    "_start:",
    "  lui  t3, 0x415",
    "  sw   sp,  52(t3)",
    "  sw   ra,  56(t3)",
    "  csrr t1, mtvec",
    "  sw   t1,  40(t3)",
    "  csrr t1, mie",
    "  sw   t1,  44(t3)",
    "  csrr t1, mstatus",
    "  sw   t1,  48(t3)",
    "  csrw mie, zero",
    "  csrc mstatus, 8",
    "  la   sp, _stack_top",
    "  la   t0, pump_trap",
    "  csrw mtvec, t0",
    "  call pump_run",
    // RET path: restore caller context, a0 = 0, jump to caller.
    "  lui  t3, 0x415",
    "  lw   t1, 40(t3)",
    "  csrw mtvec, t1",
    "  lw   t1, 44(t3)",
    "  csrw mie, t1",
    "  lw   t1, 48(t3)",
    "  csrw mstatus, t1",
    "  lw   sp, 52(t3)",
    "  li   a0, 0",
    "  lw   t0, 56(t3)",
    "  jr   t0",
);

// Trap: record mcause/mepc + PH_TRAPPED, then halt (a trapped pump must
// NOT return into the WM — the context is unreliable). Clobbers t0/t1/t3
// only (trap context lives in CSRs).
global_asm!(
    ".section .text.trap, \"ax\"",
    ".globl pump_trap",
    ".type pump_trap, @function",
    ".align 2",
    "pump_trap:",
    "  csrr t0, mcause",
    "  csrr t1, mepc",
    "  lui  t3, 0x415",
    "  sw   t0, 32(t3)",
    "  sw   t1, 36(t3)",
    "  li   t0, 0xFF",
    "  sw   t0,  8(t3)",
    "1: j    1b",
);

mod mmio {
    /// Volatile 32-bit read (documented WF-register / SYSRAM addresses
    /// only — deliberate, same discipline as the rest of pump-fw).
    pub fn read32(addr: u32) -> u32 {
        unsafe { core::ptr::read_volatile(addr as *const u32) }
    }

    /// Volatile 32-bit write.
    pub fn write32(addr: u32, val: u32) {
        unsafe { core::ptr::write_volatile(addr as *mut u32, val) }
    }
}

fn word(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

extern "C" {
    static __bss_start: u8;
    static __bss_end: u8;
}

fn bss_clear() {
    let start = core::ptr::addr_of!(__bss_start) as usize;
    let end = core::ptr::addr_of!(__bss_end) as usize;
    let mut p = start as *mut u8;
    while (p as usize) < end {
        // SAFETY: range comes from linker-provided bss symbols (pump.ld).
        unsafe {
            p.write_volatile(0);
            p = p.add(1);
        }
    }
}

fn halt_forever() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

/// The pump body. Called from _start with IRQs masked, mtvec=pump_trap,
/// sp=_stack_top. Returns only in MODE_RET (HALT spins forever).
#[no_mangle]
extern "C" fn pump_run() {
    {
        bss_clear();
        mmio::write32(STATUS + S_MAGIC, MAGIC);
        mmio::write32(STATUS + S_VERSION, VERSION);
        mmio::write32(STATUS + S_POLLS, 0);
        // Entry counter (status word, observability).
        let runs = mmio::read32(STATUS + S_RUNS);
        mmio::write32(STATUS + S_RUNS, runs.wrapping_add(1));
        // exp247 cyclic gate (1): MIN-GAP since the last completion —
        // silent skip (no phase write; the terminal 0xEE persists).
        if runs.wrapping_sub(mmio::read32(G_LAST)) < MIN_GAP {
            return;
        }
        if mmio::read32(G_BASE_MAGIC) != BASE_MAGIC_VAL {
            mmio::write32(G_DIAG_DONE0, mmio::read32(G_DONE));
            mmio::write32(G_DIAG_MAGIC0, mmio::read32(G_BASE_MAGIC));
            mmio::write32(G_BASE_MAGIC, BASE_MAGIC_VAL);
            mmio::write32(G_BASE_RUNS, runs);
            mmio::write32(STATUS + S_PHASE, PH_SKIPPED);
            return;
        }
        let delta = runs.wrapping_sub(mmio::read32(G_BASE_RUNS));
        if delta & 0xFFF == 0 {
            mmio::write32(G_DIAG_DELTA, delta);
        }
        // exp247 cyclic gate (2)+(3): FLOOR (never before K-1 — boot
        // protection) then MODULO window (one capture per CYC_PERIOD
        // entries). Silent skips.
        if delta < K_GATE - 1 {
            return;
        }
        if delta.wrapping_sub(K_GATE - 1) & (CYC_PERIOD - 1) >= CYC_RANGE {
            return;
        }
        mmio::write32(G_DONE, DONE_VAL); // observability tag (not a gate)
        mmio::write32(STATUS + S_PHASE, PH_ENTERED);

        let magic = word(OPS_BLOB, 0);
        let mode = word(OPS_BLOB, 4);
        let count = word(OPS_BLOB, 8) as usize;
        if magic != OPS_MAGIC || count == 0 || 12 + count * 20 > OPS_BLOB.len() {
            mmio::write32(STATUS + S_PHASE, PH_BADHDR);
            halt_forever();
        }
        mmio::write32(STATUS + S_PHASE, PH_RUNNING);

        for i in 0..count {
            let o = 12 + i * 20;
            let code = word(OPS_BLOB, o);
            let a0 = word(OPS_BLOB, o + 4);
            let a1 = word(OPS_BLOB, o + 8);
            let a2 = word(OPS_BLOB, o + 12);
            let a3 = word(OPS_BLOB, o + 16);
            mmio::write32(STATUS + S_OPIDX, i as u32);
            mmio::write32(STATUS + S_OPCODE, code);
            mmio::write32(STATUS + S_OPADDR, a0);
            mmio::write32(STATUS + S_OPARG, a1);
            match code {
                0 => {} // OP_NOP
                1 => {
                    // OP_RMW: mem[a0] = (mem[a0] & ~a1) | a2
                    let v = mmio::read32(a0);
                    mmio::write32(a0, (v & !a1) | a2);
                }
                2 => mmio::write32(a0, a1), // OP_WR
                3 => {
                    // OP_CALL placeholder: fn==0 skips (window-capture route
                    // needs no firmware calls); real fn calls come after RE.
                }
                4 => {
                    // OP_POLL: spin until (mem[a0] & a1) == a2, up to a3
                    // iterations (a3 = the op's tos word). Timeout: count
                    // + continue.
                    let mut n = a3;
                    loop {
                        if (mmio::read32(a0) & a1) == a2 {
                            break;
                        }
                        n = n.wrapping_sub(1);
                        if n == 0 {
                            let p = mmio::read32(STATUS + S_POLLS);
                            mmio::write32(STATUS + S_POLLS, p + 1);
                            mmio::write32(STATUS + S_PHASE, PH_POLLTO);
                            break;
                        }
                    }
                }
                5 => {
                    // OP_DELAY ~a0 microseconds: crude busy loop (order-of-
                    // magnitude pacing only; the sequence tolerates drift).
                    let mut n = a0.saturating_mul(64);
                    while n > 0 {
                        core::hint::spin_loop();
                        n -= 1;
                    }
                }
                6 => {
                    // OP_LOG (exp235 diagnostics): log mem[a0] into STATUS
                    // word a1 (a1 >= 24 -> 0x415060+, outside the gate words
                    // 17-19 and marker word 20). Readback proves whether the
                    // config writes took effect (the exp234 constant zones
                    // need register-level verification).
                    let v = mmio::read32(a0);
                    mmio::write32(STATUS + 4 * a1, v);
                }
                8 => {
                    // OP_XFER {a0=src, a1=dst}: mem[dst] = mem[src].
                    // Used by the timing variant to copy free-running
                    // counter reads into the host-readable mailbox scratch
                    // slots (the capture window and the status block cannot
                    // hold them: window stores drop, status is capture-
                    // clobbered).
                    let v = mmio::read32(a0);
                    mmio::write32(a1, v);
                }
                9 => {
                    // OP_PCOUNT {a0=slot, a1=tos}: poll ICAP CR0 CAPTURE-
                    // busy until clear (or tos exhausted) and write the
                    // REMAINING count into mem[a0]. The count is a
                    // relative clock: every iteration costs the same few
                    // instructions + one CR0 bus read, so count ratios
                    // between captures measure duration ratios — the RATE0
                    // m law (m=3..0 => 8:1 durations) without any absolute
                    // time source (none exists on MT6639: exp264).
                    let mut n = a1;
                    loop {
                        if (mmio::read32(ICAP_CR0) & ICAP_CAPTURE_BUSY) == 0 {
                            break;
                        }
                        n = n.wrapping_sub(1);
                        if n == 0 {
                            break;
                        }
                    }
                    mmio::write32(a0, n);
                }
                _ => {
                    mmio::write32(STATUS + S_PHASE, PH_BADHDR);
                    halt_forever();
                }
            }
        }

        mmio::write32(STATUS + S_CR9, mmio::read32(ICAP_CR9));
        mmio::write32(STATUS + S_PHASE, PH_DONE);
        // exp247: stamp the min-gap counter (runs-at-completion) so the
        // next CYC_PERIOD entries' burst calls skip until the gap expires.
        mmio::write32(G_LAST, runs);
        if mode == MODE_HALT {
            halt_forever();
        }
        // MODE_RET: fall back into _start's restore block.
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    // No formatting (no_std, panic=abort): record + halt.
    mmio::write32(STATUS + S_PHASE, PH_TRAPPED);
    halt_forever()
}
