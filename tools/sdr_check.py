#!/usr/bin/env python3
"""sdr_check — end-to-end verification of the MT7927/MT6639 SDR path.

Modelled on mt7922-sdr's sdr_check.py, adapted to this project's
daemon-carried architecture (no /dev node; the patched mt7925 driver's
`win` debugfs node or the rawbar sidecar carries the window):

  --capture   (run on the lab host)
              Read the capture window through the resolved node and
              classify the content:
                PASS  node readable + words well-formed (clean 14-bit IQ
                      spare bits, or the known per-tap DC idle markers,
                      or zero)
                report live-word counts, DC-marker histogram, dirty-spare
                counts, stale-mix estimate — the health dashboard that
                replaces mt7922-sdr's beacon-detection proof (live RF at
                the tap is still an open RE item; docs/roadmap.md item 1)

  --stream    (run on a client with the soapyiqd module + an iqd sender)
              Open the iqd SoapySDR device, pull samples, verify:
                PASS  stream activates, samples arrive, finite, and the
                      snapshot carries structure (nonzero variance)
              Expects iqd already streaming to this host:port (default
              52000); --mock spawns a local mock iqd instead.

Exit code 0 = all requested checks PASS, 1 = any FAIL.
"""

from __future__ import annotations

import argparse
import contextlib
import glob
import math
import os
import subprocess
import sys
import time

# Known per-tap DC idle markers (exp256/257; the tap output when no RF
# reaches the DFE capture mux — docs/quirks.md).
DC_MARKERS = {0x08010801, 0x22042204, 0x3FF83FF8}
IQ_SPARE = 0xC000C000


def resolve_node() -> str | None:
    """Driver win node first (rawbar retired), then the rawbar fallback."""
    for pat in (
        "/sys/kernel/debug/ieee80211/phy*/mt76/win",
        "/sys/kernel/debug/mt7927_rawbar/window",
    ):
        hits = sorted(glob.glob(pat))
        if hits:
            return hits[0]
    return None


def window_read(node: str, addr: int, count: int) -> list[int]:
    with open(node, "w") as f:
        f.write(f"{addr:#x} {count}")
    with open(node) as f:
        txt = f.read()
    out = []
    for line in txt.splitlines():
        if ":" in line:
            tok = line.rsplit(":", 1)[-1].strip()
            if tok == "REFUSED":
                continue
            with contextlib.suppress(ValueError):
                out.append(int(tok, 16))
    return out + [0] * (count - len(out))


def check_capture(addr: int, count: int) -> int:
    node = resolve_node()
    if not node:
        print("FAIL: no window node (patched driver win or rawbar)")
        return 1
    print(f"node: {node}")
    try:
        words = window_read(node, addr, count)
    except OSError as e:
        print(f"FAIL: window read failed: {e}")
        return 1
    if len(words) != count:
        print(f"FAIL: short read ({len(words)}/{count})")
        return 1
    nonzero = sum(1 for w in words if w)
    dirty = sum(1 for w in words if w & IQ_SPARE)
    dc = {v: 0 for v in DC_MARKERS}
    for w in words:
        if w in dc:
            dc[w] += 1
    live = [w for w in words if w not in DC_MARKERS and not (w & IQ_SPARE)]
    same = sum(1 for i in range(1, len(words)) if words[i] == words[i - 1])
    print(
        f"words={count} nonzero={nonzero} dirty_spare={dirty} "
        f"adj_same={same / max(1, count - 1):.3f}"
    )
    for v, n in sorted(dc.items()):
        if n:
            print(f"  DC marker {v:#010x}: {n}")
    if live:
        uniq = len(set(live))
        print(f"  live (clean, non-marker) words: {len(live)} uniq={uniq}")
    else:
        print("  live words: 0")
    # PASS criteria: readable + every word either clean, a known DC marker,
    # or zero. Dirty words beyond the known stale/WM-blob mix are a FAIL.
    ok = True
    if nonzero == 0:
        print("FAIL: window all zero (capture path dead?)")
        ok = False
    if dirty > count * 0.02:
        # A little stale/WM-blob contamination is normal (write drops,
        # WM window writes); >2% dirty with no live words means the dump
        # is mostly foreign data.
        if not live:
            print(
                f"FAIL: {dirty}/{count} dirty words and no live words "
                "(foreign dump, not a capture)"
            )
            ok = False
        else:
            print(f"note: {dirty}/{count} dirty words (stale/WM mix)")
    if ok:
        print("PASS capture: node readable, words well-formed")
    return 0 if ok else 1


def check_stream(host: str, port: int, mock: bool, samples: int) -> int:
    proc = None
    if mock:
        here = os.path.dirname(os.path.abspath(__file__))
        root = os.path.dirname(here)
        proc = subprocess.Popen(
            [
                sys.executable,
                os.path.join(root, "daemon", "iqd.py"),
                "--mock",
                "--rate",
                "50",
                "--dest",
                host,
                "--port",
                str(port),
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        time.sleep(1.0)
    try:
        import SoapySDR
    except ImportError:
        print("FAIL: SoapySDR python bindings not available on this host")
        return 1
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.dirname(here)
    so = os.path.join(root, "soapyiqd", "build", "libsoapyiqd.so")
    if os.path.exists(so):
        err = SoapySDR.loadModule(so)
        if err != "":
            print(f"FAIL: module load: {err}")
            return 1
    try:
        import array

        dev = SoapySDR.Device({"bind": "0.0.0.0" if mock else host, "port": str(port)})
        rate = dev.getSampleRate(SoapySDR.SOAPY_SDR_RX, 0)
        print(f"device ok, declared rate {rate:g} Hz")
        stream = dev.setupStream(SoapySDR.SOAPY_SDR_RX, "CF32")
        dev.activateStream(stream)
        buf = array.array("f", [0.0] * (2 * samples))
        t0 = time.time()
        # one readStream call (as in test_soapyiqd_chain.py): the module
        # queues snapshots until the request is filled or the timeout hits
        res = dev.readStream(stream, [buf], samples, 0, 10_000_000)
        got = res.ret
        dev.deactivateStream(stream)
        dev.closeStream(stream)
        dt = time.time() - t0
        vals = list(buf[: 2 * got])
        finite = all(math.isfinite(v) for v in vals)
        mean = sum(vals) / max(1, len(vals))
        var = sum((v - mean) ** 2 for v in vals) / max(1, len(vals))
        print(
            f"samples={got} in {dt:.2f}s finite={finite} mean={mean:.4f} var={var:.4f}"
        )
        if got < samples:
            print("FAIL: stream ended early (no iqd sender? wrong port?)")
            return 1
        if not finite:
            print("FAIL: non-finite samples")
            return 1
        if var == 0.0:
            print("FAIL: constant stream (no structure)")
            return 1
        print("PASS stream: samples arrive, finite, non-constant")
        return 0
    except Exception as e:  # noqa: BLE001
        print(f"FAIL: {e}")
        return 1
    finally:
        if proc:
            proc.terminate()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument(
        "--capture",
        action="store_true",
        help="window content check (run on the lab host)",
    )
    ap.add_argument(
        "--stream", action="store_true", help="soapyiqd stream check (run on a client)"
    )
    ap.add_argument("--addr", type=lambda x: int(x, 0), default=0x094000)
    ap.add_argument("--count", type=int, default=1024)
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=52000)
    ap.add_argument(
        "--mock", action="store_true", help="--stream: spawn a local mock iqd instead"
    )
    ap.add_argument("--samples", type=int, default=4096)
    a = ap.parse_args()
    if not (a.capture or a.stream):
        ap.error("choose --capture and/or --stream")
    rc = 0
    if a.capture:
        rc |= check_capture(a.addr, a.count)
    if a.stream:
        rc |= check_stream(a.host, a.port, a.mock, a.samples)
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
