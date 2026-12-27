#!/usr/bin/env python3
"""MT6639 / MT7927 ICAP IQ sample format + capture-window decoder.

The MT6639 ICAP block is byte-for-byte the MT7996 ICAP block (same IP;
confirmed on hardware in exp199), so the sample/beat/window format is the
MT7996 one documented in the local w1700k reference
research/w1700k-ref/iq_format.h:

  Sample word (32-bit, little-endian in memory):
      I in [29:16], Q in [13:0], each a SIGNED 14-bit two's-complement value
      that is NOT sign-extended; the spare bits [31:30] and [15:14] are 0 in
      captured data. Memory layout: u16 at +0 = Q, u16 at +2 = I.
      Frequency convention: baseband I + jQ at +f is RF LO + f (no inversion).

  Beat (128-bit = 4 words w0..w3): low half = w0,w1; high half = w2,w3.
      2-sample datapath (bands 0/1), no packer (ICAP0 default):
          w0, w1 = path 0 sample t, t+1
          w2, w3 = path 1 sample t, t+1
      (path 0/1 are the first/second ACTIVE RX stream; with a single-chain
       RX mask path 1 is all zero.)

  Capture window (16 KiB = 0x4000, 1024 beats, 8 banks x 2 KiB, page/lane
  interleaved). For beat b (0..1023):
          low  64 bits (w0,w1) at  win + (b >> 9) * 0x2000 + (b & 511) * 8
          high 64 bits (w2,w3) at  low + 0x1000
      i.e. the 16 KiB window is:
          0x0000..0x0fff  beats   0..511  low halves
          0x1000..0x1fff  beats   0..511  high halves
          0x2000..0x2fff  beats 512..1023 low halves
          0x3000..0x3fff  beats 512..1023 high halves
      On the MT6639 the window lives at MCU 0x00414000 = host BAR0 0x094000
      (region4 mapper 0xe00d7fca); the layout above is chip-independent.

One full window = 2 streams x 2048 samples, or 1 x 4096 (with a packer).

The pump's 4 KiB capture (CR2=0, CR3=0x3ff) writes beats 0..255 ONLY
(CR9 ends 0x3fc): the live data is words 0..511 = 512 consecutive
path-0 samples at 2 samples/beat. Words 512..1023 of that dump are
stale boot-time window contents, NOT samples (exp254); words 1024+
are the path-1 half (single-chain zeros + status block). decode_live()
handles a 4 KiB live-half dump.

Usage:
    mt6639_iq.py selftest                 # encode/decode round-trip check
    mt6639_iq.py info WIN.bin             # sanity-check a raw window dump
    mt6639_iq.py decode WIN.bin [-o OUT] [--path 0|1|both] [--sigmf] [--fmt c16|float]

`WIN.bin` is a raw 16 KiB (0x4000-byte) capture-window dump (e.g. read from
BAR0 0x094000 via the rawbar `window` node, or a saved binary).
"""

from __future__ import annotations

import argparse
import json
import struct
import sys

# --- format constants (MT7996 == MT6639 ICAP) ---
WIN_SIZE = 0x4000  # 16 KiB
WIN_BEATS = 1024
WIN_HALF_OFS = 0x1000  # high 64 bits of a beat sit +0x1000 from the low half
SAMPLES_PER_PATH = WIN_BEATS * 2  # 2048 (2-sample datapath, no packer)

# 4 KiB pump capture (CR2=0, CR3=0x3ff): beats 0..255; the valid sample
# region inside the 4 KiB dump is words 0..511 (2048 bytes).
LIVE_BEATS = 256
LIVE_SAMPLES = LIVE_BEATS * 2  # 512 consecutive path-0 samples
LIVE_VALID_BYTES = LIVE_SAMPLES * 4  # 2048

IQ_I_MASK = 0x3FFF << 16
IQ_Q_MASK = 0x3FFF
IQ_SPARE = 0xC000C000  # bits that must be 0 in valid captured data


def sext14(v: int) -> int:
    """Sign-extend a 14-bit two's-complement value to a Python int."""
    v &= 0x3FFF
    return (v ^ 0x2000) - 0x2000


def iq_pack(i: int, q: int) -> int:
    """Pack signed I,Q (each in [-8192, 8191]) into a 32-bit sample word."""
    i &= 0x3FFF
    q &= 0x3FFF
    return ((i << 16) & IQ_I_MASK) | (q & IQ_Q_MASK)


def iq_unpack(w: int) -> tuple[int, int]:
    """Unpack a 32-bit sample word into signed (I, Q)."""
    return sext14((w >> 16) & 0x3FFF), sext14(w & 0x3FFF)


def word_is_clean(w: int) -> bool:
    """True if the spare bits [31:30]/[15:14] are zero (valid captured data)."""
    return (w & IQ_SPARE) == 0


def beat_offsets(b: int) -> tuple[int, int]:
    """(low_offset, high_offset) of beat b within the 16 KiB window."""
    if not 0 <= b < WIN_BEATS:
        raise ValueError(f"beat {b} out of range 0..{WIN_BEATS - 1}")
    lo = (b >> 9) * 0x2000 + (b & 511) * 8
    return lo, lo + WIN_HALF_OFS


def _read_words(data: bytes, off: int) -> tuple[int, int, int, int]:
    w0, w1 = struct.unpack_from("<II", data, off)
    w2, w3 = struct.unpack_from("<II", data, off + WIN_HALF_OFS)
    return w0, w1, w2, w3


def encode_window(path0: list[int], path1: list[int]) -> bytes:
    """Encode per-path sample-word lists (2048 each) into a 16 KiB window.

    Inverse of decode_window(). Used by the self-test and by synthetic-capture
    tooling. path0[k]/path1[k] are 32-bit sample words (see iq_pack).
    """
    if len(path0) != SAMPLES_PER_PATH or len(path1) != SAMPLES_PER_PATH:
        raise ValueError(
            f"expected {SAMPLES_PER_PATH} samples/path, got {len(path0)}/{len(path1)}"
        )
    win = bytearray(WIN_SIZE)
    for b in range(WIN_BEATS):
        lo, hi = beat_offsets(b)
        # beat b carries path samples 2b, 2b+1 (low half) for path0, and the
        # same indices for path1 (high half).
        struct.pack_into("<II", win, lo, path0[2 * b], path0[2 * b + 1])
        struct.pack_into("<II", win, hi, path1[2 * b], path1[2 * b + 1])
    return bytes(win)


def decode_window_words(data: bytes) -> tuple[list[int], list[int]]:
    """Decode a 16 KiB window dump into (path0_words, path1_words).

    Returns two lists of SAMPLES_PER_PATH 32-bit sample words (no packer,
    2-sample datapath). Raises ValueError if `data` is too short.
    """
    if len(data) < WIN_SIZE:
        raise ValueError(f"window dump too short: {len(data)} < {WIN_SIZE}")
    path0 = [0] * SAMPLES_PER_PATH
    path1 = [0] * SAMPLES_PER_PATH
    for b in range(WIN_BEATS):
        lo, _hi = beat_offsets(b)
        w0, w1, w2, w3 = _read_words(data, lo)
        path0[2 * b] = w0
        path0[2 * b + 1] = w1
        path1[2 * b] = w2
        path1[2 * b + 1] = w3
    return path0, path1


def decode_live(data: bytes) -> list[int]:
    """Decode a 4 KiB capture dump into its 512 live path-0 sample words
    (words 0..511; 2 per beat, beats 0..255, in time order). Words 512+
    of the dump are stale window contents and are ignored. Raises
    ValueError if `data` is too short."""
    if len(data) < LIVE_VALID_BYTES:
        raise ValueError(f"live dump too short: {len(data)} < {LIVE_VALID_BYTES}")
    return list(struct.unpack_from(f"<{LIVE_SAMPLES}I", data, 0))


def words_to_iq(words: list[int]) -> list[tuple[int, int]]:
    """Unpack sample words into signed (I, Q) tuples."""
    return [iq_unpack(w) for w in words]


def decode_window_iq(
    data: bytes, path: str = "both"
) -> tuple[list[tuple[int, int]], list[tuple[int, int]]]:
    """Decode a window dump into (path0_iq, path1_iq) signed (I,Q) lists.

    `path`: "0", "1", or "both". The unused path is returned empty.
    """
    p0w, p1w = decode_window_words(data)
    p0 = words_to_iq(p0w) if path in ("0", "both") else []
    p1 = words_to_iq(p1w) if path in ("1", "both") else []
    return p0, p1


def window_stats(data: bytes) -> dict:
    """Sanity-check a window dump: spare-bit cleanliness + non-zero extent."""
    if len(data) < WIN_SIZE:
        raise ValueError(f"window dump too short: {len(data)} < {WIN_SIZE}")
    p0w, p1w = decode_window_words(data)
    allw = p0w + p1w
    dirty = sum(0 if word_is_clean(w) else 1 for w in allw)
    nonzero = sum(1 for w in allw if w != 0)
    return {
        "total_words": len(allw),
        "nonzero_words": nonzero,
        "spare_bits_dirty": dirty,
        "path0_nonzero": sum(1 for w in p0w if w != 0),
        "path1_nonzero": sum(1 for w in p1w if w != 0),
    }


# --- output writers ---


def write_c16(pairs: list[tuple[int, int]], fh) -> None:
    """Interleaved complex int16 (I,Q,I,Q,...), the SigMF/SDR++ default."""
    buf = bytearray()
    for i, q in pairs:
        buf += struct.pack("<hh", i, q)
    fh.write(buf)


def write_float32(pairs: list[tuple[int, int]], fh) -> None:
    """Interleaved complex float32 (I,Q) normalized to [-1, 1)."""
    buf = bytearray()
    for i, q in pairs:
        buf += struct.pack("<ff", i / 8192.0, q / 8192.0)
    fh.write(buf)


def write_sigmf(
    prefix: str,
    pairs: list[tuple[int, int]],
    sample_rate: int,
    center_freq: int,
    path_label: str,
) -> None:
    """Minimal SigMF recording: <prefix>.sigmf-meta (json) + <prefix>.sigmf-data."""
    n = len(pairs)
    meta = {
        "global": {
            "core:datatype": "ci16",
            "core:sample_rate": sample_rate,
            "core:version": "1.0.0",
            "core:author": "mt7927-sdr",
            "core:hw": "MediaTek MT7927/MT6639 ICAP",
            "core:description": f"MT6639 ICAP capture window, {path_label}",
        },
        "captures": [
            {
                "core:sample_count": n,
                "core:frequency": center_freq,
                "core:datetime": "1970-01-01T00:00:00Z",
            }
        ],
    }
    with open(prefix + ".sigmf-meta", "w") as f:
        json.dump(meta, f, indent=2)
    with open(prefix + ".sigmf-data", "wb") as f:
        write_c16(pairs, f)


# --- self-test ---


def selftest() -> int:
    """Round-trip: build known IQ, encode to a window, decode, verify."""
    import math

    # A deterministic, non-trivial pattern: I = ramp, Q = sine, both paths.
    p0: list[int] = []
    p1: list[int] = []
    for k in range(SAMPLES_PER_PATH):
        i0 = int(4000 * math.sin(2 * math.pi * k / 64.0))
        q0 = ((k * 7) % 16000) - 8000
        i1 = ((k * 13) % 16000) - 8000
        q1 = int(-4000 * math.cos(2 * math.pi * k / 32.0))
        # clamp to 14-bit signed range
        i0 = max(-8192, min(8191, i0))
        q0 = max(-8192, min(8191, q0))
        i1 = max(-8192, min(8191, i1))
        q1 = max(-8192, min(8191, q1))
        p0.append(iq_pack(i0, q0))
        p1.append(iq_pack(i1, q1))

    win = encode_window(p0, p1)
    assert len(win) == WIN_SIZE, len(win)

    d0w, d1w = decode_window_words(win)
    assert d0w == p0, "path0 round-trip mismatch"
    assert d1w == p1, "path1 round-trip mismatch"

    # IQ-level round-trip
    d0, d1 = decode_window_iq(win, "both")
    for k in range(SAMPLES_PER_PATH):
        assert d0[k] == iq_unpack(p0[k]), f"p0[{k}] {d0[k]} != {iq_unpack(p0[k])}"
        assert d1[k] == iq_unpack(p1[k]), f"p1[{k}]"

    # beat-offset mapping spot checks
    assert beat_offsets(0) == (0x0000, 0x1000)
    assert beat_offsets(511) == (0x0FF8, 0x1FF8)
    assert beat_offsets(512) == (0x2000, 0x3000)
    assert beat_offsets(1023) == (0x2FF8, 0x3FF8)

    # cleanliness: our synthetic words have spare bits clear
    assert all(word_is_clean(w) for w in p0 + p1)

    # stats on the synthetic window
    st = window_stats(win)
    assert st["spare_bits_dirty"] == 0, st
    assert st["path0_nonzero"] > 0 and st["path1_nonzero"] > 0, st

    print("selftest OK:")
    print(f"  window round-trip: {SAMPLES_PER_PATH} samples/path, both paths exact")
    print(
        "  beat offsets: b0=(0x0000,0x1000) b511=(0x0ff8,0x1ff8) "
        "b512=(0x2000,0x3000) b1023=(0x2ff8,0x3ff8)"
    )
    print(f"  stats: {st}")
    return 0


# --- CLI ---


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)

    sub.add_parser("selftest", help="encode/decode round-trip check")

    sp = sub.add_parser("info", help="sanity-check a raw window dump")
    sp.add_argument("win", help="raw 16 KiB window dump")

    dp = sub.add_parser("decode", help="decode a window dump to IQ")
    dp.add_argument("win", help="raw 16 KiB window dump")
    dp.add_argument("-o", "--out", default=None, help="output IQ file")
    dp.add_argument("--path", choices=("0", "1", "both"), default="both")
    dp.add_argument("--sigmf", action="store_true", help="write SigMF pair")
    dp.add_argument(
        "--fmt",
        choices=("c16", "float"),
        default="c16",
        help="output format for --out (default c16 = complex int16)",
    )
    dp.add_argument(
        "--rate",
        type=int,
        default=40_000_000,
        help="sample rate for SigMF (default 40 MHz, BW20 2x40)",
    )
    dp.add_argument("--freq", type=int, default=0, help="center freq for SigMF")

    args = ap.parse_args(argv)

    if args.cmd == "selftest":
        return selftest()

    with open(args.win, "rb") as f:
        data = f.read()

    if args.cmd == "info":
        st = window_stats(data)
        print(json.dumps(st, indent=2))
        dirty = st["spare_bits_dirty"]
        if dirty:
            print(
                f"WARNING: {dirty} words have non-zero spare bits — this may "
                f"not be raw ICAP IQ (power-on SYSRAM garbage, or a wrong "
                f"layout/packer).",
                file=sys.stderr,
            )
        return 0

    # decode
    p0, p1 = decode_window_iq(data, args.path)
    if args.sigmf:
        if not args.out:
            ap.error("--sigmf requires -o/--out <prefix>")
        for label, pairs in (("path0", p0), ("path1", p1)):
            if pairs:
                write_sigmf(f"{args.out}.{label}", pairs, args.rate, args.freq, label)
        print(
            f"wrote SigMF for {[lbl for lbl, p in (('path0', p0), ('path1', p1)) if p]}"
        )
        return 0

    pairs = (p0 + p1) if args.path == "both" else (p0 or p1)
    if args.out:
        with open(args.out, "wb") as f:
            (write_c16 if args.fmt == "c16" else write_float32)(pairs, f)
        print(f"wrote {len(pairs)} samples ({args.fmt}) to {args.out}")
    else:
        # stdout: hex dump of the first 16 (I,Q) pairs + summary
        print(f"{len(pairs)} samples; first 16 (I,Q):")
        for i, q in pairs[:16]:
            print(f"  {i:6d} {q:6d}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
