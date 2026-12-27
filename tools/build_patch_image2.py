#!/usr/bin/env python3
"""Build the PLAIN-sec0 hook patch images (exp230 minimal / exp231 extend).

exp229 LESSON: the chip does NOT ack MCU_CMD_TARGET_ADDRESS_LEN_REQ (0x01) —
the driver only sends 0x05 (PATCH_START_REQ) for special addresses
(0x900000 etc., research/mt76_connac_mcu.c init_download); every section at
any other address (0x902c68, 0x911b80, 0x2200xxx) went out as 0x01 and the
chip stayed silent -> "Message 00000001 timeout" x8 retries -> hardware init
failed. The dump-patch worked ONLY because its single section sat at 0x900000.

V2 DESIGN — everything rides 0x900000 (0x05) + the vendor sec1 request
(unchanged bytes => unchanged behavior):
  * sec0 becomes PLAIN (desc key_idx 0x01000000 -> 0) carrying the FULL
    vendor sec0 PLAINTEXT (gitignored local dump
    research/mt6639_patch_mcu_dec.bin — exp28
    checksum-verified runtime dump == what the chip decrypts to) with a
    16-byte inline hook patch:
      - registration triple @0x2c68: [gp-0x12510] value 0x9021ba -> STUB
        (lui/addi re-encoded; the swgp custom insn byte-identical)
      - boot-init call #1 @0x2cce: lwgp a5,[gp-0x12358] -> lwgp a5,
        [gp-0x12510] (word 0xcabaa7ab -> 0xabbaa7ab; Andes custom-1 imm
        field per andesdec.load_ext_dword, hand-verified + tool-checked)
    The patch's boot-init call #1 then enters the STUB instead of ROM
    0x81077a; the stub writes the proof words and TAIL-JUMPS to the
    original 0x81077a, so boot init completes exactly as stock.
  * sec1 + desc1 + hdr: byte-identical to vendor (minimal mode).

MODES:
  --minimal (exp230): sec0 len UNCHANGED (0x11B80). The stub (~35 insns)
    lives in the 0x1c0 zero run at patch offset 0x118c0 (device 0x9118c0,
    verified zero in the runtime dump). Stub inlines the status writes
    (MAGIC 0xDE7927A7, RUNS++, PH_SKIPPED, marker=stub addr @0x415050) —
    no pump interpreter needed. Fewest moving parts: tests the whole
    PLAIN-sec0 + hook concept with zero length/geometry risk.
  --extend (exp231): sec0 len -> 0x138E0 (covers the ULM gap: pump blob
    @0x911b80 + full stub @0x913870 that CALLS the pump (K_GATE one-shot,
    stage-1 skip path) instead of inlining writes). desc1 offs shifts to
    0x139C0. Tests whether the chip accepts a patch section larger than
    the vendor's 0x11B80 — the prerequisite for running the 39-op capture
    sequence in stage 2.

Selftest: vendor hdr/desc guards; payload identity outside the patched
windows; patched-window decode via rom_disasm --gp (triple swgp line,
lwgp [gp-0x12510] line, stub instruction count); minimal stub fits the
zero run; jalr tail target resolved == 0x81077a.
"""

from __future__ import annotations  # py3.9 (system python3) compatibility

import argparse
import hashlib
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent

# gitignored local analysis input (vendor blob — re-fetch from the vendor
# firmware directory on the lab machine; never redistributed from git)
VENDOR_PATCH = ROOT / "research/WIFI_MT6639_PATCH_MCU_2_1_hdr.bin"
PATCH_DEC = ROOT / "research/mt6639_patch_mcu_dec.bin"
PUMP_BLOB = ROOT / "build/probe/pump-fw/pump-fw.bin"

# --- device addresses ---
SEC0_ADDR = 0x00900000
SEC0_LEN_V = 0x11B80
SEC1_ADDR = 0xE0020000
SEC1_LEN = 0x36C40
V_HDR_SIZE = 96
V_DESC_SIZE = 64
V_PAYLOAD_OFF = V_HDR_SIZE + 2 * V_DESC_SIZE  # 0xE0 (unchanged in both modes)

TRIPLE_OFF = 0x2C68  # patch_dec offset of the alloc registration triple
LWGP1_OFF = 0x2CCE  # boot-init call #1 lwgp a5,[gp-0x12358]
LWGP1_W0 = 0xCABAA7AB  # original word (lwgp a5, [gp-0x12358])
BOOTINIT_TAIL = 0x0081077A  # ROM service behind [gp-0x12358]

# --- runtime-hook mode (--mode runtime, exp231): [gp-0xa3a0] service ---
# The patch itself lwgp's [gp-0xa3a0] at 64 call sites (event-dispatch style:
# lwgp a5,[slot]; args; c.jalr a5 — sites spread 0x90392a..0x905xxx), and the
# patch REGISTERS that slot (triple @0x2be4: lui 0x904/addi -0x2a2/swgp ->
# 0x903d5e). Rewriting the triple redirects ALL 64 call sites through the
# stub — no ram.xz changes at all.
RT_TRIPLE_OFF = 0x2BE4  # patch_dec offset of the [gp-0xa3a0] triple
RT_TRIPLE_W = (0x009047B7, 0xD5E78793, 0xC6FB41AB)  # lui/addi/swgp originals
RT_SLOT = 0xA3A0
RT_TAIL = 0x00903D5E  # original service behind [gp-0xa3a0]
ICAP_CR0 = 0x80023090  # MCU-side ICAP CR0 (RF/ICAP state log per entry)
CR0_LOG_ADDR = 0x00415054  # status word 21 (host 0x095054)

ZERO_RUN_OFF = 0x118C0  # patch_dec offset of the 0x1c0 zero run
ZERO_RUN_LEN = 0x1C0

MARKER_ADDR = 0x00415050  # host 0x095050 (word 20 of the status block)

# --- RV32I encoders ---


def lui(rd, imm):
    return ((imm & 0xFFFFF) << 12) | (rd << 7) | 0x37


def addi(rd, rs, imm):
    return ((imm & 0xFFF) << 20) | (rs << 15) | (rd << 7) | 0x13


def lw(rd, imm, rs):
    return ((imm & 0xFFF) << 20) | (rs << 15) | (2 << 12) | (rd << 7) | 0x03


def sw(rs2, imm, rs1):
    imm &= 0xFFF
    return (
        ((imm >> 5) & 0x7F) << 25
        | (rs2 << 20)
        | (rs1 << 15)
        | (2 << 12)
        | ((imm & 0x1F) << 7)
        | 0x23
    )


def jal(rd, off):
    off &= 0x1FFFFF
    if off & 0x100000:
        off -= 0x200000
    return (
        ((off >> 20) & 1) << 31
        | ((off >> 1) & 0x3FF) << 21
        | ((off >> 11) & 1) << 20
        | ((off >> 12) & 0xFF) << 12
        | (rd << 7)
        | 0x6F
    )


def bne(rs1, rs2, off):
    """B-type branch, funct3=001; off must be 2-byte aligned, |off| < 4KiB."""
    assert off % 2 == 0 and -4096 < off < 4096
    off &= 0x1FFF
    if off & 0x1000:
        off -= 0x2000
    return (
        (((off >> 12) & 1) << 31)
        | ((off >> 5) & 0x3F) << 25
        | (rs2 << 20)
        | (rs1 << 15)
        | (1 << 12)
        | ((off >> 1) & 0xF) << 8
        | ((off >> 11) & 1) << 7
        | 0x63
    )


def sub(rd, rs1, rs2):
    return (0x20 << 25) | (rs2 << 20) | (rs1 << 15) | (rd << 7) | 0x33


def sltu(rd, rs1, rs2):
    return (rs2 << 20) | (rs1 << 15) | (3 << 12) | (rd << 7) | 0x33


def andi(rd, rs, imm):
    return ((imm & 0xFFF) << 20) | (rs << 15) | (7 << 12) | (rd << 7) | 0x13


SP, RA, X0, T0, T1, T2, T3 = 2, 1, 0, 5, 6, 7, 28
A0 = 10


def lui_addi(rd, val):
    hi = (val >> 12) & 0xFFFFF
    lo = val - (hi << 12)
    if lo > 2047:
        hi = (hi + 1) & 0xFFFFF
        lo = val - (hi << 12)
    assert -2048 <= lo <= 2047
    return [lui(rd, hi), addi(rd, rd, lo)]


def auipc_jalr_x0(rd, at_addr, target):
    hi = ((target - at_addr + 0x800) >> 12) & 0xFFFFF
    t = (at_addr + (hi << 12)) & 0xFFFFFFFF
    lo = target - t
    if lo > 2047:
        lo -= 0x1000
    assert -2048 <= lo <= 2047, f"auipc+jalr out of range {at_addr:#x}->{target:#x}"
    return [
        ((hi << 12) | (rd << 7) | 0x17) & 0xFFFFFFFF,
        ((lo & 0xFFF) << 20) | (rd << 15) | 0x67,
    ]


def lwgp_encode(rd, slot_off):
    """Andes custom-1 LWGP: rd, [gp - slot_off] (slot_off positive => negative
    gp-relative). Field map per andesdec.load_ext_dword (19-bit signed imm)."""
    imm = (-slot_off) & 0x7FFFF
    op = 0x2B | (rd << 7) | (2 << 12)  # opcode custom-1, rd, funct3=2 (LWGP)
    op |= ((imm >> 2) & 0x1FF) << 22
    op |= ((imm >> 11) & 1) << 20
    op |= ((imm >> 12) & 7) << 17
    op |= ((imm >> 15) & 3) << 15
    op |= ((imm >> 17) & 1) << 21
    op |= ((imm >> 18) & 1) << 31
    return op & 0xFFFFFFFF


def build_minimal_stub(stub_addr):
    """~35 insns: save a0-a7+ra; status MAGIC/RUNS/PH_SKIPPED; marker;
    restore; auipc+jalr tail to BOOTINIT_TAIL. No CSRs touched."""
    out = []
    out.append(addi(SP, SP, -48))
    for i in range(8):
        out.append(sw(A0 + i, i * 4, SP))
    out.append(sw(RA, 32, SP))
    out.append(lui(T3, 0x415))
    out += lui_addi(T0, 0xDE7927A7)
    out.append(sw(T0, 0, T3))  # STATUS+S_MAGIC
    out.append(lw(T1, 64, T3))
    out.append(addi(T1, T1, 1))
    out.append(sw(T1, 64, T3))  # STATUS+S_RUNS++
    out.append(addi(T0, X0, 0xF0))
    out.append(sw(T0, 8, T3))  # STATUS+S_PHASE = PH_SKIPPED
    out += lui_addi(T1, stub_addr)  # marker = self-identifying stub addr
    out.append(sw(T1, 0x50, T3))  # MARKER @0x415050
    for i in range(8):
        out.append(lw(A0 + i, i * 4, SP))
    out.append(lw(RA, 32, SP))
    out.append(addi(SP, SP, 48))
    tw = auipc_jalr_x0(T0, stub_addr + len(out) * 4, BOOTINIT_TAIL)
    out += tw
    return b"".join(struct.pack("<I", w) for w in out), len(out)


def build_runtime_stub(stub_addr):
    """37 insns: save a0-a7+ra; STATUS magic/runs++/phase=0xF1/marker;
    ICAP CR0 log @0x415054; restore; auipc+jalr tail to RT_TAIL."""
    out = []
    out.append(addi(SP, SP, -48))
    for i in range(8):
        out.append(sw(A0 + i, i * 4, SP))
    out.append(sw(RA, 32, SP))
    out.append(lui(T3, 0x415))
    out += lui_addi(T0, 0xDE7927A7)
    out.append(sw(T0, 0, T3))  # STATUS+S_MAGIC
    out.append(lw(T1, 64, T3))
    out.append(addi(T1, T1, 1))
    out.append(sw(T1, 64, T3))  # STATUS+S_RUNS++
    out.append(addi(T0, X0, 0xF1))
    out.append(sw(T0, 8, T3))  # STATUS+S_PHASE = PH_RT (0xF1)
    out += lui_addi(T1, stub_addr)  # marker = stub addr
    out.append(sw(T1, 0x50, T3))  # MARKER @0x415050
    out.append(lui(T2, (ICAP_CR0 >> 12) & 0xFFFFF))
    out.append(lw(T2, ICAP_CR0 & 0xFFF, T2))
    out.append(sw(T2, 0x54, T3))  # CR0 log @0x415054
    for i in range(8):
        out.append(lw(A0 + i, i * 4, SP))
    out.append(lw(RA, 32, SP))
    out.append(addi(SP, SP, 48))
    out += auipc_jalr_x0(T0, stub_addr + len(out) * 4, RT_TAIL)
    return b"".join(struct.pack("<I", w) for w in out), len(out)


HOLE_PUMP_ADDR = 0x02212A10  # hole-mode pump (ram.xz region1 head hole)


def build_runtimehole_stub(stub_addr, pump_first_word):
    """33 insns: save a0-a7+ra; marker(0xB001B3 @0x415050); GUARDED call of
    the hole pump @0x2212a10; restore; auipc+jalr tail RT_TAIL.

    exp232b lesson: the patch calls [gp-0xa3a0] DURING ITS OWN BOOT INIT —
    before region1 is loaded — so an unguarded jump into the r1 hole crashes
    the patch (PATCH_FINISH timeout, 'hardware init failed'). The guard reads
    mem[0x2212a10] and compares against the pump blob's first instruction
    word (lui t3,0x415 = 0x00415E37 for the current build): pre-load the
    hole holds stale/garbage -> mismatch -> skip the call (fast, ACK-safe);
    post-load -> match -> call (RET mode: pump saves/restores ctx)."""
    out = []
    out.append(addi(SP, SP, -48))
    for i in range(8):
        out.append(sw(A0 + i, i * 4, SP))
    out.append(sw(RA, 32, SP))
    out += lui_addi(T1, 0x00B001B3)  # marker value
    out.append(lui(T0, 0x415))
    out.append(sw(T1, 0x50, T0))  # marker @0x415050 (unconditional)
    # guard: t2 = mem[HOLE_PUMP_ADDR]; skip call unless == pump_first_word
    gp_hi = (HOLE_PUMP_ADDR >> 12) & 0xFFFFF
    gp_lo = HOLE_PUMP_ADDR - (gp_hi << 12)
    if gp_lo > 2047:
        gp_hi = (gp_hi + 1) & 0xFFFFF  # 0x2213
        gp_lo = HOLE_PUMP_ADDR - (gp_hi << 12)  # -0x5F0
    assert -2048 <= gp_lo <= 2047
    out.append(lui(T1, gp_hi))
    out.append(lw(T2, gp_lo, T1))
    out += lui_addi(T3, pump_first_word)
    call_idx = len(out) + 2  # auipc+jalr occupy 2 slots
    skip_target = (call_idx + 2) * 4  # bytes past the call
    out.append(bne(T2, T3, skip_target - (len(out) + 1) * 4))
    out += auipc_jalr(RA, stub_addr + len(out) * 4, HOLE_PUMP_ADDR)
    for i in range(8):
        out.append(lw(A0 + i, i * 4, SP))
    out.append(lw(RA, 32, SP))
    out.append(addi(SP, SP, 48))
    out += auipc_jalr_x0(T0, stub_addr + len(out) * 4, RT_TAIL)
    return b"".join(struct.pack("<I", w) for w in out), len(out)


def auipc_jalr(rd, at_addr, target):
    """CALL variant: auipc rd,hi; jalr rd,lo(rd) — links rd (ra for calls)."""
    hi = ((target - at_addr + 0x800) >> 12) & 0xFFFFF
    t = (at_addr + (hi << 12)) & 0xFFFFFFFF
    lo = target - t
    if lo > 2047:
        lo -= 0x1000
    assert -2048 <= lo <= 2047, f"auipc+jalr out of range {at_addr:#x}->{target:#x}"
    return [
        ((hi << 12) | (rd << 7) | 0x17) & 0xFFFFFFFF,
        ((lo & 0xFFF) << 20) | (rd << 15) | (rd << 7) | 0x67,
    ]


STUB_K_GATE = 50_000  # KEEP IN SYNC with pump-fw/src/main.rs K_GATE!
# (the stub calls the pump only at delta == K_GATE-1; the pump's internal
# one-shot gate double-checks the same value. Divergence => ops never run.)
STUB_BASE_MAGIC = 0xC0DE_B002
STUB_DONE_MAGIC = 0xC0DE_B003


# exp247 CYCLIC re-arm gate — KEEP IN SYNC with pump-fw/src/main.rs:
# fire when (delta-(K_GATE-1)) mod CYC_PERIOD < CYC_RANGE (and delta >=
# K_GATE-1 — the floor keeps ops out of the boot burst). One capture per
# CYC_PERIOD entries, forever; the pump's MIN-GAP gate turns the window's
# burst of stub calls into ops-once.
CYC_PERIOD = 4_096
CYC_RANGE = 32


def build_gated_stub(stub_addr, pump_addr, tail):
    """exp247 CYCLIC-RE-ARM lightweight stub with DUAL ALIVE-PROBE (56 insns).

    exp238 lesson: calling the pump on EVERY entry starves association
    (event-dispatch overhead). exp241/242 lessons: the exact-match gate
    never survived the WM-live 0x415000 churn, and a fire needs
    observability (dual alive-probe). exp244-246: the closed-loop-driven
    50k gate fired reliably end-to-end (all 58 ops, real IQ in the window,
    reproduced 3x).

    exp247 makes the capture CYCLIC — one capture per CYC_PERIOD entries,
    forever (the continuous-streaming source):
    1. FLOOR: never call the pump below delta >= K_GATE-1 (boot protection
       — the modulo alone would fire mid-boot-burst; ops during boot kill
       the WM, exp242).
    2. MODULO: call the pump when (delta-(K_GATE-1)) mod CYC_PERIOD <
       CYC_RANGE — mirrors pump-fw exactly. The window spans CYC_RANGE
       entries -> a burst of pump calls; the pump's MIN-GAP gate (word46
       G_LAST, stamped at ops end) turns the burst into ops-once and the
       next capture waits a full period.
    3. DUAL ALIVE-PROBE: every 4096th entry the stub publishes the counter
       to TWO independent regions — w23 (0x41505C, status region) and
       window word0 (0x414000, capture region; once captures run, word0
       is overwritten by IQ data = capture-alive evidence).

    Baseline protocol (words 17-19: magic 0xC0DEB002 / baseline runs /
    done 0xC0DEB003) unchanged.

    Layout: 0-9 frame+save | 10-14 magic check (bne->SETUP@35) |
    15-18 counter | 19-23 alive-probe | 24-34 cyclic gate (floor bne ->
    RESTORE; window bne -> MATCH@39 / j RESTORE) | 35-38 SETUP |
    39-43 MATCH (marker+pump call+j RESTORE) | 44-55 RESTORE+tail."""
    K1 = STUB_K_GATE - 1
    T3 = 28
    T4 = 29
    out = []
    # frame + save (0-9)
    out.append(addi(SP, SP, -52))
    for i in range(8):
        out.append(sw(A0 + i, i * 4, SP))
    out.append(sw(RA, 36, SP))
    # baseline magic check (10-14)
    out.append(lui(T3, 0x415))
    out.append(lw(T1, 0x44, T3))
    out += lui_addi(T2, STUB_BASE_MAGIC)
    gate_bne_idx = len(out)
    out.append(0)  # bne t1,t2 -> SETUP
    # counter (15-18)
    out.append(lw(T1, 0x48, T3))  # baseline runs
    out.append(lw(T2, 0x40, T3))  # current runs
    out.append(addi(T2, T2, 1))
    out.append(sw(T2, 0x40, T3))  # stub-owned counter
    # dual alive-probe (19-23): every 4096th entry, runs -> w23 + win0
    out.append(andi(T0, T2, 0xFFF))
    diag_bne_idx = len(out)
    out.append(0)  # bne t0,x0, 16 -> skip 3
    out.append(sw(T2, 0x5C, T3))  # w23 = runs (status region)
    out.append(lui(T4, 0x414))  # t4 = 0x414000 (capture region)
    out.append(sw(T2, 0x0, T4))  # window word0 = runs
    # exp247 cyclic gate: FLOOR (delta >= K-1, boot protection — the
    # modulo alone would fire mid-boot-burst) + MODULO window (one
    # capture per CYC_PERIOD entries). Mirrors pump-fw main.rs exactly.
    out.append(sub(T2, T2, T1))  # delta
    out += lui_addi(T1, K1)
    out.append(sltu(T0, T2, T1))  # t0 = delta < K-1
    floor_bne_idx = len(out)
    out.append(0)  # bne t0,x0 -> RESTORE (floor)
    out.append(sub(T2, T2, T1))  # d0 = delta - (K-1)
    out.append(andi(T2, T2, CYC_PERIOD - 1))  # d0 mod PERIOD
    out.append(addi(T0, X0, CYC_RANGE))
    out.append(sltu(T0, T2, T0))  # inside window?
    match_bne_idx = len(out)
    out.append(0)  # bne t0,x0 -> MATCH
    post_j_idx = len(out)
    out.append(0)  # j RESTORE (no match)
    # SETUP (32-35): t2 still holds the magic constant here
    setup_idx = len(out)
    out.append(sw(T2, 0x44, T3))
    out.append(lw(T2, 0x40, T3))
    out.append(sw(T2, 0x48, T3))
    setup_j_idx = len(out)
    out.append(0)  # j RESTORE
    # MATCH (36-40): marker + pump call
    match_idx = len(out)
    out += lui_addi(T1, 0x00B001B2)
    out.append(sw(T1, 0x50, T3))
    pump_idx = len(out)
    pump_off = pump_addr - (stub_addr + pump_idx * 4)
    assert -1048576 < pump_off < 1048576, "pump out of jal range"
    out.append(jal(RA, pump_off))
    match_j_idx = len(out)
    out.append(0)  # j RESTORE
    # RESTORE + tail (41-52)
    restore_idx = len(out)
    for i in range(8):
        out.append(lw(A0 + i, i * 4, SP))
    out.append(lw(RA, 36, SP))
    out.append(addi(SP, SP, 52))
    out += auipc_jalr_x0(T0, stub_addr + len(out) * 4, tail)
    # patch placeholders — B/J offsets are pc-relative from the branch
    # instruction ITSELF: offset = (target_idx - branch_idx) * 4.
    out[gate_bne_idx] = bne(T1, T2, (setup_idx - gate_bne_idx) * 4)
    out[diag_bne_idx] = bne(T0, X0, 16)  # static: skip the 3 writes
    out[floor_bne_idx] = bne(T0, X0, (restore_idx - floor_bne_idx) * 4)
    out[match_bne_idx] = bne(T0, X0, (match_idx - match_bne_idx) * 4)
    out[post_j_idx] = jal(X0, (restore_idx - post_j_idx) * 4)
    out[setup_j_idx] = jal(X0, (restore_idx - setup_j_idx) * 4)
    out[match_j_idx] = jal(X0, (restore_idx - match_j_idx) * 4)
    assert len(out) == restore_idx + 12, len(out)
    # record expected branch/jump strings for the selftest (full mnemonics
    # as rom_disasm prints them: relative hex, negative with sign)
    exp = {
        "pump": f"jal {pump_off:#x}",
        "gate_bne": f"bne t1, t2, {(setup_idx - gate_bne_idx) * 4:#x}",
        # capstone aliases bne-with-x0 to bnez/bnez-style; offsets >= 0x10
        # print hex (small j offsets print decimal — handled in the assert)
        "diag_bne": "bnez t0, 0x10",
        "floor_bne": f"bnez t0, {(restore_idx - floor_bne_idx) * 4:#x}",
        "match_bne": f"bnez t0, {(match_idx - match_bne_idx) * 4:#x}",
        "post_j": f"j {(restore_idx - post_j_idx) * 4:#x}",
        "setup_j": f"j {(restore_idx - setup_j_idx) * 4:#x}",
        "match_j": f"j {(restore_idx - match_j_idx) * 4:#x}",
    }
    return b"".join(struct.pack("<I", w) for w in out), len(out), exp


def build_extend_stub(stub_addr, pump_addr, tail, marker_val):
    """27 insns: save; marker; jal pump; restore; auipc+jalr tail."""
    out = []
    out.append(addi(SP, SP, -48))
    for i in range(8):
        out.append(sw(A0 + i, i * 4, SP))
    out.append(sw(RA, 32, SP))
    out += lui_addi(T1, marker_val)
    out.append(lui(T0, 0x415))
    out.append(sw(T1, 0x50, T0))
    out.append(jal(RA, pump_addr - (stub_addr + len(out) * 4)))
    for i in range(8):
        out.append(lw(A0 + i, i * 4, SP))
    out.append(lw(RA, 32, SP))
    out.append(addi(SP, SP, 48))
    out += auipc_jalr_x0(T0, stub_addr + len(out) * 4, tail)
    assert len(out) == 27, len(out)
    return b"".join(struct.pack("<I", w) for w in out)


def be(v):
    return struct.pack(">I", v & 0xFFFFFFFF)


def build(mode="minimal", selftest=False):
    vendor = VENDOR_PATCH.read_bytes()
    dec = PATCH_DEC.read_bytes()
    assert len(dec) == SEC0_LEN_V, len(dec)

    # --- vendor guards ---
    t0 = struct.unpack_from(">III", vendor, V_HDR_SIZE)
    assert t0 == (0x00030002, V_PAYLOAD_OFF, SEC0_LEN_V), t0
    i0 = struct.unpack_from(">IIII", vendor, V_HDR_SIZE + 12)
    assert i0 == (SEC0_ADDR, SEC0_LEN_V, 0x01000000, 0), i0
    t1 = struct.unpack_from(">III", vendor, V_HDR_SIZE + V_DESC_SIZE)
    i1 = struct.unpack_from(">IIII", vendor, V_HDR_SIZE + V_DESC_SIZE + 12)
    assert t1 == (0x00030002, 0x11C60, SEC1_LEN), t1
    assert i1 == (SEC1_ADDR, SEC1_LEN, 0x01000000, 0), i1
    sec1C = vendor[0x11C60 : 0x11C60 + SEC1_LEN]
    assert len(sec1C) == SEC1_LEN

    # --- plaintext hook-site guards ---
    w0, w1 = struct.unpack_from("<II", dec, TRIPLE_OFF)
    assert w0 == 0x009027B7 and w1 == 0x1BA78793, (hex(w0), hex(w1))
    (lw0,) = struct.unpack_from("<I", dec, LWGP1_OFF)
    assert lw0 == LWGP1_W0, hex(lw0)
    # zero run check
    assert dec[ZERO_RUN_OFF : ZERO_RUN_OFF + ZERO_RUN_LEN] == b"\0" * ZERO_RUN_LEN

    # --- lwgp re-encode: verify against the tool's own decoder ---
    lw_new = lwgp_encode(15, 0x12510)
    sys.path.insert(0, str(HERE))
    from andesdec import load_ext_dword, sext

    assert sext(load_ext_dword(lw_new), 19) == -0x12510, hex(lw_new)
    # sanity: the encoder reproduces the three known vendor lwgps
    assert lwgp_encode(15, 0x12358) == 0xCABAA7AB
    assert lwgp_encode(15, 0x12348) == 0xCBBAA7AB
    assert lwgp_encode(15, 0x12354) == 0xCAFAA7AB

    # --- mode geometry ---
    stub_exp = None
    if mode in ("runtime", "runtimehole"):
        # exp231: redirect [gp-0xa3a0] (patch-registered, 64 internal call
        # sites) at the patch's own triple; boot-init slots untouched.
        # runtime: inline status stub (calibration); runtimehole: CALLS the
        # hole-mode pump @0x2212a10 (ram.xz) — vendor-length geometry,
        # PATCH_FINISH-safe (exp232a retired the extended len).
        stub_addr = SEC0_ADDR + ZERO_RUN_OFF  # 0x9118c0
        if mode == "runtime":
            stub, n_insn = build_runtime_stub(stub_addr)
        else:
            # runtimehole: the guard word = the hole pump blob's FIRST
            # instruction (PUMP_BLOB must be the hole-mode build!)
            blob0 = struct.unpack("<I", PUMP_BLOB.read_bytes()[:4])[0]
            print(
                f"  [runtimehole] pump guard word = {blob0:#010x} "
                f"(PUMP_BLOB {PUMP_BLOB.name}, hole build)"
            )
            stub, n_insn = build_runtimehole_stub(stub_addr, blob0)
        assert len(stub) <= ZERO_RUN_LEN, len(stub)
        sec0_len = SEC0_LEN_V
        desc1_offs = 0x11C60
        gap = b""
        triple_off = RT_TRIPLE_OFF
        g = struct.unpack_from("<III", dec, triple_off)
        assert g == RT_TRIPLE_W, tuple(hex(x) for x in g)
        swgp_w = g[2]
        assert swgp_w & 0x7F == 0x2B
        tail = RT_TAIL
    elif mode == "runtimepump":
        # exp232: extend geometry (pump IN the patch — loaded with it, no
        # region1 timing dependency) + RT triple redirect. exp247: the stub
        # is the CYCLIC-RE-ARM lightweight gate (floor + modulo window,
        # pump-fw synced; one capture per CYC_PERIOD entries) + dual
        # alive-probe (w23 + window word0 every 4096 entries).
        pump_addr = 0x00911B80
        stub_addr = 0x00913870
        blob = PUMP_BLOB.read_bytes()
        stub, n_insn, stub_exp = build_gated_stub(stub_addr, pump_addr, RT_TAIL)
        print(
            f"  [runtimepump] gated stub {n_insn} insns, "
            f"K_GATE={STUB_K_GATE} (MUST match pump-fw main.rs!)"
        )
        sec0_len = (stub_addr + len(stub) - SEC0_ADDR + 0x1F) & ~0x1F
        desc1_offs = V_PAYLOAD_OFF + sec0_len
        gap = blob + b"\0" * (stub_addr - pump_addr - len(blob))
        assert stub_addr - pump_addr - len(blob) >= 0x1020, "stack overlap"
        gap += stub
        gap += b"\0" * (sec0_len - (stub_addr + len(stub) - SEC0_ADDR))
        triple_off = RT_TRIPLE_OFF
        g = struct.unpack_from("<III", dec, triple_off)
        assert g == RT_TRIPLE_W, tuple(hex(x) for x in g)
        swgp_w = g[2]
        assert swgp_w & 0x7F == 0x2B
        tail = RT_TAIL
    elif mode == "minimal":
        stub_addr = SEC0_ADDR + ZERO_RUN_OFF  # 0x9118c0
        stub, n_insn = build_minimal_stub(stub_addr)
        assert len(stub) <= ZERO_RUN_LEN, len(stub)
        sec0_len = SEC0_LEN_V
        desc1_offs = 0x11C60
        gap = b""
        triple_off = TRIPLE_OFF
        (swgp_w,) = struct.unpack_from("<I", dec, triple_off + 8)
        assert swgp_w & 0x7F == 0x2B
        tail = BOOTINIT_TAIL
    else:
        pump_addr = 0x00911B80
        stub_addr = 0x00913870
        blob = PUMP_BLOB.read_bytes()
        stub = build_extend_stub(stub_addr, pump_addr, BOOTINIT_TAIL, 0x00B001B1)
        assert len(stub) == 27 * 4
        n_insn = 27
        sec0_len = (stub_addr + len(stub) - SEC0_ADDR + 0x1F) & ~0x1F
        desc1_offs = V_PAYLOAD_OFF + sec0_len
        gap = blob + b"\0" * (stub_addr - pump_addr - len(blob))
        assert stub_addr - pump_addr - len(blob) >= 0x1020, "stack overlap"
        gap += stub
        gap += b"\0" * (sec0_len - (stub_addr + len(stub) - SEC0_ADDR))
        triple_off = TRIPLE_OFF
        (swgp_w,) = struct.unpack_from("<I", dec, triple_off + 8)
        assert swgp_w & 0x7F == 0x2B
        tail = BOOTINIT_TAIL

    # --- sec0 payload assembly ---
    new_val = stub_addr
    hi = (new_val >> 12) & 0xFFFFF
    lo = new_val - (hi << 12)
    if lo > 2047:
        hi = (hi + 1) & 0xFFFFF
        lo = new_val - (hi << 12)
    assert -2048 <= lo <= 2047
    triple = struct.pack(
        "<III",
        ((hi << 12) | (15 << 7) | 0x37) & 0xFFFFFFFF,
        (((lo & 0xFFF) << 20) | (15 << 15) | (15 << 7) | 0x13) & 0xFFFFFFFF,
        swgp_w,
    )
    payload = bytearray()
    if mode in ("runtime", "runtimehole"):
        payload += dec[:triple_off]
        payload += triple
        payload += dec[triple_off + 12 : ZERO_RUN_OFF]
        payload += stub
        payload += b"\0" * (SEC0_LEN_V - len(payload))
    elif mode == "runtimepump":
        payload += dec[:triple_off]
        payload += triple
        payload += dec[triple_off + 12 : SEC0_LEN_V]
        payload += gap
    else:
        payload += dec[:triple_off]
        payload += triple
        payload += dec[triple_off + 12 : LWGP1_OFF]
        payload += struct.pack("<I", lw_new)
        payload += dec[
            LWGP1_OFF + 4 : ZERO_RUN_OFF if mode == "minimal" else SEC0_LEN_V
        ]
        if mode == "minimal":
            payload += stub
            payload += b"\0" * (SEC0_LEN_V - len(payload))
        else:
            assert len(payload) == SEC0_LEN_V
            payload += gap
    payload = bytes(payload)
    assert len(payload) == sec0_len

    # --- desc table ---
    d0 = bytearray(vendor[V_HDR_SIZE : V_HDR_SIZE + V_DESC_SIZE])
    struct.pack_into(">I", d0, 8, sec0_len)  # size
    struct.pack_into(">I", d0, 16, sec0_len)  # info.len
    struct.pack_into(">I", d0, 20, 0)  # info.sec_key_idx = PLAIN (@+20!)
    d1 = bytearray(vendor[V_HDR_SIZE + V_DESC_SIZE : V_HDR_SIZE + 2 * V_DESC_SIZE])
    struct.pack_into(">I", d1, 4, desc1_offs)  # offs
    hdr = vendor[:V_HDR_SIZE]  # n_region stays 2 — byte-identical

    img = hdr + bytes(d0) + bytes(d1) + payload + sec1C
    assert len(img) == V_PAYLOAD_OFF + sec0_len + SEC1_LEN

    out = ROOT / f"build/probe/patch-image/gp2{mode}-patch.bin"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(img)
    sha = hashlib.sha256(img).hexdigest()
    print(f"wrote {out}: {len(img)} bytes sha256={sha[:16]}")
    print(
        f"  sec0: PLAIN addr={SEC0_ADDR:#x} len={sec0_len:#x} (key_idx 0; "
        f"vendor len {SEC0_LEN_V:#x})"
    )
    print(
        f"  sec1: vendor ENCRYPT addr={SEC1_ADDR:#x} len={SEC1_LEN:#x} @file {desc1_offs:#x}"
    )
    if mode == "runtime":
        print(
            f"  hook: [gp-{RT_SLOT:#x}]={stub_addr:#x} via triple@{triple_off:#x}; "
            f"stub {n_insn} insns -> tail {tail:#x}; CR0 log @0x415054; "
            f"phase=0xF1; boot-init untouched"
        )
    elif mode == "runtimepump":
        print(
            f"  hook: [gp-{RT_SLOT:#x}]={stub_addr:#x} via triple@{triple_off:#x}; "
            f"stub CALLS pump @0x911b80 (in-section) -> tail {tail:#x}; "
            f"K_GATE per pump-fw build"
        )
    elif mode == "runtimehole":
        print(
            f"  hook: [gp-{RT_SLOT:#x}]={stub_addr:#x} via triple@{triple_off:#x}; "
            f"stub CALLS hole pump @0x2212a10 (ram.xz) -> tail {tail:#x}; "
            f"K_GATE per pump-fw build; vendor-len geometry"
        )
    else:
        print(
            f"  hook: [gp-0x12510]={stub_addr:#x} via triple@{triple_off:#x}; "
            f"lwgp#1 slot 0x12358->0x12510; stub {n_insn} insns "
            f"-> tail {tail:#x}"
        )

    if selftest:
        # identity outside patched windows
        assert img[V_PAYLOAD_OFF : V_PAYLOAD_OFF + triple_off] == dec[:triple_off]
        if mode in ("runtime", "runtimehole"):
            assert (
                img[V_PAYLOAD_OFF + triple_off + 12 : V_PAYLOAD_OFF + ZERO_RUN_OFF]
                == dec[triple_off + 12 : ZERO_RUN_OFF]
            )
        elif mode == "runtimepump":
            assert (
                img[V_PAYLOAD_OFF + triple_off + 12 : V_PAYLOAD_OFF + SEC0_LEN_V]
                == dec[triple_off + 12 : SEC0_LEN_V]
            )
            so = stub_addr - 0x00911B80
            bl = len(PUMP_BLOB.read_bytes())
            assert (
                img[
                    V_PAYLOAD_OFF + SEC0_LEN_V + so : V_PAYLOAD_OFF
                    + SEC0_LEN_V
                    + so
                    + len(stub)
                ]
                == stub
            )
            assert img[
                V_PAYLOAD_OFF + SEC0_LEN_V + bl : V_PAYLOAD_OFF + SEC0_LEN_V + so
            ] == b"\0" * (so - bl)
        else:
            mid_a = triple_off + 12
            assert (
                img[V_PAYLOAD_OFF + mid_a : V_PAYLOAD_OFF + LWGP1_OFF]
                == dec[mid_a:LWGP1_OFF]
            )
            tail_a = LWGP1_OFF + 4
            keep_end = ZERO_RUN_OFF if mode == "minimal" else SEC0_LEN_V
            assert (
                img[V_PAYLOAD_OFF + tail_a : V_PAYLOAD_OFF + keep_end]
                == dec[tail_a:keep_end]
            )
        if mode in ("minimal", "runtime", "runtimehole"):
            assert (
                img[
                    V_PAYLOAD_OFF + ZERO_RUN_OFF : V_PAYLOAD_OFF
                    + ZERO_RUN_OFF
                    + len(stub)
                ]
                == stub
            )
            assert img[
                V_PAYLOAD_OFF + ZERO_RUN_OFF + len(stub) : V_PAYLOAD_OFF + SEC0_LEN_V
            ] == b"\0" * (SEC0_LEN_V - ZERO_RUN_OFF - len(stub))
        # desc fields: type/offs/size | addr/len/key/align
        assert struct.unpack_from(">I", img, V_HDR_SIZE + 20)[0] == 0  # key PLAIN
        assert struct.unpack_from(">III", img, V_HDR_SIZE + 12) == (
            SEC0_ADDR,
            sec0_len,
            0,
        )
        assert struct.unpack_from(">I", img, V_HDR_SIZE + 24)[0] == 0  # align
        assert (
            struct.unpack_from(">I", img, V_HDR_SIZE + V_DESC_SIZE + 4)[0] == desc1_offs
        )
        # rom_disasm decode of the patched windows (needs capstone); the temp
        # file is the FULL payload so addr->file-offset mapping via --base works
        tmp = ROOT / "build/probe/patch-image/_v2_tmp.bin"
        tmp.write_bytes(payload)
        win_end = (
            (triple_off + 12)
            if mode in ("runtime", "runtimehole", "runtimepump")
            else (LWGP1_OFF + 12)
        )
        r = subprocess.run(
            [
                sys.executable,
                str(HERE / "rom_disasm.py"),
                str(tmp),
                f"{SEC0_ADDR + triple_off - 8:#x}",
                f"{SEC0_ADDR + win_end:#x}",
                "--base",
                f"{SEC0_ADDR:#x}",
                "--gp",
                "0x2212800",
            ],
            capture_output=True,
            text=True,
            check=True,
        )
        if mode in ("runtime", "runtimehole", "runtimepump"):
            assert f"swgp a5, [gp-{RT_SLOT:#x}]" in r.stdout, r.stdout
        else:
            assert "swgp a5, [gp-0x12510]" in r.stdout, r.stdout
            assert "lwgp a5, [gp-0x12510]" in r.stdout, r.stdout
        # stub decode
        stub_base = (
            SEC0_ADDR + ZERO_RUN_OFF
            if mode in ("minimal", "runtime", "runtimehole")
            else stub_addr
        )
        stub_file = ROOT / "build/probe/patch-image/_v2_stub.bin"
        stub_file.write_bytes(stub)
        r2 = subprocess.run(
            [
                sys.executable,
                str(HERE / "rom_disasm.py"),
                str(stub_file),
                f"{stub_base:#x}",
                f"{stub_base + len(stub):#x}",
                "--base",
                f"{stub_base:#x}",
            ],
            capture_output=True,
            text=True,
            check=True,
        )
        n2 = len([ln for ln in r2.stdout.splitlines() if ln.strip()])
        assert n2 == n_insn, f"stub decode {n2} != {n_insn}:\n{r2.stdout}"
        if stub_exp is not None:
            # branch-target assertions — the exp238/239 lesson: a -1 offset
            # convention sent the boot path into a j-self infinite loop.
            # (rom_disasm prints small j offsets decimal: "j 4" not "j 0x4")
            for label, s in stub_exp.items():
                alts = [s]
                if s.startswith("j 0x"):
                    alts.append("j " + s[len("j 0x") :].lstrip("0") or "j 0")
                assert any(a in r2.stdout for a in alts), (
                    f"gated stub {label}: expect {alts!r} in decode:\n{r2.stdout}"
                )
        tmp.unlink(missing_ok=True)
        stub_file.unlink(missing_ok=True)
        print("SELFTEST PASS: guards, identity windows, PLAIN desc, decodes ok")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument(
        "--mode",
        choices=("minimal", "extend", "runtime", "runtimepump", "runtimehole"),
        default="minimal",
    )
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    return build(mode=a.mode, selftest=a.selftest)


if __name__ == "__main__":
    raise SystemExit(main())
