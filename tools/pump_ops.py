#!/usr/bin/env python3
"""MT6639 pump op-table — the ICAP capture sequence expressed as a clean-room
RISC-V pump control block. CLEAN-ROOM: derived from this project's own
capture sequence + the MT7996 reference (research/w1700k-ref — local
analysis input, upstream license NOASSERTION, not redistributed) + the
hardware-confirmed MT6639 register map. No Kismet GPL code.

MODEL (docs/architecture.md): run the stock vendor WM (it powers
RX/ADC/DFE + inits the event pool), inject this pump into the free ULM gap
(0x911b80..0x91c000), enter it through the gated event-dispatch hook. The
pump is a small RISC-V interpreter that executes this op-table.

CAPTURE TARGET = the 16 KiB SYSRAM window (MCU 0x00414000 = host BAR0
0x094000), the same route v138 used. After the pump captures + disarms
(releases the window grant), the HOST reads the window directly via rawbar —
so this first-cut pump needs NO FW_EVT_SEND / packet-pool delivery (that is
the later continuous-streaming path). Placeholders mark the RE-pending targets.

Op encoding: each op is 5 little-endian u32 words {op, a0, a1, a2, a3}:
    OP_NOP  0  {0,   0,    0,    0,    0}
    OP_RMW  1  {1,   addr, clr,  set,  0}   mem[addr] = (mem[addr] & ~clr) | set
    OP_WR   2  {2,   addr, val,  0,    0}   mem[addr] = val
    OP_CALL 3  {3,   fn,   a0,   a1,   a2}  fn(a0, a1, a2)        [placeholder]
    OP_POLL 4  {4,   addr, mask, want, tos} spin until (mem[addr]&mask)==want or tos loops
    OP_DELAY 5 {5,   us,   0,    0,    0}   busy-wait ~us microseconds
    OP_LOG   6 {6,   addr, word, 0,    0}   status[word] = mem[addr]
    OP_XFER  8 {8,   src,  dst,  0,    0}   mem[dst] = mem[src]
    OP_PCOUNT 9 {9,  slot, tos,  0,    0}   poll ICAP CR0 busy->clear (<=tos
               iterations); mem[slot] = remaining count (relative clock)

MULTI-CAPTURE (--multi taps|rate): one pump run lands FOUR 256-beat
sub-captures in four disjoint window regions with different DFE settings,
so a single window read shows all variants side by side — no persistent
sweep state needed (MCU stores into the capture-window pages are dropped,
exp255: window words 512/513 never took the pump's writes; only the
status page 0x415000+ and the ICAP engine itself write the window).
Region k captures beats [256k, 256k+255] (CR2 = k<<10, CR3 = (k<<10)|0x3ff):
    k=0 path0 words    0..511   (high half 1024..1535)
    k=1 path0 words  512..1023  (high half 1536..2047)
    k=2 path0 words 2048..2559  (high half 3072..3583)
    k=3 path0 words 2560..3071  (high half 3584..4095)
"""

from __future__ import annotations

import struct

OP_NOP, OP_RMW, OP_WR, OP_CALL, OP_POLL, OP_DELAY, OP_LOG, OP_XFER, OP_PCOUNT = (
    0,
    1,
    2,
    3,
    4,
    5,
    6,
    8,
    9,
)

# --- MT6639 register addresses (hardware-confirmed, exp199/exp202) ---
ICAP_CR0 = 0x80023090
ICAP_CR2 = 0x80023098  # ADDR0_START
ICAP_CR3 = 0x8002309C  # ADDR0_END
ICAP_CR5 = 0x800230A4  # ADDR1_END / stop cycle
ICAP_CR8 = 0x800230B0  # band / AFE_SEL / WF_BANK_SEL
ICAP_CR9 = 0x800230B4  # write pointer (read-only)
ICAP_CR10 = 0x800230B8  # packers / stop counter
ROUTE_GRANT_B = 0x88009004
ROUTE_OWNER = 0x8800900C
ROUTE_WINDOW = 0x88009024
ROUTE_WPATH = 0x88009028
DFE_MODE = 0x830AD440
DFE_MUX = 0x830AD448
DFE_MUX2 = 0x830AD44C
DFE_CTRL = 0x830AD460
DFE_LANE = 0x830AD468
DFE_C00 = 0x830ADC00
CAPTRIG = 0x830A1000
CAPTRIG_CFG = 0x830A1004
CAPTRIG_EVT = 0x830A1008
WF_COMM = 0x830A3008
BN_CLK0 = 0x83080004
BN_CLK1 = 0x83080008

# Timing variant: free-running counter (MT7922 sdr_fw TIMER, 1 MHz —
# TBC on MT6639; the control slots reveal if the read is dead) and the
# v110 responder mailbox "dead test slots" (BEACON2+240..255, MCU
# 0x004083c0..0x004083df = host 0x0883c0..0x0883df, rawbar-readable,
# touched by nobody) as the pump->host timing log.
TIMER = 0x89020068  # MT7922 TIMER — TRAPS on MT6639 (exp264: load access
# fault, PH_TRAPPED + halt; never probe it again)
MB_BASE = 0x0040_83C0
STATUS_MCU = 0x0041_5000

# --- placeholders (RE-pending) ---
ROUTE_FN = 0x00000000  # PLACEHOLDER: MT6639 capture-route fn (region4 RE)
ROUTE_NODE = 0x00204000  # stock node (w1700k); MT6639 value TBD
FW_EVT_ALLOC = 0x00000000  # PLACEHOLDER: MT6639 event-buffer alloc
FW_EVT_SEND = 0x00000000  # PLACEHOLDER: region3 sink 0xe016b7a8
POOL_BASE = 0x00000000  # PLACEHOLDER: MT6639 packet pool (MT7925: 0xe0400000)

# --- field constants ---
ICAP_IDLE, ICAP_ARM, ICAP_TRIGGER = 0x400, 0x401, 0x403
ICAP_CAPTURE_BUSY = 0x2  # CR0 bit1
ICAP_RING = 0x2000  # CR0 bit13 (exp237: ring mode — pointer
# wraps at ADDR0_END, CAPTURE never clears,
# runs until EN=0; CR9 = live pointer)
ICAP_PACK_MASK = 0xF0000  # CR10 packers
GRANT_BITS = 0xFF000000  # route GRANT_B window banks
BN_CLK_CAPTURE = 1 << 25  # BN_CLK CAPTURE
DFE_MODE_DOMAIN0 = 0x11
DFE_MUX_SEL0 = 0x14
DFE_MUX_RATE0_BW20 = 3 << 16
DFE_MUX_ACT0 = 1 << 21
# Full DFE_MUX write value minus the RATE0 field (SEL0 | ACT0). The 0x83/0x88
# register space reads back 0 from the pump (exp253diag2/exp254: DFE_MUX,
# GRANT_B, LANE readbacks all 0 while the writes demonstrably take effect),
# so every DFE_MUX field must go in via ONE full write — an RMW chain
# clobbers the earlier fields with the read-0 value.
DFE_MUX_BASE = DFE_MUX_SEL0 | DFE_MUX_ACT0
# Live SEL0 taps (w1700k dfe.h, measured): 0x05 before the channel filter,
# 0x14 stock (partly filtered), 0x18 channel-filtered; any other value
# writes a constant word (MT7996: 0x00442233 — MT6639's constant may differ;
# the stock-tap captures came out as 0x22042204, I==Q==-7676, exp252-255).
DFE_SEL0_PRE_FILTER = 0x05
DFE_SEL0_STOCK = 0x14
DFE_SEL0_FILTERED = 0x18
# Multi-capture region tables: (SEL0, RATE0 m, MODE or None) per window
# region k=0..3. MODE None = keep the setup value (0x11, domain 0).
#   "taps": identify which tap is live on MT6639 (plus one rate probe);
#   "rate": RATE0 sweep m=0..3 at the stock tap (clock 40<<(3-m) MHz);
#   "modes": DFE MODE probe — 0x11 domain-0 (MT7996), 0x13 / 0x80000013
#            "dense ADC" source modes (MT7922 SDR flow).
# MODE=0x80000013 (bit31 | 0x13, the MT7922 "dense ADC" source mode) is the
# FIRST configuration proven to deliver live time-varying samples on MT6639
# (exp258 r2: clean 14-bit IQ words, zero cross-capture overlap = fresh
# real RF; MODE=0x11 outputs per-tap DC idle markers, 0x13 stalls).
DFE_MODE_DENSE_ADC = 0x80000013
# Region entries: (SEL0, RATE0 m, MODE or None, extras) where extras =
# [(addr, value), ...] FULL writes applied just before the sub-capture
# trigger (read-0 safe). exp258/260 corrected the record: dense mode never
# wrote (the "live" r2 words were vendor-WM window blobs — 100% overlap
# with the WM's own signature captures, flat-spectrum white-noise-like
# debug data, NOT IQ). MODE=0x11 remains the only strobing mode, and it
# outputs per-tap I==Q DC idle markers — the signal never reaches the tap.
# "mt7922ish" probes the priming gaps that could feed the tap:
#   r1: BN clocks full write 0x02003840 (MT7922 chain-clock gates 0x3840
#       + our capture bit; our RMW-clobber leaves BN=0x02000000 and the
#       MT7996 ref says the WM PHY helper keeps 0x01b60000 there)
#   r2: BN clocks 0x01b63840 (WM value + gates + capture bit)
#   r3: MODE=0x80000011 (bit31 | domain-0; MT7922 pairs bit31 with 0x13)
MULTI_REGIONS = {
    "taps": (
        (DFE_SEL0_PRE_FILTER, 3, None, ()),
        (DFE_SEL0_STOCK, 3, None, ()),
        (DFE_SEL0_FILTERED, 3, None, ()),
        (DFE_SEL0_PRE_FILTER, 0, None, ()),
    ),
    "rate": (
        (DFE_SEL0_STOCK, 0, None, ()),
        (DFE_SEL0_STOCK, 1, None, ()),
        (DFE_SEL0_STOCK, 2, None, ()),
        (DFE_SEL0_STOCK, 3, None, ()),
    ),
    "modes": (
        (DFE_SEL0_STOCK, 3, DFE_MODE_DOMAIN0, ()),
        (DFE_SEL0_STOCK, 3, 0x13, ()),
        (DFE_SEL0_STOCK, 3, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_PRE_FILTER, 3, DFE_MODE_DOMAIN0, ()),
    ),
    "dense": (
        (DFE_SEL0_STOCK, 3, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 2, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 1, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 0, DFE_MODE_DENSE_ADC, ()),
    ),
    "dtaps": (
        (DFE_SEL0_PRE_FILTER, 3, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 3, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_FILTERED, 3, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 3, DFE_MODE_DOMAIN0, ()),
    ),
    # dense + a MODE=0x11 warm-up capture before the sweep (exp259 showed
    # dense-first runs write nothing). exp260 falsified the warm-up
    # hypothesis: warm-up + dense still wrote nothing (CR9 ended 0x3fc =
    # warm-up region only) — the exp258 "dense success" was WM-blob
    # contamination. Kept as a regression probe.
    "densewarm": (
        (DFE_SEL0_STOCK, 3, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 2, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 1, DFE_MODE_DENSE_ADC, ()),
        (DFE_SEL0_STOCK, 0, DFE_MODE_DENSE_ADC, ()),
    ),
    # Last safe priming probes for the dead tap feed (exp268):
    #   r0 control (MODE=0x11, CR10=0, CAPTRIG_CFG=0x10)
    #   r1 CR10=0x9c000000 — the MT7922 SDR "plain 32-bit word" value;
    #      bits 30/31 are UNDOCUMENTED in the MT7996 ICAP reference
    #   r2 CR10=0 restore (persistence control — proves r1's value stuck)
    #   r3 CAPTRIG_CFG=0x11 (probe: bit0 on top of SEL_CAPTURE=0x10; role
    #      "not decoded" per w1700k phy.h — worst case the capture stalls)
    "priming2": (
        (DFE_SEL0_STOCK, 3, None, ()),
        (DFE_SEL0_STOCK, 3, None, ((ICAP_CR10, 0x9C000000),)),
        (DFE_SEL0_STOCK, 3, None, ((ICAP_CR10, 0x0),)),
        (DFE_SEL0_STOCK, 3, None, ((CAPTRIG_CFG, 0x11),)),
    ),
    "mt7922ish": (
        (DFE_SEL0_STOCK, 3, None, ()),
        (DFE_SEL0_STOCK, 3, None, ((BN_CLK0, 0x02003840), (BN_CLK1, 0x02003840))),
        (DFE_SEL0_STOCK, 3, None, ((BN_CLK0, 0x01B63840), (BN_CLK1, 0x01B63840))),
        (DFE_SEL0_STOCK, 3, 0x80000011, ()),
    ),
}
DFE_CTRL_EN = 1 << 1
DFE_LANE_DEFAULT = 0x03020100
CAPTRIG_CFG_CAPTURE = 0x10
# CAPTRIG armed value ([26]|[19]|[16]|[8] = 0x04090100): the MT7996
# firmware arm readback AND the MT7922 SDR full write. The old three-RMW
# arm ended at 0x100 under read-0 (the last RMW clobbered [26]/[19]/[16]).
CAPTRIG_ARMED = 0x04090100
POLL_TIMEOUT = 2_000_000


def op_rm(addr: int, clr: int, set_: int) -> tuple[int, ...]:
    return (OP_RMW, addr, clr & 0xFFFFFFFF, set_ & 0xFFFFFFFF, 0)


def op_w(addr: int, val: int) -> tuple[int, ...]:
    return (OP_WR, addr, val & 0xFFFFFFFF, 0, 0)


def op_call(fn: int, a0: int, a1: int, a2: int) -> tuple[int, ...]:
    return (OP_CALL, fn, a0 & 0xFFFFFFFF, a1 & 0xFFFFFFFF, a2 & 0xFFFFFFFF)


def op_poll(
    addr: int, mask: int, want: int, tos: int = POLL_TIMEOUT
) -> tuple[int, ...]:
    return (OP_POLL, addr, mask, want, tos)


def op_delay(us: int) -> tuple[int, ...]:
    return (OP_DELAY, us, 0, 0, 0)


def setup_sequence() -> list[tuple[int, ...]]:
    """Everything before the first CR0 trigger: capture clear, ICAP reset,
    route, stop cycle, BN clocks, DFE configure, CAPTRIG arm — in MediaTek
    order (w1700k capture_setup.h), MT6639 addresses, window route
    (ICAP0 -> SYSRAM 0x00414000). Shared by the single and multi captures.

    No OP_LOG readback loop (the old words 24-43): reads of the 0x83/0x88
    space return 0 from the pump and the capture's path-1 half zeroes the
    status block anyway, so the readbacks were never meaningful (exp254).
    exp233: DO NOT touch CR8 (band/AFE_SEL) — keep the vendor WM's value."""
    s: list[tuple[int, ...]] = []
    # 1. capture clear: CAPTRIG_CFG[7:0]=0, WF_COMM |= [21] then |= [22],
    #    DFE MUX=0, DFE MUX2=0
    s.append(op_rm(CAPTRIG_CFG, 0xFF, 0))
    s.append(op_rm(WF_COMM, 0, 1 << 21))
    s.append(op_rm(WF_COMM, 0, 1 << 22))
    s.append(op_w(DFE_MUX, 0))
    s.append(op_w(DFE_MUX2, 0))
    # ICAP0 SW_RST_B pulse + IDLE
    s.append(op_w(ICAP_CR0, 0))
    s.append(op_w(ICAP_CR0, ICAP_IDLE))
    # packers off (ICAP0 uses none)
    s.append(op_rm(ICAP_CR10, ICAP_PACK_MASK, 0))
    # route type 1: ICAP0 owns the window
    s.append(op_w(ROUTE_GRANT_B, GRANT_BITS))
    s.append(op_rm(ROUTE_OWNER, 0x38, 0))
    s.append(op_rm(ROUTE_WINDOW, 0, 0x02000000))
    s.append(op_rm(ROUTE_WPATH, 0x401, 0x400))  # ICAP0 window path, no pool
    # stop cycle (does not bound the landing; captures end at ADDR0_END)
    s.append(op_w(ICAP_CR5, 0x400))
    # 3. baseband capture clocks: BN_CLK0/1 |= CAPTURE
    s.append(op_rm(BN_CLK0, 0, BN_CLK_CAPTURE))
    s.append(op_rm(BN_CLK1, 0, BN_CLK_CAPTURE))
    # 4. capture configure: DFE CTRL = EN (FULL write: reads return 0, and
    #    bit0 FREEZE / bit2 PAIR_HOLD must be cleared — a frozen CTRL writes
    #    one constant sample), DFE+0xc00[19:18]=0 (domain-0),
    #    WF_COMM[22:21]=0, CAPTRIG_CFG[7:0]=0x10, DFE MODE=0x11, DFE LANE
    s.append(op_w(DFE_CTRL, DFE_CTRL_EN))
    s.append(op_rm(DFE_C00, 0xC0000, 0))
    s.append(op_rm(WF_COMM, 0x600000, 0))
    s.append(op_rm(CAPTRIG_CFG, 0xFF, CAPTRIG_CFG_CAPTURE))
    s.append(op_w(DFE_MODE, DFE_MODE_DOMAIN0))
    s.append(op_w(DFE_LANE, DFE_LANE_DEFAULT))
    # 6. capture trigger: CAPTRIG ONE full write of the armed value
    #    (0x04090100 = [26]|[19]|[16]|[8], the MT7996 arm readback and the
    #    MT7922 SDR write) + event word 0. The old 3-RMW arm collapsed to
    #    0x100 under read-0 — the last RMW clobbered [26]/[19]/[16].
    s.append(op_w(CAPTRIG, CAPTRIG_ARMED))
    s.append(op_w(CAPTRIG_EVT, 0))
    return s


def sub_capture(
    k: int,
    sel: int,
    m: int,
    mode: int | None = None,
    extras: tuple[tuple[int, int], ...] = (),
) -> list[tuple[int, ...]]:
    """One 256-beat sub-capture into window region k: optional DFE MODE
    write, per-region FULL-write extras (priming probes), DFE_MUX full
    write (SEL0 tap | RATE0 m<<16 | ACT0), ADDR0 = beats [256k, 256k+255]
    (CR2/CR3 in 4-byte units), then IDLE -> ARM -> TRIGGER + busy poll."""
    s: list[tuple[int, ...]] = []
    if mode is not None:
        s.append(op_w(DFE_MODE, mode))
    for addr, val in extras:
        s.append(op_w(addr, val))
    s += [
        op_w(DFE_MUX, sel | (m << 16) | DFE_MUX_ACT0),
        op_w(ICAP_CR2, k << 10),
        op_w(ICAP_CR3, (k << 10) | 0x3FF),
        op_delay(10),  # DFE rate/tap settling
        op_w(ICAP_CR0, ICAP_IDLE),
        op_w(ICAP_CR0, ICAP_ARM),
        op_w(ICAP_CR0, ICAP_TRIGGER),
        op_poll(ICAP_CR0, ICAP_CAPTURE_BUSY, 0),
    ]
    return s


def arm_sequence(ring: bool = False) -> list[tuple[int, ...]]:
    """Single window capture (region 0, stock tap, BW20-native m=3) or
    RING mode. ring=True: pointer wraps, CAPTURE never clears, no poll-clear,
    no disarm — the ring keeps running for the host live-read test."""
    s = setup_sequence()
    # 5. node DFE mux: ONE full write (SEL0 | RATE0 | ACT0) — reads of the
    #    0x83xxxxxx space return 0, so an RMW chain clobbers earlier fields.
    s.append(op_w(DFE_MUX, DFE_MUX_BASE | DFE_MUX_RATE0_BW20))
    # ADDR0 = [0, 0x3ff] = beats 0..255 (4 KiB: path-0 words 0..511). The
    # status block sits in the path-1 half (window words 1024+), outside
    # this range; words 512..1023 stay stale (exp254/exp255).
    s.append(op_w(ICAP_CR2, 0))
    s.append(op_w(ICAP_CR3, 0x3FF))
    # 2. CAPTURE on ICAP0: IDLE -> ARM -> TRIGGER
    s.append(op_w(ICAP_CR0, ICAP_IDLE))
    if ring:
        # exp237 RING mode: ARM|RING then TRIGGER|RING — the pointer wraps
        # at ADDR0_END, CAPTURE never clears, the ring runs until EN=0.
        # No busy-poll (it would never clear), no disarm (the ring must KEEP
        # running so the host can test live reads: the MT7996 icap.h HAZARD
        # says host window reads alias while EN=1 — verify on MT6639).
        s.append(op_w(ICAP_CR0, ICAP_ARM | ICAP_RING))
        s.append(op_w(ICAP_CR0, ICAP_TRIGGER | ICAP_RING))
        # short poll: CAPTURE bit SET (ring started), not cleared
        s.append(op_poll(ICAP_CR0, ICAP_CAPTURE_BUSY, ICAP_CAPTURE_BUSY))
        return s
    s.append(op_w(ICAP_CR0, ICAP_ARM))
    s.append(op_w(ICAP_CR0, ICAP_TRIGGER))
    # wait for the capture to complete (CR0 CAPTURE bit clears)
    s.append(op_poll(ICAP_CR0, ICAP_CAPTURE_BUSY, 0))
    return s


def timing_sequence() -> list[tuple[int, ...]]:
    """RATE0 sample-clock measurement WITHOUT live RF (roadmap item 1).

    The capture path strobes and completes under MODE=0x11 for every m
    (exp256/261: beats land, CR9 correct) even though the tap output is a
    DC idle marker — so the capture DURATION still measures the sample
    clock. One pump run: two control counter reads, then four 256-beat
    sub-captures (m=3,2,1,0, tap 0x14) with a counter read into the
    mailbox dead slots before each region and one after the last. The host
    reads 0x0883c0..0x0883dc after the run: t1-t0 = control loop cost,
    then per-region durations ≈ 512 samples / (40<<(3-m)) Hz + config
    overhead — m=3 ~13 us vs m=0 ~2 us at a 1 MHz counter.

    Mailbox slots (MCU 0x004083c0+): c0=control A, c4=control B,
    c8/cc/d0/d4 = t before regions 0..3, d8 = t after region 3."""
    s = setup_sequence()
    s.append((OP_XFER, TIMER, MB_BASE, 0, 0))
    s.append((OP_XFER, TIMER, MB_BASE + 4, 0, 0))
    for k, m in enumerate((3, 2, 1, 0)):
        s.append((OP_XFER, TIMER, MB_BASE + 8 + 4 * k, 0, 0))
        s += sub_capture(k, DFE_SEL0_STOCK, m)
    s.append((OP_XFER, TIMER, MB_BASE + 24, 0, 0))
    return s


def mbtest_sequence() -> list[tuple[int, ...]]:
    """Mailbox landing + timer-candidate probe (no capture hardware touch).

    Three known constants land in mailbox dead slots c0..c2 (do pump
    stores to 0x004083c0+ work at all? window stores drop, status stores
    land — the mailbox page is untested), then OP_XFERs five candidate
    counter addresses into c3..c7. exp264 RESULT: the constants LANDED
    (mailbox stores work) but op 3 (0x89020068, the MT7922 TIMER)
    TRAPPED — a load access fault on MT6639 (PH_TRAPPED + halt; the WM
    recovers via the driver's firmware reload). mbtest2 below drops it."""
    return [
        op_w(MB_BASE, 0xA0A0_A0A0),
        op_w(MB_BASE + 4, 0xA1A1_A1A1),
        op_w(MB_BASE + 8, 0xA2A2_A2A2),
        (OP_XFER, 0x8902_0068, MB_BASE + 12, 0, 0),
        (OP_XFER, 0x8901_0080, MB_BASE + 16, 0, 0),
        (OP_XFER, 0x8901_00B0, MB_BASE + 20, 0, 0),
        (OP_XFER, 0x8905_0100, MB_BASE + 24, 0, 0),
        (OP_XFER, 0x8905_0200, MB_BASE + 28, 0, 0),
    ]


def mbtest2_sequence() -> list[tuple[int, ...]]:
    """Probe round 2: the four ROM-referenced 0x89 pages (the MT7922 TIMER
    0x89020068 TRAPS on MT6639 — exp264 — and is excluded) plus an XFER
    control (c7 = the status magic word, expect 0xDE7927A7):
      c3 0x89050100 (17 ROM refs), c4 0x89050200,
      c5 0x89010080, c6 0x890100b0 (ROM register-helper pages).
    Runs repeat (flood-driven); the host differences the slots between
    runs — a free-running counter advances by rate x dt."""
    return [
        op_w(MB_BASE, 0xA0A0_A0A0),
        op_w(MB_BASE + 4, 0xA1A1_A1A1),
        op_w(MB_BASE + 8, 0xA2A2_A2A2),
        (OP_XFER, 0x8905_0100, MB_BASE + 12, 0, 0),
        (OP_XFER, 0x8905_0200, MB_BASE + 16, 0, 0),
        (OP_XFER, 0x8901_0080, MB_BASE + 20, 0, 0),
        (OP_XFER, 0x8901_00B0, MB_BASE + 24, 0, 0),
        (OP_XFER, STATUS_MCU, MB_BASE + 28, 0, 0),
    ]


def timing2_sequence(m_order=(3, 2, 1, 0)) -> list[tuple[int, ...]]:
    """RATE0 m law via OP_PCOUNT relative clocks (no absolute time source
    needed — none exists on MT6639, exp264). One pump run: setup, then
    four 256-beat sub-captures (tap 0x14, MODE=0x11 — the only strobing
    mode) each followed by an OP_PCOUNT that records the busy-wait
    iteration count into mailbox slot c0..c3 (MB_BASE+4k). The counts are
    proportional to capture durations: the MT7996 reference law (sample
    clock 40<<(3-m) MHz, 512 samples/capture) predicts
    count(m3):count(m2):count(m1):count(m0) = 8:4:2:1.

    exp266 measured (34,34,6,6) — a TWO-LEVEL pattern ({m3,m2} vs
    {m1,m0}, ratio ~5.7-6.6), NOT the 8:4:2:1 law, and stable to ±1 spin
    across 5 runs. Confound: region k also fixed the window page (regions
    0/1 write page 0, regions 2/3 page 2), so "m-driven" vs
    "region/bank-driven" was unresolved. timing2s (m_order=(0,1,2,3))
    swaps the m assignment: m-driven two-level => (6,6,34,34);
    region-driven => (34,34,6,6) again."""
    s = setup_sequence()
    for k, m in enumerate(m_order):
        s += [
            op_w(DFE_MUX, DFE_SEL0_STOCK | (m << 16) | DFE_MUX_ACT0),
            op_w(ICAP_CR2, k << 10),
            op_w(ICAP_CR3, (k << 10) | 0x3FF),
            op_delay(10),
            op_w(ICAP_CR0, ICAP_IDLE),
            op_w(ICAP_CR0, ICAP_ARM),
            op_w(ICAP_CR0, ICAP_TRIGGER),
            (OP_PCOUNT, MB_BASE + 4 * k, 50_000, 0, 0),
        ]
    return s


def multi_sequence(variant: str) -> list[tuple[int, ...]]:
    """Four 256-beat sub-captures into four disjoint window regions with
    different DFE settings (MULTI_REGIONS[variant]), ONE pump run — the
    host reads the whole 16 KiB window and sees every variant at a fixed
    region. Stateless by design: MCU stores into the capture-window pages
    are dropped (exp255), so no scratch word can carry sweep state between
    runs; region position itself encodes the variant. The "timing",
    "timing2", "mbtest" and "mbtest2" variants are the counter-log /
    mailbox-probe sequences (not MULTI_REGIONS entries)."""
    if variant == "timing":
        return timing_sequence()
    if variant == "timing2":
        return timing2_sequence()
    if variant == "timing2s":
        return timing2_sequence((0, 1, 2, 3))
    if variant == "mbtest":
        return mbtest_sequence()
    if variant == "mbtest2":
        return mbtest2_sequence()
    s = setup_sequence()
    if variant == "densewarm":
        # MODE=0x11 warm-up capture (region 0, overwritten by the m=3
        # dense region below): see MULTI_REGIONS["densewarm"].
        s += sub_capture(0, DFE_SEL0_STOCK, 3, DFE_MODE_DOMAIN0)
    for k, (sel, m, mode, extras) in enumerate(MULTI_REGIONS[variant]):
        s += sub_capture(k, sel, m, mode, extras)
    return s


def disarm_sequence() -> list[tuple[int, ...]]:
    """Retire: release the window grant, EN=0, CAPTRIG off. After this the
    host may read the window (0x094000) — the grant must be released or the
    host read returns frozen values (w1700k cap_route hazard)."""
    return [
        op_w(ROUTE_GRANT_B, 0),
        op_w(ICAP_CR0, ICAP_IDLE),
        op_w(CAPTRIG, 0),
        op_rm(CAPTRIG_CFG, 0xFF, 0),
    ]


def serialize(ops: list[tuple[int, ...]]) -> bytes:
    """Pack an op list into little-endian u32 words (5 per op) for the pump
    control block (placed in free ULM by the no-disk loader)."""
    out = bytearray()
    for o in ops:
        if len(o) != 5:
            raise ValueError(f"op must be 5 words: {o}")
        out += struct.pack("<5I", *o)
    return bytes(out)


def selftest() -> int:
    arm = arm_sequence()
    disarm = disarm_sequence()
    blob = serialize(arm + disarm)
    assert len(blob) == (len(arm) + len(disarm)) * 20, len(blob)
    # round-trip parse
    ops = [
        tuple(struct.unpack_from("<5I", blob, i * 20))
        for i in range(len(arm) + len(disarm))
    ]
    assert ops == list(arm) + list(disarm)
    # spot-check the sequence touches the key MT6639 registers
    addrs = {o[1] for o in ops if o[0] in (OP_RMW, OP_WR, OP_POLL)}
    for must in (
        ICAP_CR0,
        ICAP_CR3,
        ROUTE_GRANT_B,
        ROUTE_WPATH,
        DFE_MUX,
        CAPTRIG,
        WF_COMM,
        BN_CLK0,
        BN_CLK1,
    ):
        assert must in addrs, hex(must)
    # the trigger op must come after the DFE mux + route setup
    idx_trig = next(
        i for i, o in enumerate(ops) if o == (OP_WR, ICAP_CR0, ICAP_TRIGGER, 0, 0)
    )
    idx_mux = next(
        i
        for i, o in enumerate(ops)
        if o == (OP_WR, DFE_MUX, DFE_MUX_BASE | DFE_MUX_RATE0_BW20, 0, 0)
    )
    assert idx_mux < idx_trig, "DFE mux must precede the trigger"
    # DFE_CTRL is a FULL write (EN only: FREEZE/PAIR_HOLD cleared, read-0 safe)
    assert (OP_WR, DFE_CTRL, DFE_CTRL_EN, 0, 0) in ops
    # multi variants: region sub-captures, disjoint CR2 windows,
    # DFE mux full write before each trigger, polls between regions
    for variant in MULTI_REGIONS:
        mops = multi_sequence(variant) + disarm_sequence()
        mblob = serialize(mops)
        assert len(mblob) == len(mops) * 20
        warm = variant == "densewarm"
        nreg = len(MULTI_REGIONS[variant]) + (1 if warm else 0)
        rounds = [o for o in mops if o == (OP_WR, ICAP_CR0, ICAP_TRIGGER, 0, 0)]
        assert len(rounds) == nreg, variant
        cr2s = [o[2] for o in mops if o[0] == OP_WR and o[1] == ICAP_CR2]
        exp_cr2 = ([0] if warm else []) + [k << 10 for k in range(4)]
        assert cr2s == exp_cr2, (variant, cr2s)
        cr3s = [o[2] for o in mops if o[0] == OP_WR and o[1] == ICAP_CR3]
        exp_cr3 = ([0x3FF] if warm else []) + [0x3FF, 0x7FF, 0xBFF, 0xFFF]
        assert cr3s == exp_cr3, (variant, cr3s)
        for k, (sel, m, mode, extras) in enumerate(MULTI_REGIONS[variant]):
            assert (OP_WR, DFE_MUX, sel | (m << 16) | DFE_MUX_ACT0, 0, 0) in mops
            if mode is not None:
                assert (OP_WR, DFE_MODE, mode, 0, 0) in mops
            for addr, val in extras:
                assert (OP_WR, addr, val, 0, 0) in mops
        # CAPTRIG arms with ONE full write of the armed value (read-0 safe)
        assert (OP_WR, CAPTRIG, CAPTRIG_ARMED, 0, 0) in mops
        assert not any(o[0] == OP_RMW and o[1] == CAPTRIG for o in mops)
    # timing variant: 2 control + 4 per-region + 1 final counter reads
    tops = multi_sequence("timing") + disarm_sequence()
    xfers = [o for o in tops if o[0] == OP_XFER]
    assert len(xfers) == 7, len(xfers)
    assert xfers[0] == (OP_XFER, TIMER, MB_BASE, 0, 0)
    assert xfers[1] == (OP_XFER, TIMER, MB_BASE + 4, 0, 0)
    assert [o[2] for o in xfers[2:6]] == [MB_BASE + 8 + 4 * k for k in range(4)]
    assert xfers[6] == (OP_XFER, TIMER, MB_BASE + 24, 0, 0)
    assert all(o[1] == TIMER for o in xfers)
    # mbtest: 3 constant writes + 5 candidate XFERs, no capture hardware
    mbops = multi_sequence("mbtest")
    assert len(mbops) == 8
    assert mbops[:3] == [
        (OP_WR, MB_BASE + 4 * k, v, 0, 0)
        for k, v in enumerate((0xA0A0A0A0, 0xA1A1A1A1, 0xA2A2A2A2))
    ]
    assert [o[0] for o in mbops[3:]] == [OP_XFER] * 5
    assert not any(o[1] in (ICAP_CR0, DFE_MUX, ROUTE_GRANT_B) for o in mbops)
    # mbtest2: the trapping MT7922 TIMER is excluded; c7 is the XFER
    # control (status magic word)
    mb2 = multi_sequence("mbtest2")
    assert len(mb2) == 8
    assert all(o[1] != TIMER for o in mb2)
    assert mb2[7] == (OP_XFER, STATUS_MCU, MB_BASE + 28, 0, 0)
    # timing2: four OP_PCOUNT slots (m=3,2,1,0), each after a trigger
    t2 = multi_sequence("timing2")
    pcounts = [o for o in t2 if o[0] == OP_PCOUNT]
    assert len(pcounts) == 4
    assert [o[1] for o in pcounts] == [MB_BASE + 4 * k for k in range(4)]
    assert all(o[2] == 50_000 for o in pcounts)
    muxes = [o[2] for o in t2 if o[0] == OP_WR and o[1] == DFE_MUX and o[2] != 0]
    assert muxes == [0x230014, 0x220014, 0x210014, 0x200014], muxes
    # timing2s: same four regions, m order swapped (0,1,2,3) — the
    # m-driven vs region-driven discriminator
    t2s = multi_sequence("timing2s")
    muxes_s = [o[2] for o in t2s if o[0] == OP_WR and o[1] == DFE_MUX and o[2] != 0]
    assert muxes_s == [0x200014, 0x210014, 0x220014, 0x230014], muxes_s
    cr2s = [o[2] for o in t2s if o[0] == OP_WR and o[1] == ICAP_CR2]
    assert cr2s == [0, 0x400, 0x800, 0xC00], cr2s
    # disarm releases the grant
    assert ops[-4] == (OP_WR, ROUTE_GRANT_B, 0, 0, 0)
    print(
        f"selftest OK: {len(arm)} arm + {len(disarm)} disarm ops, "
        f"{len(blob)} bytes; key regs present; order sane"
    )
    print(
        f"  placeholders (RE-pending): ROUTE_FN=0x{ROUTE_FN:08x} "
        f"FW_EVT_ALLOC=0x{FW_EVT_ALLOC:08x} FW_EVT_SEND=0x{FW_EVT_SEND:08x} "
        f"POOL_BASE=0x{POOL_BASE:08x}"
    )
    return 0


OPS_MAGIC = 0x31504F4D  # "MOP1" LE — matches pump-fw/src/main.rs


def emit_blob(
    mode: str,
    out,
    poll_timeout: int | None = None,
    ring: bool = False,
    multi: str | None = None,
) -> int:
    """Write the pump ops blob: 12-byte header {magic, mode, count} +
    serialized ops (consumed by pump-fw via include_bytes).
    poll_timeout: override the OP_POLL spin budget (fires use a small
    value so a non-capturing arm cannot freeze the WM for long).
    ring: RING-mode blob (no disarm — the ring keeps running).
    multi: MULTI_REGIONS key — four sub-captures in one run."""
    if multi is not None:
        ops = multi_sequence(multi) + disarm_sequence()
    else:
        ops = arm_sequence(ring) + ([] if ring else disarm_sequence())
    if poll_timeout is not None:
        ops = [
            (o[0], o[1], o[2], o[3], poll_timeout) if o[0] == OP_POLL else o
            for o in ops
        ]
    body = serialize(ops)
    header = struct.pack("<III", OPS_MAGIC, 1 if mode == "halt" else 0, len(ops))
    from pathlib import Path

    out = Path(out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(header + body)
    print(f"wrote {out}: {len(header) + len(body)} B ({len(ops)} ops, mode={mode})")
    return 0


def main() -> int:
    import argparse
    from pathlib import Path

    ap = argparse.ArgumentParser()
    ap.add_argument("--emit-blob", action="store_true")
    ap.add_argument("--mode", choices=("halt", "ret"), default="halt")
    ap.add_argument("--poll-timeout", type=int)
    ap.add_argument(
        "--ring",
        action="store_true",
        help="RING-mode blob (exp237: wrap capture, no disarm)",
    )
    ap.add_argument(
        "--multi",
        choices=(*MULTI_REGIONS, "timing", "timing2", "timing2s", "mbtest", "mbtest2"),
        help="four sub-captures in four window regions, one run "
        "(taps/rate/modes/dense*/mt7922ish probes; "
        "timing: counter log; timing2/timing2s: OP_PCOUNT "
        "relative clocks for the RATE0 m law (2s = swapped "
        "m order); mbtest/mbtest2: mailbox landing + "
        "timer probe)",
    )
    ap.add_argument(
        "--out",
        default=str(Path(__file__).resolve().parent.parent / "pump-fw/src/ops.bin"),
    )
    a = ap.parse_args()
    if a.emit_blob:
        return emit_blob(a.mode, a.out, a.poll_timeout, ring=a.ring, multi=a.multi)
    return selftest()


if __name__ == "__main__":
    raise SystemExit(main())
