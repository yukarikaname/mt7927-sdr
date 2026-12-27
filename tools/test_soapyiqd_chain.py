#!/usr/bin/env python3
"""soapyiqd chain test: iqd --mock -> UDP -> soapyiqd module -> readStream.

Verifies the full SDR data path on a dev machine (no hardware):
  1. load the module .so
  2. create the "iqd" device pointing at a local mock iqd
  3. open the RX CF32 stream, read 1024 complex samples
  4. Goertzel-detect the mock tone (bin 128 = 1/8 of the snapshot)

Run:  python3 daemon/iqd.py --mock --port 52099 --dest 127.0.0.1 &
      python3 tools/test_soapyiqd_chain.py
"""

import array
import math
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
MODULE_SO = os.path.join(ROOT, "soapyiqd", "build", "libsoapyiqd.so")

import SoapySDR  # noqa: E402

err = SoapySDR.loadModule(MODULE_SO)
print(f"loadModule({MODULE_SO}): {err!r}")
assert err == "", f"module load failed: {err}"

HOST = os.environ.get("IQD_TEST_HOST", "127.0.0.1")
PORT = int(os.environ.get("IQD_TEST_PORT", "52000"))

# The module LISTENS on bind:port; the mock iqd must target it:
#   python3 daemon/iqd.py --mock --rate 100 --dest 127.0.0.1 --port 52000
dev = SoapySDR.Device({"bind": HOST, "port": str(PORT)})
print(f"Device created (listen {HOST}:{PORT})")

print(
    "  sample rates:",
    dev.getSampleRates(SoapySDR.SOAPY_SDR_RX, 0)
    if hasattr(dev, "getSampleRates")
    else "?",
)
print("  rate:", dev.getSampleRate(SoapySDR.SOAPY_SDR_RX, 0))
print("  hw info:", dict(dev.getHardwareInfo()))
print("  stream formats:", dev.getStreamFormats(SoapySDR.SOAPY_SDR_RX, 0))

stream = dev.setupStream(SoapySDR.SOAPY_SDR_RX, "CF32")
print("  stream:", stream)
dev.activateStream(stream)

N = 1024
# array.array('f') has buffer_info() — extractBuffPointer accepts it (no
# numpy needed). CF32 = interleaved float32 I,Q.
buf = array.array("f", [0.0] * (2 * N))
res = dev.readStream(stream, [buf], N, 0, 10_000_000)
got = res.ret
print(f"  readStream -> ret={got} (flags={res.flags} timeNs={res.timeNs})")
assert got > 0, "readStream returned nothing"


# Goertzel power at bin k for real/imag sequences
def goertzel(seq, k):
    n = len(seq)
    omega = 2.0 * math.pi * k / n
    coeff = 2.0 * math.cos(omega)
    s0 = s1 = s2 = 0.0
    for x in seq:
        s0 = x + coeff * s1 - s2
        s2, s1 = s1, s0
    return math.sqrt(max(0.0, s1 * s1 + s2 * s2 - coeff * s1 * s2))


re = buf[0::2][:got]
im = buf[1::2][:got]
nonzero = sum(1 for v in re if v != 0.0) + sum(1 for v in im if v != 0.0)
print(f"  nonzero fields: {nonzero}/{2 * got}")

# tone expected at bin N/8 = 128 (mock: 1/8 of the snapshot rate)
k_tone = N // 8
pow_tone = goertzel(re, k_tone) + goertzel(im, k_tone)
# control bins far from the tone
pow_ctrl = max(goertzel(re, k) + goertzel(im, k) for k in (8, 16, 24, 200, 300, 400))
print(f"  tone power @bin{k_tone}: {pow_tone:.1f}  control max: {pow_ctrl:.1f}")

rms_i = math.sqrt(sum(v * v for v in re) / max(1, got))
rms_q = math.sqrt(sum(v * v for v in im) / max(1, got))
print(f"  RMS I={rms_i:.4f} Q={rms_q:.4f}")

ok = got >= N and nonzero > 0 and pow_tone > 10 * max(pow_ctrl, 1e-9)
print("CHAIN TEST", "PASS" if ok else "FAIL")
sys.exit(0 if ok else 1)
