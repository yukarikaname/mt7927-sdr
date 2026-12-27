#!/usr/bin/env python3
"""Live spectrum demo: soapyiqd -> FFT -> ASCII waterfall.

The "SDR works fully" showpiece: consumes the MT7927/MT6639 IQ stream
(iqd daemon on the lab machine -> UDP -> soapyiqd SoapySDR module) and
prints a live ASCII spectrum.

Usage (Mac, module installed in the brew modules dir):
    python3 -m venv --system-site-packages /tmp/sdrvenv
    /tmp/sdrvenv/bin/pip install numpy
    /tmp/sdrvenv/bin/python tools/spectrum_demo.py \
        --port 52000            # iqd on the lab host must target Mac:52000
Dev (mock source, no hardware):
    python3 daemon/iqd.py --mock --rate 100 --dest 127.0.0.1 --port 52000 &
    ... spectrum_demo.py --port 52000

Keys: Ctrl-C to exit.
"""

import argparse
import sys
import time

import numpy as np
import SoapySDR

RAMP = " .:-=+*#%@"


def ascii_spectrum(spec_mag, width=64):
    """Downsample magnitudes to `width` columns, map to the ramp."""
    n = len(spec_mag)
    cols = []
    for c in range(width):
        seg = spec_mag[c * n // width : (c + 1) * n // width]
        cols.append(seg.max() if len(seg) else 0.0)
    mx = max(cols) if cols else 1.0
    if mx <= 0:
        mx = 1.0
    return "".join(
        RAMP[min(len(RAMP) - 1, int(v / mx * (len(RAMP) - 1)))] for v in cols
    )


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=52000)
    ap.add_argument(
        "--rate",
        type=float,
        default=40e6,
        help="declared sample rate (matches the iqd/module side)",
    )
    ap.add_argument("--elems", type=int, default=1024)
    ap.add_argument(
        "--interval", type=float, default=0.5, help="seconds between spectrum prints"
    )
    ap.add_argument(
        "--seconds",
        type=float,
        default=0.0,
        help="stop after N seconds (0 = run forever)",
    )
    a = ap.parse_args()

    dev = SoapySDR.Device({"bind": a.bind, "port": str(a.port), "rate": str(a.rate)})
    print(f"device: {dev.getHardwareInfo()}")
    print(
        f"rate: {dev.getSampleRate(SoapySDR.SOAPY_SDR_RX, 0):g} Hz "
        f"formats: {dev.getStreamFormats(SoapySDR.SOAPY_SDR_RX, 0)}"
    )
    stream = dev.setupStream(SoapySDR.SOAPY_SDR_RX, "CF32")
    dev.activateStream(stream)

    buf = np.zeros(2 * a.elems, dtype=np.float32)
    t0 = time.time()
    n_reads = 0
    n_timeouts = 0
    last_print = 0.0
    last_to_print = 0.0
    prev = None
    try:
        while True:
            res = dev.readStream(stream, [buf], a.elems, 0, 2_000_000)
            got = res.ret
            if got <= 0:
                n_timeouts += 1
                now = time.time()
                # heartbeat every 20 timeouts OR every 10s (so a silent
                # stream is visible even while buffered)
                if n_timeouts % 20 == 1 or now - last_to_print > 10.0:
                    last_to_print = now
                    print(f"  (timeout #{n_timeouts} t={now - t0:.1f}s — no data yet)")
                if a.seconds and now - t0 > a.seconds:
                    break
                continue
            n_reads += 1
            iq = buf[: 2 * got].view(np.complex64)
            # region-0 layout: words 512-1023 carried the real samples in
            # the one-shot captures; the demo uses ALL samples (both halves)
            # so it works for mock and ring sources too.
            spec = np.fft.fftshift(np.fft.fft(iq.astype(np.complex128)))
            mag = np.abs(spec)
            now = time.time()
            if now - last_print >= a.interval:
                last_print = now
                f = np.fft.fftshift(np.fft.fftfreq(len(iq), 1.0 / a.rate))
                line = ascii_spectrum(mag)
                changed = "" if prev is None or prev == line else "*"
                prev = line
                # peak readout (top 3 bins, MHz)
                top = np.argsort(mag)[::-1][:3]
                peaks = " ".join(f"{f[t] / 1e6:+.2f}" for t in top)
                print(
                    f"[{now - t0:6.1f}s]{changed} |{line}| "
                    f"pk:{peaks}MHz reads={n_reads} to={n_timeouts}"
                )
            if a.seconds and now - t0 > a.seconds:
                break
    except KeyboardInterrupt:
        pass
    print(
        f"demo done: {n_reads} snapshots, {n_timeouts} timeouts "
        f"in {time.time() - t0:.1f}s"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
