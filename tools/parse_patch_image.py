#!/usr/bin/env python3
"""Parse a MediaTek connac2-style patch image (WIFI_*_PATCH_*_hdr.bin).

Original implementation for mt7927-sdr. Layout is the one the open mt76
driver parses (struct mt76_connac2_patch_hdr / mt76_connac2_patch_sec in
drivers/net/wireless/mediatek/mt76/mt76_connac_mcu.h, BSD-3-Clause-Clear):

    [patch_hdr 96 bytes]
    [sec 0 64 bytes][sec 1 64 bytes]...[sec N-1]
    [section payloads at the offsets recorded in each sec]

Unlike the RAM-code image, the patch header fields are **big-endian**
(the driver reads them with be32_to_cpu).

Usage: parse_patch_image.py PATCH.bin [--dump DIR]
"""

import argparse
import struct
import sys
from pathlib import Path

# char build_date[16]; char platform[4]; be32 hw_sw_ver; be32 patch_ver;
# be16 checksum; u16 rsv — 32 bytes, then desc{ be32 patch_ver, subsys,
# feature, n_region, crc; u32 rsv[11] } — 64 bytes. Packed total: 96.
HDR_FMT = ">16s4sIIHH"
DESC_FMT = ">5I44s"
HDR_SIZE = struct.calcsize(HDR_FMT) + struct.calcsize(DESC_FMT)

# be32 type; be32 offs; be32 size; union spec[13] / info{ be32 addr, len,
# sec_key_idx, align_len; u32 rsv[9] } — packed, 64 bytes.
SEC_FMT = ">III13I"
SEC_SIZE = struct.calcsize(SEC_FMT)

assert HDR_SIZE == 96, HDR_SIZE
assert SEC_SIZE == 64, SEC_SIZE


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("image", type=Path)
    ap.add_argument("--dump", type=Path, help="optional directory for section payloads")
    args = ap.parse_args()

    data = args.image.read_bytes()
    if len(data) < HDR_SIZE:
        print(f"{args.image.name}: too small for a patch header", file=sys.stderr)
        return 1

    (
        build_date,
        platform,
        hw_sw_ver,
        patch_ver,
        checksum,
        rsv,
    ) = struct.unpack(HDR_FMT, data[: struct.calcsize(HDR_FMT)])
    desc_patch_ver, subsys, feature, n_region, crc, _desc_rsv = struct.unpack(
        DESC_FMT,
        data[struct.calcsize(HDR_FMT) : HDR_SIZE],
    )

    print(f"{args.image.name}: {len(data)} bytes")
    print(
        f"  build_date={build_date.rstrip(bytes((0, 10))).decode('ascii', 'replace')!r} "
        f"platform={platform.decode('ascii', 'replace')!r}"
    )
    print(
        f"  hw_sw_ver={hw_sw_ver:#010x} patch_ver={patch_ver:#010x} "
        f"checksum={checksum:#06x} rsv={rsv:#06x}"
    )
    print(
        f"  desc: patch_ver={desc_patch_ver:#010x} subsys={subsys:#010x} "
        f"feature={feature:#010x} n_region={n_region} crc={crc:#010x}"
    )

    if args.dump:
        args.dump.mkdir(parents=True, exist_ok=True)

    expected = HDR_SIZE + n_region * SEC_SIZE
    if len(data) < expected:
        print(
            f"  warning: file smaller than header + {n_region} sections",
            file=sys.stderr,
        )

    for i in range(n_region):
        pos = HDR_SIZE + i * SEC_SIZE
        if pos + SEC_SIZE > len(data):
            print(f"  section {i}: TRUNCATED", file=sys.stderr)
            break
        stype, offs, size, *spec = struct.unpack(SEC_FMT, data[pos : pos + SEC_SIZE])
        addr, length, sec_key_idx, align_len = spec[0], spec[1], spec[2], spec[3]
        info_type = stype & 0xFFFF
        print(
            f"  section {i}: type={stype:#010x} (info={info_type:#x}) offs={offs:#x} "
            f"size={size:#x} addr={addr:#010x} len={length:#x} "
            f"key_idx={sec_key_idx:#x} align={align_len:#x}"
        )
        if info_type != 0x2:
            print(
                "    note: driver rejects sections whose type != PATCH_SEC_TYPE_INFO (2)"
            )
        end = offs + size
        if end > len(data):
            print(
                f"    warning: payload [{offs:#x},{end:#x}) exceeds file",
                file=sys.stderr,
            )
        elif args.dump:
            out = args.dump / f"section{i}_{addr:08x}.bin"
            out.write_bytes(data[offs:end])

    # Payload coverage: sections may point anywhere; report the span.
    return 0


if __name__ == "__main__":
    sys.exit(main())
