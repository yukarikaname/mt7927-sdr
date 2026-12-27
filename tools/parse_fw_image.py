#!/usr/bin/env python3
"""Parse a MediaTek connac2-style WiFi firmware image (WIFI_RAM_CODE*).

Original implementation for mt7927-sdr. The image layout is the one the
open mt76 driver parses (struct mt76_connac2_fw_trailer / mt76_connac2_fw_region
in drivers/net/wireless/mediatek/mt76/mt76_connac_mcu.h, BSD-3-Clause-Clear):

    [region payload 0][payload 1]...[payload N-1]
    [region entry 0]...[region entry N-1]      (32 bytes each, oldest first)
    [trailer]                                   (36 bytes, last bytes of image)

Region entries sit immediately before the trailer; entry i is at
``trailer_start - (N - i) * 32``. Payloads are referenced by running offset,
not by stored offsets.

Usage: parse_fw_image.py IMAGE.bin [--dump DIR]
"""

import argparse
import struct
import sys
from pathlib import Path

# chip_id, eco_code, n_region, format_ver, format_flag (5 x u8), rsv[2],
# fw_ver[10], build_date[15], crc (u32) — packed, 36 bytes.
# Note: count-before-format ("10s") — Python 3.15 removed the "s10" spelling.
TRAILER_FMT = "<" + "B" * 7 + "10s15sI"
TRAILER_SIZE = struct.calcsize(TRAILER_FMT)
assert TRAILER_SIZE == 36, TRAILER_SIZE
# decomp_crc, decomp_len, decomp_blk_sz, rsv[4], addr, len,
# feature_set, type, rsv1[14] — packed, 40 bytes.
REGION_FMT = "<III4sII2s14s"
REGION_SIZE = struct.calcsize(REGION_FMT)


def pda_checksum(data: bytes) -> int:
    """PDA download checksum over 32-bit LE words (LFSR polynomial 0x10921111).

    Every region payload of every vendor RAM image examined checksums to 0
    with its last word as the compensating word (docs/firmware-format.md).
    Same recurrence as mt7922-sdr firmware/build_fw.py's checksum().
    """
    state = 0
    for (word,) in struct.iter_unpack("<I", data):
        parity = bin(state & 0x10921111).count("1") & 1
        state = (state >> 1) ^ (parity << 31) ^ word
    return state


def parse_trailer(data: bytes) -> dict:
    tail = data[-TRAILER_SIZE:]
    (
        chip_id,
        eco_code,
        n_region,
        format_ver,
        format_flag,
        _rsv0,
        _rsv1,
        fw_ver,
        build_date,
        crc,
    ) = struct.unpack(TRAILER_FMT, tail)
    return {
        "chip_id": chip_id,
        "eco_code": eco_code,
        "n_region": n_region,
        "format_ver": format_ver,
        "format_flag": format_flag,
        "fw_ver": fw_ver.rstrip(b"\0").decode("ascii", "replace"),
        "build_date": build_date.rstrip(b"\0").decode("ascii", "replace"),
        "crc": crc,
        "trailer_start": len(data) - TRAILER_SIZE,
    }


def parse_region(entry: bytes) -> dict:
    (
        decomp_crc,
        decomp_len,
        decomp_blk_sz,
        _rsv,
        addr,
        length,
        feat_type,
        _rsv1,
    ) = struct.unpack(REGION_FMT, entry)
    assert len(entry) == REGION_SIZE
    return {
        "decomp_crc": decomp_crc,
        "decomp_len": decomp_len,
        "decomp_blk_sz": decomp_blk_sz,
        "addr": addr,
        "len": length,
        "feature_set": feat_type[0],
        "type": feat_type[1],
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("image", type=Path)
    ap.add_argument("--dump", type=Path, help="optional directory for region payloads")
    args = ap.parse_args()

    data = args.image.read_bytes()
    trailer = parse_trailer(data)
    n = trailer["n_region"]
    print(f"{args.image.name}: {len(data)} bytes")
    print(
        "trailer: chip_id={chip_id:#04x} eco={eco_code:#04x} n_region={n_region} "
        "format_ver={format_ver:#04x} format_flag={format_flag:#04x}".format(**trailer)
    )
    print(
        f"  fw_ver={trailer['fw_ver']!r} build_date={trailer['build_date']!r} "
        f"crc={trailer['crc']:#010x}"
    )

    offset = 0
    if args.dump:
        args.dump.mkdir(parents=True, exist_ok=True)
    for i in range(n):
        entry_pos = trailer["trailer_start"] - (n - i) * REGION_SIZE
        region = parse_region(data[entry_pos : entry_pos + REGION_SIZE])
        payload = data[offset : offset + region["len"]]
        if len(payload) != region["len"]:
            print(f"  region {i}: TRUNCATED payload ({len(payload)} < {region['len']})")
        enc = "ENCRYPT" if region["feature_set"] & 0x01 else "plain  "
        nodl = " NON_DL" if region["feature_set"] & 0x40 else ""
        override = " OVERRIDE" if region["feature_set"] & 0x20 else ""
        if len(payload) == region["len"] and len(payload) % 4 == 0:
            pda = (
                "pda=0"
                if pda_checksum(payload) == 0
                else f"pda={pda_checksum(payload):#010x}"
            )
        else:
            pda = "pda=n/a"
        print(
            f"  region {i}: addr={region['addr']:#010x} len={region['len']:#08x} "
            f"file_off={offset:#08x} feature_set={region['feature_set']:#04x} "
            f"type={region['type']:#04x} {enc}{nodl}{override} {pda} "
            f"decomp_len={region['decomp_len']:#x} blk={region['decomp_blk_sz']:#x}"
        )
        if args.dump and payload:
            out = args.dump / f"region{i}_{region['addr']:08x}.bin"
            out.write_bytes(payload)
        offset += region["len"]

    leftover = len(data) - TRAILER_SIZE - n * REGION_SIZE - offset
    if leftover:
        print(f"  warning: {leftover} bytes unaccounted between payloads and table")
    return 0


if __name__ == "__main__":
    sys.exit(main())
