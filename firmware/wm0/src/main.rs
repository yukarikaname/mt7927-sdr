//! wm0 — open WM-responder firmware for MT6639 (skeleton, FW-0).
//!
//! FW_START jumps here (override address 0x0091c000, decoded from the
//! vendor region table). FW-0 goal: prove a PLAIN replacement region 0
//! boots under the stock driver — set the host-visible readiness bits so
//! the driver's post-load poll passes, then idle. The command subset
//! (protocol.md §6) and DFE/ICAP ownership come in FW-1+.
//!
//! Build:  cargo build --release --target riscv32imac-unknown-none-elf
//!         (linker script wm0.ld; then wrap into a RAM image with
//!          firmware/proto's image::build — tooling lands with FW-0b)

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
/// the handler waits for the WM to advance FW_STATE (w1700k host.h:
/// state 1 = FW_DOWNLOAD through the starts, 2 = NORMAL_OPERATION,
/// 7 = RDY); a direct store from the N9 core may use a different bus
/// view of the CONN aperture than the ROM API uses, so call the ROM
/// function instead (the vendor WM does the same via the table).
#[inline(always)]
fn rom_fw_state_set(_value: u32) {
    // Value is fixed at 3 (FW_PWR_ON | FW_N9_ON) — hardcoded so the asm
    // block is self-contained.
    unsafe {
        // lui 0x838 + addi -740 = 0x837d1c; leaf call. ALL caller-saved
        // registers are declared clobbered: the ROM function uses a4/a5
        // internally, and fw0r proved an undeclared clobber misrouted a
        // marker store (M3 landed at a garbage address). Declaring every
        // caller-saved output forces the compiler to spill live values
        // across the call.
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

/// Heartbeat word the host can watch (MCU SYSRAM scratch — the capture
/// window status block is host-readable at BAR0 0x095000; reuse its
/// tail so existing tooling sees wm0 alive without new plumbing).
const HB_WORD: *mut u32 = 0x0041_5000 as *mut u32;

/// fw0g/fw0i discovery: the host command rings live in ULM2, outside the
/// host-visible SYSRAM window. MCU_DMA0 RX ring registers (BAR 0x2520/
/// 0x2530 = MCU 0x54000520/30) show RX ring 2 descriptor base
/// 0x0226ca00 and RX ring 3 base 0x0226cc80 (count 0x28, idx 0x27); the
/// descriptors point at payload slots 0x0226b8xx / 0x02269xxx (fw0i:
/// descriptor area static during the NIC_CAPA wait — payloads not yet
/// dumped). wm0 v4 copies the whole ring area (payloads + descriptors,
/// 0x02269f00..0x0226d800 = 3584 words) plus the ring registers
/// (0x54000500, 16 words — producer/consumer idx) into the capture
/// window (0x00414000 = host BAR0 0x094000) every heartbeat pass.
const DUMP_SRC: *const u32 = 0x0226_9f00 as *const u32;
/* 3520 words (13.75 KiB): RX2/RX3 payloads + descriptors, minus the last
 * 4 RX2 descriptor slots — the tail is reserved for the ring-regs copy
 * (words 3520-3535) and the marker block (words 3536-3547), all inside
 * the VERIFIED-mapped BAR range 0x94000-0x97840 (fw0q: markers at
 * MCU 0x00418000 / BAR 0x98000 read back zero — that BAR offset is
 * either unmapped or not RAM; do not use it). */
const DUMP_WORDS: usize = 3520;
const REGS_SRC: *const u32 = 0x5400_0500 as *const u32;
const REGS_WORDS: usize = 16; /* ring regs 0x54000500-0x5400053f */
const DUMP_DST: *mut u32 = 0x0041_4000 as *mut u32;

/// fw0p follow-up: the ring dump never showed up in the fw0n-era driver
/// state (window zero via BOTH rawbar and the win node — the read path is
/// fine, so wm0 either never booted or died before/inside the dump loop;
/// RDY=3 is ambiguous because 0x7c0600f0 may survive the load-cycle power
/// reset). Staged markers localize the stopping point:
///
///   word 0  M1 0x10000001  _start entry (after bss zero)
///   word 1  M2 0x10000002  after the direct RDY store
///   word 2  M3 0x10000003  after the ROM FW_STATE setter call
///   word 3  M4 0x10000004  after the first ULM2 probe read
///   word 4  M5 0x10000005  after the first dump write
///   word 5  M6 0x10000006  after the first full loop pass (spin done)
///   word 8  trap cause | 0x20000000
///   word 9  trap epc    | 0x30000000
///
/// At MCU 0x00417740 = host BAR0 0x097740 — inside the dump region but
/// past the shrunk dump (3520 words) and the ring-regs copy (words
/// 3520-3535), so nothing overwrites it, and inside the VERIFIED-mapped
/// BAR range 0x94000-0x97840 (fw0q proved MCU 0x00418000 / BAR 0x98000
/// reads back zero — unmapped or not RAM; do not use it).
const MARK_BASE: *mut u32 = 0x0041_7740 as *mut u32;

static mut HB: u32 = 0;

unsafe fn mark(slot: usize, value: u32) {
    MARK_BASE.add(slot).write_volatile(value);
}

/// Hardware trap handler: record mcause/mepc into the marker block, then
/// park. Installed as mtvec before any risky access, so a load/store fault
/// (e.g. an ULM2 read in an unexpected bus state) is visible from the host
/// instead of killing the core silently.
#[no_mangle]
unsafe extern "C" fn trap_handler() {
    let cause: usize;
    let epc: usize;
    core::arch::asm!(
        "csrr {cause}, mcause",
        "csrr {epc}, mepc",
        cause = out(reg) cause,
        epc = out(reg) epc,
        options(nostack, preserves_flags),
    );
    MARK_BASE
        .add(8)
        .write_volatile((cause as u32) | 0x2000_0000);
    MARK_BASE.add(9).write_volatile((epc as u32) | 0x3000_0000);
    loop {
        core::arch::asm!("wfi", options(nostack));
    }
}

/// Set the readiness bits and idle forever, heartbeatting.
///
/// # Safety
///
/// Entry point: runs once at `0x0091c000` after FW_START with no
/// initialized runtime. Writes MMIO at fixed lab addresses and never
/// returns.
#[no_mangle]
pub unsafe extern "C" fn _start() -> ! {
    // Zero bss (same contract as pump-fw: the loader does not).
    let bss_start = core::ptr::addr_of!(__bss_start) as usize;
    let bss_end = core::ptr::addr_of!(__bss_end) as usize;
    let mut bss = bss_start as *mut u8;
    while (bss as usize) < bss_end {
        bss.write_volatile(0);
        bss = bss.add(1);
    }

    // Install the trap handler FIRST (fw0p follow-up): from here on any
    // fault is recorded in the marker block instead of killing the core
    // silently (mtvec otherwise holds whatever the bootloader left).
    core::arch::asm!(
        "la t0, {handler}",
        "csrw mtvec, t0",
        handler = sym trap_handler,
        options(nostack, preserves_flags),
    );
    // fw0r: wm0 trapped on a MACHINE SOFTWARE INTERRUPT (mcause
    // 0x80000003) during the first spin — the MCU/patch signals the WM
    // core this way (the host-command delivery path, FW-1 territory).
    // Until a proper interrupt service exists, mask all machine
    // interrupts so wm0 keeps running (exceptions still trap and are
    // recorded; only interrupts are deferred).
    core::arch::asm!("csrw mie, zero", options(nostack));
    mark(0, 0x1000_0001); // M1: entered _start
    mark(6, 0x2000_0007); // generation marker: fresh v7+ run (overwrites
                          // any stale dump residue in this slot)
    mark(8, 0); // clear stale trap cause
    mark(9, 0); // clear stale trap epc

    // Readiness: FW_PWR_ON | FW_N9_ON so the driver's N9_RDY poll passes.
    // Direct store first (host/MCU view), then the ROM API setter (the
    // view the vendor WM uses to advance FW_STATE — the fw0d trace
    // shows the MCU's FW_START ack waits ~3 s for it).
    MT_CONN_ON_MISC.write_volatile(MT_CONN_ON_MISC.read_volatile() | FW_PWR_ON | FW_N9_ON);
    mark(1, 0x1000_0002); // M2: RDY store done
    rom_fw_state_set(FW_PWR_ON | FW_N9_ON);
    mark(2, 0x1000_0003); // M3: ROM FW_STATE call returned

    // ULM2 probe: if this read faults (unexpected bus state in the
    // fw0n-era driver flow?), the trap handler records cause+epc.
    let _probe = DUMP_SRC.read_volatile();
    mark(3, 0x1000_0004); // M4: ULM2 readable

    loop {
        HB = HB.wrapping_add(1);
        HB_WORD.write_volatile(HB);
        // Ring dump (fw0j): payload+descriptor area, then the ring
        // registers (producer/consumer idx) right after.
        unsafe {
            let mut i = 0;
            while i < DUMP_WORDS {
                DUMP_DST
                    .add(i)
                    .write_volatile(DUMP_SRC.add(i).read_volatile());
                if i == 1 {
                    mark(4, 0x1000_0005); // M5: first dump write landed
                }
                i += 1;
            }
            let mut j = 0;
            while j < REGS_WORDS {
                DUMP_DST
                    .add(DUMP_WORDS + j)
                    .write_volatile(REGS_SRC.add(j).read_volatile());
                j += 1;
            }
        }
        // Spin delay (~2^20 iterations) instead of `wfi`: with no
        // interrupt sources wired in FW-0 a wfi would park the core and
        // freeze the heartbeat, making liveness unobservable from the
        // host. The spin keeps the word ticking.
        for _ in 0..(1 << 20) {
            core::hint::spin_loop();
        }
        if HB == 1 {
            mark(5, 0x1000_0006); // M6: first full pass done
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
