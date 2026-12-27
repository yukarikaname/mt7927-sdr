#!/usr/bin/env python3
"""Analyze a raw MT6639 ICAP capture-window dump (hex-word text file).

Layout (docs + the local w1700k reference research/w1700k-ref/iq_format.h
+ tools/mt6639_iq.py):
  window = 16 KiB = 4096 words; beat b (0..1023, 16 B each):
    low  words (w0,w1) = path0 samples t,t+1 at word (b>>9)*2048+(b&511)*2
    high words (w2,w3) = path1 samples      at low + 1024
  sample word: I=[29:16], Q=[13:0], signed 14-bit, not sign-extended.

A 4-KiB capture (CR2=0, CR3=0x3ff) writes beats 0-255 ONLY (CR9 ends
0x3fc): live data = words 0..511 (512 consecutive path-0 samples).
Words 512..1023 are stale boot-time window contents (stable within a
session); words 1024..1535 are the path-1 half (single-chain zeros +
the status block at 1024..1071). This tool reports the live half by
default (--region 0 limits to words 0..511; other regions read the
stale/secondary areas for forensics).

Usage: analyze_iq_win.py WIN.txt [--region 0] [--fft]
"""

from __future__ import annotations

import argparse
from collections import Counter
from pathlib import Path

import numpy as np


def load_words(path: Path) -> list[int]:
    return [int(x, 16) for x in path.read_text().split()]


def decode_region(words: list[int], region: int) -> np.ndarray:
    """region 0 = beats 0-255 low (the live 4 KiB-capture half, words
    0..511); 1 = high (path1); 2/3 = beats 512-1023 low/high (stale).
    Returns complex128 samples."""
    if region == 0:
        base, n_beats = 0, min(256, len(words) // 2)
    else:
        base = (region % 2) * 1024 + (region // 2) * 2048
        n_beats = 512
    n = n_beats * 2  # w0,w1 per beat
    out = np.zeros(n, dtype=np.complex128)
    for b in range(n_beats):
        for k in range(2):  # two samples per beat word pair
            wo = base + b * 2 + k
            if wo >= len(words):
                break
            w = words[wo]
            i = (w >> 16) & 0x3FFF
            q = w & 0x3FFF
            if i >= 0x2000:
                i -= 0x4000
            if q >= 0x2000:
                q -= 0x4000
            out[b * 2 + k] = complex(i, q)
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("win", type=Path)
    ap.add_argument("--region", type=int, default=0, choices=(0, 1, 2, 3))
    ap.add_argument("--fft", action="store_true", help="print spectrum peaks")
    a = ap.parse_args()

    words = load_words(a.win)
    print(f"window: {len(words)} words")
    if len(words) < 4096:
        print(f"  (short dump — {len(words)} words)")
    s = decode_region(words[:4096], a.region)
    nz = int(np.count_nonzero(s.real) + np.count_nonzero(s.imag))
    uniq = len(set(words[:2048]))
    top = Counter(words[:2048]).most_common(3)
    print(
        f"region {a.region}: {len(s)} samples, nonzero fields={nz}, "
        f"unique words(2k)={uniq}, top={[(hex(v), n) for v, n in top]}"
    )
    mag = np.abs(s)
    print(
        f"  |s|: mean={mag.mean():.1f} std={mag.std():.1f} "
        f"min={mag.min():.1f} max={mag.max():.1f}"
    )
    print(
        f"  I: mean={s.real.mean():.1f} std={s.real.std():.1f}  "
        f"Q: mean={s.imag.mean():.1f} std={s.imag.std():.1f}"
    )
    const = mag.std() < 1.0 and mag.mean() > 0
    print(
        f"  verdict: {'CONSTANT/placeholder (dead datapath)' if const else 'VARYING (candidate real RF)'}"
    )
    if a.fft and len(s) >= 256:
        n = 1 << (len(s).bit_length() - 1)
        spec = np.abs(np.fft.fftshift(np.fft.fft(s[:n] * np.hanning(min(n, len(s))))))
        freqs = np.fft.fftshift(np.fft.fftfreq(n)) * 40e6
        idx = np.argsort(spec)[::-1][:12]
        print(f"  spectrum (40 MHz ref, {n} pts) top peaks:")
        for i in idx:
            if spec[i] > spec.max() * 0.05:
                print(f"    {freqs[i] / 1e6:+7.3f} MHz  mag={spec[i] / spec.max():.3f}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
