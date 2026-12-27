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
fn rom_fw_state_set(value: u32) {
    unsafe {
        // lui 0x838 + addi -740 = 0x837d1c; a0 = value; leaf call.
        core::arch::asm!(
            "lui t0, 0x838",
            "addi t0, t0, -740",
            "mv a0, {value}",
            "jalr ra, t0, 0",
            value = in(reg) value,
            lateout("a0") _,
            out("ra") _,
            out("t0") _,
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
const DUMP_WORDS: usize = 3584; /* 14 KiB: RX2/RX3 payloads + descriptors */
const REGS_SRC: *const u32 = 0x5400_0500 as *const u32;
const REGS_WORDS: usize = 16; /* ring regs 0x54000500-0x5400053f */
const DUMP_DST: *mut u32 = 0x0041_4000 as *mut u32;

static mut HB: u32 = 0;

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

    // Readiness: FW_PWR_ON | FW_N9_ON so the driver's N9_RDY poll passes.
    // Direct store first (host/MCU view), then the ROM API setter (the
    // view the vendor WM uses to advance FW_STATE — the fw0d trace
    // shows the MCU's FW_START ack waits ~3 s for it).
    MT_CONN_ON_MISC.write_volatile(MT_CONN_ON_MISC.read_volatile() | FW_PWR_ON | FW_N9_ON);
    rom_fw_state_set(FW_PWR_ON | FW_N9_ON);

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
