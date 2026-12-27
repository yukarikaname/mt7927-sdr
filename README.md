# mt7927-sdr

Raw IQ capture from the RF front end of the MediaTek MT7927 / MT6639
(Filogic 380) WiFi 7 combo, exposed as a SoapySDR source.

The vendor firmware is **not replaced**. The stock patch keeps running the
WiFi stack while a small RISC-V capture pump rides inside a rebuilt
PLAIN-sec0 patch image: a 12-byte GP-slot redirect hooks the patch's
management-event dispatcher, and a gated stub calls the pump once per
capture period. The pump programs and triggers the on-chip ICAP capture
block; the host reads the capture window through an out-of-tree BAR0 probe
module and streams it over UDP into a SoapySDR module. The vendor firmware
directory on disk is **never written**: a RAM-only overlay loader injects
the patched image, and the gate re-arms itself across the driver's
recovery reloads.

Tested on one MT7927 card (native `mt7925e` driver, Fedora lab machine).

| | |
|:--|:--|
| Source | MT7927 ICAP capture window, MCU `0x414000` (16 KiB; 4 KiB region served) |
| Format | 14-bit I/Q per 32-bit word: I[29:16], Q[13:0], signed, not sign-extended |
| Capture | one-shot per trigger, cyclic re-arm every 4096 dispatch entries |
| Rate | entry-flow driven: association bursts → several captures; idle ≈ 1 per 41 s |
| Rate (declared) | 40 MHz spectrum reference — the true DFE/ICAP clock is an open RE question |
| Host interface | `iqd` UDP daemon (IQD1 protocol, port 52000) → SoapySDR module `iqd` |
| Firmware | RISC-V Andes AndeStar V5, no_std Rust pump + asm hook stub |
| Kernel | `mt7927-rawbar` out-of-tree BAR0 probe (allowlisted, read-mostly) |

> **Warning.** Lab-grade. The hook degrades association (the lab card runs
> "connected, local only"), this is RX-only with no tuning or gain control
> (the vendor WM tunes the RF per association — captures land on whatever
> channel it picks), and capture content depends on RF timing: noise-floor
> fragments, frame bursts, or DFE-mute constants during channel hops.
> Restore = unload the overlay and `modprobe` the vendor firmware; every
> fire verifies the vendor file hashes are unchanged.

## How it fits together

```mermaid
flowchart LR
    subgraph chip["MT7927 / MT6639"]
        rf["RF / AFE<br/>(vendor-WM tuned)"] --> dfe["DFE"]
        dfe --> icap["ICAP capture window<br/>0x414000"]
        mcu["WF MCU (RISC-V Andes)<br/>vendor patch + hook stub<br/>+ capture pump"] -.->|"ops: CR / route / trigger"| icap
    end
    subgraph host["Linux host"]
        rawbar["mt7927-rawbar<br/>BAR0 probe module"]
        iqd["iqd.py<br/>UDP IQD1 snapshots"]
    end
    icap -->|"BAR0 window read"| rawbar --> iqd
    subgraph client["SDR client"]
        soapy["soapyiqd<br/>SoapySDR module"]
        app["spectrum_demo / SDR++ / ..."]
    end
    iqd -->|"UDP :52000"| soapy --> app
```

The host owns the BAR0 window reads and the UDP stream. The MCU owns
everything the host cannot reach: the ICAP registers at `0x8800xxxx`, the
DFE/route grants, and the capture trigger. The hook stub costs ~5 SYSRAM
accesses per dispatch entry, so the running WiFi stack keeps working.

## Quick start

Requirements: Rust (host build), the patched-image builder's selftest needs
`radare2`/capstone for decode assertions; on the client: SoapySDR + CMake +
Python 3 with numpy.

```sh
# 1. build the patched firmware image (capture ops + pump + hook stub)
./scripts/build-pump-fw.sh ret 200000
python3 tools/build_patch_image2.py --mode runtimepump --selftest
#    -> build/probe/patch-image/gp2runtimepump-patch.bin

# 2. capture host: diskless injection + driver reload + daemon
sudo sh scripts/diskless_load.sh build/probe/patch-image/gp2runtimepump-patch.bin
sudo rmmod mt7925e && sudo modprobe mt7925e        # loads OUR image from RAM
sudo insmod kernel/mt7927-rawbar/mt7927_rawbar.ko
sudo python3 daemon/iqd.py --rate 20 --bind 0.0.0.0 \
     --dest <client-ip> --port 52000

# 3. SDR client: module + live spectrum
cmake -S soapyiqd -B soapyiqd/build \
      -DCMAKE_PREFIX_PATH=$(brew --prefix soapysdr) && cmake --build soapyiqd/build
sudo cp soapyiqd/build/libsoapyiqd.so \
     $(brew --prefix)/lib/SoapySDR/modules0.9/
python3 tools/spectrum_demo.py --port 52000        # ASCII waterfall

# 4. restore (vendor firmware; disk was never touched)
sudo sh scripts/diskless_load.sh unload
sudo rmmod mt7925e && sudo modprobe mt7925e
```

Drive the capture rate with association events (the gate counts dispatcher
entries): `nmcli connection down/up <ssid>` in a loop produces dense
bursts; scans do too but hop-mute the DFE. Details: [daemon/README.md](daemon/README.md).

## Repository layout

```
pump-fw/      RISC-V capture pump (no_std Rust + asm entry/stub) and the ops blob
tools/        image builders, disassembler, IQ decoders, format parsers, bridge
scripts/      build pipeline, diskless loader, lint, git hooks
kernel/       mt7927-rawbar — BAR0 debug module (Dual MIT/GPL, debugfs API)
daemon/       iqd.py — rawbar window -> UDP IQ daemon (+ README)
soapyiqd/     SoapySDR module — UDP IQ -> CF32 RX stream (C++17, MIT)
docs/         architecture, hardware map, formats, protocols, quirks, roadmap
research/     gitignored: vendor blobs and third-party analysis inputs
```

## Documentation

| Document | Contents |
|:--|:--|
| [architecture.md](docs/architecture.md) | how the capture works: hook, gate, pump, window, stream, loader |
| [hardware.md](docs/hardware.md) | registers: ICAP, route, DFE mux, clocks, status block, rawbar |
| [firmware-format.md](docs/firmware-format.md) | RAM/patch containers, PLAIN-sec0 hook, ISA, ROM security |
| [protocol.md](docs/protocol.md) | host↔MCU rings, framing, boot/download sequence, command IDs |
| [bt.md](docs/bt.md) | Bluetooth container + WMT download protocol |
| [quirks.md](docs/quirks.md) | hazards, negative results, limitations |
| [roadmap.md](docs/roadmap.md) | open problems: sample rate, streaming, tuning, open firmware |
| [daemon/README.md](daemon/README.md) | SDR stack usage: loader, daemon, module, protocol |

## Status and limitations

- **Works end-to-end, demo grade**: real IQ (broadband noise-floor
  fragments and in-burst peaks, I≠Q throughout), live spectrum updates on
  the client, three driver recovery reloads survived per session.
- RX-only. No tuning, no gain, no TX. The RF lands on whatever channel the
  vendor WM associates on.
- Entry-flow driven, not free-running: idle ≈ 1 capture per 41 s; dense
  association bursts give several per burst. A true continuous ring mode
  exists, but host reads alias while ICAP is enabled (the MT7996-documented
  hazard, confirmed on this silicon) — the cyclic one-shot is the working path.
- The declared 40 MHz rate is an assumption; the true DFE/ICAP clock is an
  open RE question, so the spectrum's frequency axis is uncalibrated.
- Capture content varies with timing: noise floor, frame fragments, or
  DFE-mute constants during hops. Catching strong station signals needs
  timing refinement.
- The hook degrades association ("local only" on the lab card); the vendor
  WiFi keeps running but not at production quality.
- One card, one lab machine. The lab WM recovers often (firmware reloads
  every ~45 s); the design survives them (RAM overlay + self-rearming
  gate), and a zeroing actor occasionally scrubs telemetry words
  (cosmetic — terminal state, stamps and window all persist).
- **Full MAC/PHY open firmware remains the project's goal** — see
  [roadmap.md](docs/roadmap.md).

## License

MIT — see [LICENSE](LICENSE). Copyright (c) 2026 Yukari Kaname.

Two exceptions:

- kernel-enforced: `kernel/mt7927-rawbar` is Dual MIT/GPL
  (`SPDX-License-Identifier: MIT OR GPL-2.0-only`,
  `MODULE_LICENSE("Dual MIT/GPL")` — the Linux debugfs API is
  `EXPORT_SYMBOL_GPL`).
- `kernel/mt7925e-win/` patches modify MediaTek mt76 driver sources
  licensed **BSD-3-Clause-Clear** (the upstream files keep their own
  SPDX headers; the license text ships in
  `kernel/mt7925e-win/LICENSES/BSD-3-Clause-Clear`).

**No vendor machine code is ever committed.** Vendor blobs, decompiler
output and third-party trees are analysis inputs kept in gitignored
`research/`; only original code, documented protocols and transcribed
facts land in git. Protocol facts are not copyrightable expression, and
attribution is given throughout so the lineage stays clean.