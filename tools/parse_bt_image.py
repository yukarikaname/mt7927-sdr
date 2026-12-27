#!/usr/bin/env python3
"""Parse a MediaTek BT firmware container (BT_RAM_CODE_MT*_hdr.bin).

Original implementation for mt7927-sdr, written against the container
layout the open Linux Bluetooth stack parses (drivers/bluetooth/btmtk.c:
struct btmtk_patch_header / btmtk_global_desc / btmtk_section_map, ISC
license). See docs/bt.md for the full transcription with
references.

Layout (all little-endian, packed):

    [patch header 32B]
    [global descriptor 64B]
    [section map x section_num, 64B each]
    [section payloads at absolute `secoffset` positions]

For MT6639 combo blobs the driver downloads only sections whose
`dlmodecrctype` byte 0 equals 0x01 (btmtk.c:251-256); this tool flags those
sections so an extractor can pull just the BT parts.

Usage: parse_bt_image.py BT_RAM_CODE_MT6639_2_1_hdr.bin [--dump DIR]
"""

import argparse
import struct
import sys
from pathlib import Path

HEADER_SIZE = 32
GD_SIZE = 64
SEC_MAP_SIZE = 64

HEADER_FMT = "<16s4sHHI"  # datetime[16], platform[4], hwver, swver, magicnum
GD_FMT = "<4I48s"  # patch_ver, sub_sys, feature_opt, section_num, reserved
SECMAP_COMMON_FMT = "<III"  # sectype, secoffset, secsize (12 bytes)
SECMAP_SPEC_FMT = "<7I24s"  # bin_info_spec: 7 LE32 + reserved[6] (52 bytes)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("image", type=Path)
    ap.add_argument("--dump", type=Path, help="optional directory for section payloads")
    ap.add_argument(
        "--bt-only",
        action="store_true",
        help="mark sections the MT6639 dlmode filter would download "
        "(dlmodecrctype byte0 == 0x01)",
    )
    args = ap.parse_args()

    data = args.image.read_bytes()
    if len(data) < HEADER_SIZE + GD_SIZE:
        print(
            f"{args.image.name}: too small for header+global descriptor",
            file=sys.stderr,
        )
        return 1

    # The struct is 28 bytes packed; HEADER_SIZE (32) leaves 4 reserved
    # bytes before the global descriptor at offset 32.
    datetime_s, platform, hwver, swver, magicnum = struct.unpack(
        HEADER_FMT, data[: struct.calcsize(HEADER_FMT)]
    )
    patch_ver, sub_sys, feature_opt, section_num, _gd_rsv = struct.unpack(
        GD_FMT, data[HEADER_SIZE : HEADER_SIZE + GD_SIZE]
    )

    print(f"{args.image.name}: {len(data)} bytes")
    print(
        f"  header: datetime={datetime_s.rstrip(bytes((0, 10))).decode('ascii', 'replace')!r} "
        f"platform={platform.decode('ascii', 'replace')!r} "
        f"hwver={hwver:#06x} swver={swver:#06x} magicnum={magicnum:#010x}"
    )
    print(
        f"  global_desc: patch_ver={patch_ver:#010x} sub_sys={sub_sys:#010x} "
        f"feature_opt={feature_opt:#010x} section_num={section_num}"
    )

    need = HEADER_SIZE + GD_SIZE + SEC_MAP_SIZE * section_num
    if len(data) < need:
        print(f"  truncated: need {need} bytes for the section map", file=sys.stderr)
        return 1

    if args.dump:
        args.dump.mkdir(parents=True, exist_ok=True)

    for i in range(section_num):
        pos = HEADER_SIZE + GD_SIZE + SEC_MAP_SIZE * i
        sectype, secoffset, secsize = struct.unpack(
            SECMAP_COMMON_FMT, data[pos : pos + 12]
        )
        (
            dl_addr,
            dl_size,
            seckey_idx,
            align_len,
            sectype2,
            dlmodecrc,
            crc,
            _sec_rsv,
        ) = struct.unpack(SECMAP_SPEC_FMT, data[pos + 12 : pos + SEC_MAP_SIZE])

        dlmode_byte0 = dlmodecrc & 0xFF
        bt_download = dl_size > 0 and dlmode_byte0 == 0x01
        marker = ""
        if args.bt_only:
            marker = "  [MT6639: DOWNLOAD]" if bt_download else "  [MT6639: skip]"

        print(
            f"  section {i}: sectype={sectype:#010x} offset={secoffset:#x} size={secsize:#x} "
            f"| dlAddr={dl_addr:#010x} dlsize={dl_size:#x} keyidx={seckey_idx:#x} "
            f"align={align_len:#x} sectype2={sectype2:#010x} "
            f"dlmodecrctype={dlmodecrc:#010x} crc={crc:#010x}{marker}"
        )

        if secsize and (secoffset > len(data) or secsize > len(data) - secoffset):
            print(
                f"    warning: section payload [{secoffset:#x},{secoffset + secsize:#x}) exceeds file",
                file=sys.stderr,
            )
        elif args.dump and secsize:
            out = args.dump / f"section{i}_{dl_addr:08x}.bin"
            out.write_bytes(data[secoffset : secoffset + secsize])

    return 0


if __name__ == "__main__":
    sys.exit(main())
