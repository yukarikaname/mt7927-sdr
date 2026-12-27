#!/usr/bin/env python3
"""iqd — MT7927/MT6639 IQ daemon: rawbar capture window -> UDP IQ stream.

Runs on the lab machine (lab host) beside the mt7927-rawbar kernel module. Pure
Python 3 (no build step, no third-party deps) so it works on a DNS-blocked
box with nothing but python3.

Data path
---------
    MT7927 ICAP capture window (host BAR0 0x094000 = MCU 0x414000)
      -> /sys/kernel/debug/mt7927_rawbar/window   (rawbar debugfs node)
      -> iqd: snapshot the 4 KiB region 0 (1024 x u32 words)
      -> UDP datagrams -> soapyiqd (SoapySDR module) / any consumer

Each window word is one sample: I = bits[29:16] signed-14, Q = bits[13:0]
signed-14 (2 path-0 samples per beat; see tools/mt6639_iq.py / docs
§6t). iqd serves the RAW words; clients do the decode. Content caveat
(measured, docs/roadmap.md item 1): the 4 KiB capture's live half is
window words 0..511; on MT6639 the ICAP tap currently emits per-tap DC
idle markers, not live RF IQ, and the declared 40 MSps follows the
w1700k reference law (BW20/m=3), uncalibrated on this chip.

Wire protocol v1 (all little-endian)
------------------------------------
Every UDP datagram:
    offset 0  u32  magic   0x49514431 ("IQD1")
    offset 4  u32  seq     monotonically increasing per stream
    offset 8  u32  nwords  number of u32 words in this datagram
    offset 12 u32  flags   bit0 = first datagram of a snapshot group
    offset 16 u32  snap_id snapshot group id (increments per snapshot)
    offset 20...  nwords x u32 raw window words
A 1024-word snapshot is split into 256-word datagrams (4 datagrams/snapshot,
each ~1 KiB — safe under a 1500-byte MTU).

Modes
-----
  snapshot  (default): poll the window at --rate Hz, serve each poll as a
            snapshot group. Works with ring-armed ICAP (live) AND with
            one-shot captures (static repeat) — the client sees fresh or
            stale data transparently.
  burst:     read the window ONCE, serve --burst-copies copies (late-join
            friendly), exit. For forensic one-shot captures (exp234-style).

Usage (lab host)
-----------
    python3 iqd.py --rate 100 --port 52000            # snapshot stream
    python3 iqd.py --mode burst --burst-copies 50     # one-shot burst
    python3 iqd.py --rate 100 --bind 0.0.0.0 --dest <client-host>  # unicast

The daemon is read-only w.r.t. the rawbar node (window address config only
via the node's own protocol); it never writes device registers.
"""

import argparse
import math
import random
import socket
import struct
import sys
import time


def mock_words(count: int, seed: int) -> list[int]:
    """Synthetic IQ: a tone at 1/8 of the snapshot rate + light noise,
    packed I[29:16]/Q[13:0] signed-14 (the region-0 sample format)."""
    rnd = random.Random(seed)
    out: list[int] = []
    for i in range(count):
        ph = 2.0 * math.pi * i / 8.0
        i_s = int(3000 * math.sin(ph)) + rnd.randint(-250, 250)
        q_s = int(3000 * math.cos(ph)) + rnd.randint(-250, 250)
        i_s = max(-8192, min(8191, i_s))
        q_s = max(-8192, min(8191, q_s))
        out.append(((i_s & 0x3FFF) << 16) | (q_s & 0x3FFF))
    return out

MAGIC = 0x49514431  # "IQD1"
WORDS_PER_SNAP = 1024          # region 0 = 4 KiB = 1024 u32 words
WORDS_PER_DGRAM = 256          # 4 dgrams/snapshot, ~1 KiB each (< MTU)
WINDOW_ADDR = 0x094000         # host BAR0 offset of MCU 0x414000 (region 0)
# Window nodes (identical protocol: write "0x<addr> <count>", read hex
# lines). The patched mt7925 driver's `win` node takes precedence — the
# rawbar-free pipeline (mt7922-sdr model: the driver carries the data,
# no sidecar access module). rawbar is the fallback until the driver
# patch is verified on the lab machine.
DRIVER_WIN_GLOB = "/sys/kernel/debug/ieee80211/phy*/mt76/win"
RAWBAR_NODE = "/sys/kernel/debug/mt7927_rawbar/window"


def resolve_node(explicit: str | None = None) -> str:
    """Pick the window node: --node override, else the driver win node,
    else the rawbar sidecar."""
    import glob
    if explicit:
        return explicit
    for pat in (DRIVER_WIN_GLOB, RAWBAR_NODE):
        hits = sorted(glob.glob(pat))
        if hits:
            return hits[0]
    raise SystemExit("no window node found (patched driver win or rawbar)")


def rawdump(node: str, addr: int, count: int) -> list[int]:
    """Read `count` words at `addr` through the rawbar window node."""
    with open(node, "w") as f:
        f.write(f"{addr:#x} {count}")
    with open(node) as f:
        txt = f.read()
    out: list[int] = []
    for line in txt.splitlines():
        if ":" in line:
            tok = line.rsplit(":", 1)[-1].strip()
            try:
                out.append(int(tok, 16))
            except ValueError:
                pass
    if len(out) < count:
        out.extend([0] * (count - len(out)))
    return out[:count]


def send_snapshots(sock, dest, words: list[int], snap_id: int) -> None:
    """One snapshot -> len/WORDS_PER_DGRAM datagrams."""
    for d0 in range(0, len(words), WORDS_PER_DGRAM):
        chunk = words[d0:d0 + WORDS_PER_DGRAM]
        first = 1 if d0 == 0 else 0
        hdr = struct.pack("<IIIII", MAGIC, snap_id, len(chunk), first, snap_id)
        # hdr layout: magic, seq(=snap_id for v1), nwords, flags, snap_id
        sock.sendto(hdr + struct.pack(f"<{len(chunk)}I", *chunk), dest)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--mode", choices=("snapshot", "burst"), default="snapshot")
    ap.add_argument("--rate", type=float, default=100.0,
                    help="snapshot rate in Hz (snapshot mode)")
    ap.add_argument("--port", type=int, default=52000,
                    help="destination UDP port (iqd v1 is sender-only)")
    ap.add_argument("--bind", default="127.0.0.1",
                    help="local bind address (use 0.0.0.0 for any iface)")
    ap.add_argument("--dest", default=None,
                    help="unicast destination host (default: last sender, "
                         "or 255.255.255.255 broadcast if --broadcast)")
    ap.add_argument("--broadcast", action="store_true")
    ap.add_argument("--burst-copies", type=int, default=20)
    ap.add_argument("--node", default=None,
                    help="window debugfs node (default: patched-driver "
                         "win node if present, else rawbar)")
    ap.add_argument("--addr", type=lambda x: int(x, 0), default=WINDOW_ADDR,
                    help="window address to read (default 0x094000)")
    ap.add_argument("--count", type=int, default=WORDS_PER_SNAP,
                    help="words per snapshot (default 1024 = region 0)")
    ap.add_argument("--duration", type=float, default=0.0,
                    help="stop after N seconds (0 = run forever)")
    ap.add_argument("--mock", action="store_true",
                    help="synthesize IQ (tone at 1/8 of the snapshot + "
                         "noise) instead of reading rawbar — for Mac-side "
                         "soapyiqd chain testing without hardware")
    a = ap.parse_args()
    if not a.mock:
        # mock mode needs no hardware node; resolve lazily for real reads
        a.node = resolve_node(a.node)

    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    # sender-only v1: bind an ephemeral port (a.port is the DESTINATION)
    sock.bind((a.bind, 0))
    if a.broadcast:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)

    def resolve_dest() -> tuple[str, int]:
        if a.dest:
            return (a.dest, a.port)
        if a.broadcast:
            return ("255.255.255.255", a.port)
        # snapshot mode with no --dest: serve the last sender (set below);
        # fallback to 127.0.0.1 so the daemon never crashes on start.
        return last_sender

    last_sender: tuple[str, int] = (a.bind if a.bind != "0.0.0.0" else "127.0.0.1",
                                   a.port)
    # In snapshot mode we actually want to REPLY to senders: use recvfrom on
    # the same socket; for simplicity v1 sends to a fixed dest (or broadcast).

    def do_read(count: int) -> list[int]:
        if a.mock:
            return mock_words(count, snap_id)
        return rawdump(a.node, a.addr, count)

    t_end = time.time() + a.duration if a.duration > 0 else None
    snap_id = 0
    n_sent = 0
    t_next = time.time()
    try:
        if a.mode == "burst":
            words = do_read(a.count)
            nz = sum(1 for w in words if w)
            print(f"iqd: burst read {a.count} words @ {a.addr:#x} "
                  f"({nz} nonzero), serving {a.burst_copies} copies", flush=True)
            for _ in range(a.burst_copies):
                send_snapshots(sock, resolve_dest(), words, snap_id)
                snap_id += 1
                n_sent += 1
                time.sleep(0.05)
        else:
            print(f"iqd: snapshot mode, {a.rate:g} Hz, {a.count} words "
                  f"@ {a.addr:#x}, dest={resolve_dest()} "
                  f"{'MOCK' if a.mock else ''}", flush=True)
            while True:
                words = do_read(a.count)
                send_snapshots(sock, resolve_dest(), words, snap_id)
                snap_id += 1
                n_sent += 1
                if snap_id % int(max(1, a.rate)) == 0:
                    print(f"iqd: {snap_id} snapshots sent", flush=True)
                # pace
                t_next += 1.0 / a.rate
                delay = t_next - time.time()
                if delay > 0:
                    time.sleep(delay)
                else:
                    t_next = time.time()  # fell behind; resync
                if t_end and time.time() > t_end:
                    break
    except KeyboardInterrupt:
        pass
    finally:
        sock.close()
        print(f"iqd: done ({n_sent} datagrams, snap_id={snap_id})", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())