#!/usr/bin/env python3
"""build_fw_image — wrap the wm0 responder ELF into a bootable MT6639 RAM image.

Layout (docs/protocol.md §6, implemented by firmware/proto/src/image.rs):

    region 0: addr 0x0091c000, PLAIN (no ENCRYPT bit) + OVERRIDE_ADDR,
              payload = the ELF's loadable segments (flat, linked at
              0x0091c000 by firmware/wm0/wm0.ld)
    regions 1-5: vendor addresses kept for reference, len = 0, NON_DL
              (the driver skips them; the offset advance is 0)

The stock driver then: streams region 0 unencrypted (gen_dl_mode emits
NEED_RSP only), skips 1-5, and FW_START_REQ with OVERRIDE jumps to
0x0091c000 = wm0.

usage: build_fw_image.py [--wm0 PATH] [--out PATH]
"""

from __future__ import annotations

import argparse
import struct
import sys
import time
from pathlib import Path

# Vendor MT6639 region table (protocol.md §6) — addresses kept, lengths
# zeroed for the skipped regions.
REGIONS = [
    # (addr, feature bits)
    (0x0091C000, 0x20),  # WM entry: PLAIN + OVERRIDE (real payload)
    (0x02212800, 0x40),  # NON_DL, len 0
    (0x00404000, 0x40),
    (0xE0140000, 0x40),
    (0xE006C000, 0x40),
    (0xE0114800, 0x40),
]
TRAILER_LEN = 36
REGION_LEN = 40

# The vendor 68-byte release-info marker block (plaintext `#`-delimited
# CMD_VER string between the payloads and the region table). The driver
# parses it at load time walking TLVs at offset+16; a malformed block can
# make it read past the buffer (docs/firmware-format.md). Copied verbatim
# from the vendor image as a format template.
VENDOR_MARKER = bytes.fromhex(
    "23232323232323232323232323232323"  # ################
    "20000000"  # u32 0x20
    "1b000103"  # u24 + u8
    "434d445f5645523a303030312e30303030"  # "CMD_VER:0001.0000"
    "2e303030302e30303030"  # ".0000.0000"
    "00"  # NUL
    "23232323232323232323232323232323"
)  # ################
assert len(VENDOR_MARKER) == 68, len(VENDOR_MARKER)
assert b"CMD_VER:0001.0000.0000.0000" in VENDOR_MARKER


def pda_checksum(data: bytes) -> int:
    """PDA download checksum (word LFSR, polynomial 0x10921111) — the same
    recurrence tools/parse_fw_image.py verifies against the vendor regions
    (every vendor region payload ends in a compensating word returning 0;
    the loader REJECTS regions that fail it — docs/firmware-format.md)."""
    state = 0
    for (word,) in struct.iter_unpack("<I", data):
        parity = bin(state & 0x10921111).count("1") & 1
        state = (state >> 1) ^ (parity << 31) ^ word
    return state


def with_pda(code: bytes) -> bytes:
    """Append the 16-byte region trailer: zero padding to 16, then 16
    trailer bytes whose last word compensates the LFSR to 0 (mt7922-sdr
    layout; w1700k: 'sizes include each region's 16-byte trailer')."""
    img = code + bytes(-len(code) % 16) + bytes(16)
    w = pda_checksum(img)  # last word still zero here
    img = img[:-4] + struct.pack("<I", w)
    assert pda_checksum(img) == 0, "PDA compensation failed"
    return img


def elf_loadable_segments(path: Path) -> list[tuple[int, bytes]]:
    """Return [(vaddr, bytes)] for PT_LOAD segments of an elf32 LE binary."""
    b = path.read_bytes()
    if b[:4] != b"\x7fELF" or b[4] != 1:
        raise SystemExit(f"{path}: not a 32-bit ELF")
    if b[5] != 1:
        raise SystemExit(f"{path}: not little-endian")
    (e_phoff,) = struct.unpack_from("<I", b, 28)
    (e_phentsize, e_phnum) = struct.unpack_from("<HH", b, 42)
    segs = []
    for i in range(e_phnum):
        off = e_phoff + i * e_phentsize
        (
            p_type,
            p_offset,
            p_vaddr,
            _p_paddr,
            _p_filesz,
            _p_memsz,
            _p_flags,
            _p_align,
        ) = struct.unpack_from("<IIIIIIII", b, off)
        if p_type != 1:  # PT_LOAD
            continue
        filesz = _p_filesz
        segs.append((p_vaddr, b[p_offset : p_offset + filesz]))
    if not segs:
        raise SystemExit(f"{path}: no PT_LOAD segments")
    return segs


def flat_payload(segs: list[tuple[int, bytes]], base: int) -> bytes:
    """Flatten loadable segments into one blob linked at `base`."""
    lo = min(v for v, _ in segs)
    if lo != base:
        raise SystemExit(f"segments start at {lo:#x}, linker base is {base:#x}")
    hi = max(v + len(d) for v, d in segs)
    out = bytearray(hi - base)
    for v, d in segs:
        out[v - base : v - base + len(d)] = d
    return bytes(out)


def region_entry(addr: int, length: int, feature: int) -> bytes:
    r = bytearray(REGION_LEN)
    struct.pack_into("<I", r, 16, addr)
    struct.pack_into("<I", r, 20, length)
    r[24] = feature
    return bytes(r)


def build_image(payload: bytes) -> bytes:
    body = with_pda(payload)
    out = bytearray(body)
    out += VENDOR_MARKER
    # region table: region[0] first (farthest from trailer); len includes
    # the 16-byte PDA trailer (w1700k: "sizes include each region's
    # 16-byte trailer")
    out += region_entry(REGIONS[0][0], len(body), REGIONS[0][1])
    for addr, feat in REGIONS[1:]:
        out += region_entry(addr, 0, feat)
    # trailer (36 B): chip 0x15, 6 regions, format v2, flag 0x1.
    # Field offsets verified by the fw0 fire (driver %.10s print):
    # fw_ver at [7:17], build_date at [17:32], crc at [32:36].
    tr = bytearray(TRAILER_LEN)
    tr[0] = 0x15
    tr[2] = len(REGIONS)
    tr[3] = 2
    tr[4] = 0x1
    tr[7:17] = b"___wm00002"
    build = time.strftime("%Y%m%d%H%M%S").encode()
    tr[17 : 17 + len(build)] = build
    # crc stays 0 — the driver never checks it (protocol.md §6)
    out += tr
    return bytes(out)


def vendor_r0_payload(vendor_bin: Path) -> tuple[bytes, int]:
    """Extract region 0 (payload bytes, feature_set) from a vendor RAM bin.
    Used for A/B experiments: the vendor entry code passthrough keeps the
    region's own PDA trailer and ENCRYPT|OVERRIDE features verbatim."""
    b = vendor_bin.read_bytes()
    n = len(b)
    n_region = b[n - 36 + 2]
    table_start = n - 36 - n_region * REGION_LEN
    r = b[table_start : table_start + REGION_LEN]
    addr, ln = struct.unpack_from("<II", r, 16)
    feat = r[24]
    payload = b[0:ln]
    if len(payload) != ln:
        raise SystemExit("vendor bin truncated")
    if addr != 0x0091C000:
        raise SystemExit(f"vendor region 0 addr {addr:#x} != 0x0091c000")
    return payload, feat


def build_image_raw(body: bytes, feat0: int) -> bytes:
    """Image with a ready region-0 body (PDA already included) and
    explicit region-0 feature bits."""
    out = bytearray(body)
    out += VENDOR_MARKER
    out += region_entry(REGIONS[0][0], len(body), feat0)
    for addr, feat in REGIONS[1:]:
        out += region_entry(addr, 0, feat)
    tr = bytearray(TRAILER_LEN)
    tr[0] = 0x15
    tr[2] = len(REGIONS)
    tr[3] = 2
    tr[4] = 0x1
    tr[7:17] = b"__vndr0__2"
    build = time.strftime("%Y%m%d%H%M%S").encode()
    tr[17 : 17 + len(build)] = build
    out += tr
    return bytes(out)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    root = Path(__file__).resolve().parent.parent
    ap.add_argument(
        "--wm0",
        type=Path,
        default=root / "firmware/wm0/target/riscv32imac-unknown-none-elf/release/wm0",
    )
    ap.add_argument(
        "--out", type=Path, default=root / "build/probe/ram-image/wm0-fw0.bin"
    )
    ap.add_argument(
        "--r0-passthrough",
        type=Path,
        default=None,
        help="use the vendor bin's region 0 payload verbatim "
        "(ENCRYPT|OVERRIDE, own PDA) — A/B experiment "
        "mode; regions 1-5 stay NON_DL len=0",
    )
    a = ap.parse_args()
    import hashlib

    if a.r0_passthrough:
        payload, feat = vendor_r0_payload(a.r0_passthrough)
        img = build_image_raw(payload, feat)
        a.out.parent.mkdir(parents=True, exist_ok=True)
        a.out.write_bytes(img)
        sha = hashlib.sha256(img).hexdigest()[:16]
        print(
            f"vendor r0 passthrough: {len(payload)} B payload "
            f"(feat={feat:#x}, own PDA) @ 0x0091c000"
        )
        print(f"image: {a.out} {len(img)} bytes sha256={sha}")
        return 0
    if not a.wm0.exists():
        raise SystemExit(
            f"wm0 ELF not found: {a.wm0} (cd firmware/wm0 && cargo build --release)"
        )
    segs = elf_loadable_segments(a.wm0)
    payload = flat_payload(segs, 0x0091C000)
    img = build_image(payload)
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_bytes(img)
    sha = hashlib.sha256(img).hexdigest()[:16]
    body_len = len(with_pda(payload))
    print(f"segments: {[(hex(v), len(d)) for v, d in segs]}")
    print(
        f"payload: {len(payload)} B code + 16 B PDA trailer = {body_len} B "
        f"@ 0x0091c000 (PLAIN, OVERRIDE)"
    )
    print(f"image: {a.out} {len(img)} bytes sha256={sha}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
