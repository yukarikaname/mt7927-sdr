#!/usr/bin/env python3
"""ROM API-table scanner for the MT6639 ROM dump (research input).

Finds the API table (a run of ROM-pointer entries — the FW_STATE setter
0x837d1c / getter 0x837d32 sit at 0x825368/0x82536c, mirrored at
+0x80000), then LUI-scans each target's first N words for references to
the functional register spaces that matter to wm0:

  0x83080/0x83081/0x83090/0x83091  BN_CLK gates / filter class (clocks, rate)
  0x830a1/0x830ad/0x830a3/0x830dc  CAPTRIG / DFE / WF_COMM (capture priming)
  0x83000-0x83003                  CSD gain blocks
  0x88009                          route grants
  0x820e3                          MAC clocks (TRAPS from wm0 stores, fw0v)
  0x80023                          ICAP
  0x7c020/0x7c060/0x7c004          CONN_INFRA / (mt7922 bridge page — absent)
  0x89020                          TIMER-ish (TRAPS, exp264)

Usage: rom_api_scan.py <rom.bin> [--table=0x824fb8:0x825f48] [--words=256]

Result (fw2c-era scan, 2026-12-28): 107 of 997 entries hit — clusters at
BN_CLK (~30, 0x8423xx-0x843xxx), MACCLK (~30, 0x829eae-0x82a076, uniform
0x38 spacing), CSD (~10, 0x8433xx+), FLT0 (~6), ICAP (13 consecutive
return-0 stubs 0x832a24-0x832a56 + real dispatchers 0x8329a4/0x832a58/
0x832a78). Style: GP-relative bases + helper jalr chains + EXEC.IT
codense — full service RE is slow; the map is the deliverable.
"""

from __future__ import annotations

import argparse
import struct
from pathlib import Path

NAMES = {
    0x7C004: "BRIDGE",
    0x7C020: "CONN2",
    0x7C060: "CONN6",
    0x80023: "ICAP",
    0x820E3: "MACCLK",
    0x83000: "CSD",
    0x83001: "CSD1",
    0x83002: "CSD2",
    0x83003: "CSD3",
    0x83080: "BN_CLK0",
    0x83081: "FLT0",
    0x83090: "BN_CLK1",
    0x83091: "FLT1",
    0x830A1: "CAPTRIG",
    0x830A3: "WF_COMM",
    0x830AD: "DFE",
    0x830DC: "DFE_C",
    0x88009: "ROUTE",
    0x89020: "TIMER",
}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("rom")
    ap.add_argument("--table", default="0x824fb8:0x825f48")
    ap.add_argument("--words", type=int, default=256)
    ap.add_argument("--base", type=lambda x: int(x, 0), default=0x800000)
    args = ap.parse_args()

    data = Path(args.rom).read_bytes()
    end = args.base + len(data)

    def is_rom_ptr(w: int) -> bool:
        # halfword-aligned (RVC): the getter target 0x837d32 is 2-mod-4
        return args.base <= w < end and (w & 1) == 0

    t0, t1 = (int(x, 0) for x in args.table.split(":"))
    entries = [
        (addr, struct.unpack_from("<I", data, addr - args.base)[0])
        for addr in range(t0, t1 + 4, 4)
    ]
    hits = []
    for addr, tgt in entries:
        off = tgt - args.base
        if off < 0 or off + 4 > len(data):
            continue
        found = set()
        for i in range(args.words):
            o = off + i * 4
            if o + 4 > len(data):
                break
            w = struct.unpack_from("<I", data, o)[0]
            if (w & 0x7F) == 0x37:  # LUI
                imm = (w >> 12) & 0xFFFFF
                if imm in NAMES:
                    found.add(imm)
        if found:
            hits.append((addr, tgt, sorted(found)))

    print(
        f"table 0x{t0:08x}..0x{t1:08x}: {len(entries)} entries, "
        f"{len(hits)} reference interesting spaces"
    )
    for addr, tgt, imms in hits:
        tag = "+".join(NAMES[i] for i in imms)
        print(f"  slot 0x{addr:08x} -> 0x{tgt:08x}  [{tag}]")


if __name__ == "__main__":
    main()
