# Architecture

Raw IQ capture from the MediaTek MT7927 / MT6639 (Filogic 380) WiFi 7
combo, without replacing the vendor firmware. The stock WiFi stack keeps
running; a small capture pump rides inside a rebuilt PLAIN-section patch
image, programs the on-chip ICAP capture block, and exposes its capture
window to a host daemon that streams IQ to a SoapySDR module.

## Components

| Piece | Runs on | Role |
|:--|:--|:--|
| `pump-fw/` | WF MCU (RISC-V Andes) | no_std op-table interpreter + asm entry/trap stub; executes the capture op sequence and returns to the vendor WM |
| `tools/pump_ops.py` | host (build) | emits the capture operation table (`pump-fw/src/ops.bin`) |
| `tools/build_patch_image2.py` | host (build) | rebuilds the patch image: vendor sec0 plaintext + hook triple + gated stub + pump, all inside section 0 |
| `scripts/diskless_load.sh` | lab host (root) | RAM-only overlay that puts the rebuilt image at the vendor patch path; vendor directory on disk is never written |
| `kernel/mt7927-rawbar/` | lab host (root) | out-of-tree BAR0 probe module (debugfs window/rd/wr/phys/dance) |
| `daemon/iqd.py` | lab host (root) | reads the capture window via rawbar, sends UDP IQD1 snapshots (20 Hz) |
| `soapyiqd/` | client | SoapySDR 0.9 module: UDP IQD1 → CF32 RX stream |
| `tools/spectrum_demo.py` | client | live ASCII spectrum over SoapySDR |

## Boot path and runtime hook

The driver loads the vendor patch first (`WIFI_MT6639_PATCH_MCU_2_1_hdr.bin`),
then the vendor RAM image (region 0 is the WM, linked at `0x0091c000`). The
vendor WM brings up the PHY, RF, ADC and DFE, and thereby clocks the ICAP
capture block. Our code rides in the patch:

- **PLAIN section 0.** The chip never acknowledges MCU command `0x01`
  (`TARGET_ADDRESS_LEN_REQ`); it only acknowledges `0x05` for special
  addresses such as `0x900000`. So everything must live in patch section 0
  at `0x900000`. That section is rebuilt as a PLAIN section (key index 0)
  carrying the full vendor section-0 plaintext (the gitignored local
  dump `research/mt6639_patch_mcu_dec.bin`)
  with two inline changes:
  - the `[gp-0x12510]` service registration triple is redirected to our stub,
  - boot-init call site #1 is redirected from `[gp-0x12358]` to
    `[gp-0x12510]`.
  Section 0 length grows from `0x11b80` to cover the ULM gap
  (`0x911b80..0x91c000`, census-verified free), holding the pump at
  `0x911b80` and the gated stub at `0x913870`. Section 1, the descriptors
  and the header are byte-identical to vendor.
- **Runtime entry.** The patch registers its event-dispatch handler
  (`[gp-0xa3a0]`, called from 64 `lwgp` sites) with the registration
  triple at `0x2be4` (the patch's own copy of the bootstrap snippet that
  also shows up at `0x2c68`). Rebuilding the image re-encodes that triple
  so `[gp-0xa3a0]` points at the gated stub at `0x913870`; all 64 call
  sites then enter the stub, which tail-jumps to the original service
  (`0x903d5e`) after doing its work. This is the only hook in the image;
  the rest of section 0 stays byte-identical to the vendor plaintext.
- **Gated stub.** On each dispatch entry it increments a status word,
  phases every 4096 entries, and runs a dual alive-probe. It calls the
  pump only when the entry delta reaches the floor (`K_GATE = 50_000`)
  and the modulo window hits: `(delta - (K_GATE-1)) mod CYC_PERIOD <
  CYC_RANGE` with `CYC_PERIOD = 4096`, `CYC_RANGE = 32`. The floor keeps
  the ops out of the boot-init burst (10k died at WM init; 50k boots
  clean). After the call it tail-jumps to the original handler.
- **Pump gate.** The pump repeats the floor+modulo check on its own status
  words and additionally enforces `MIN_GAP = 2048` entries since the last
  completed capture (`G_LAST`, status word 46). The op sequence runs, the
  pump stamps `PH_DONE` and `G_LAST`, and returns to the dispatcher.
  Cyclic captures repeat forever as dispatch traffic flows. When a WM
  recovery reload happens, the overlay serves the same patch image and
  SYSRAM re-baselines automatically.

Constants `K_GATE`, `CYC_PERIOD`, `CYC_RANGE` are duplicated in
`pump-fw/src/main.rs` and `tools/build_patch_image2.py`; keep them in sync.

## Capture sequence

The pump programs the ICAP block and capture path (all MCU-side WF
registers that the host cannot reach) — full register map in
[hardware.md](hardware.md). All `0x83/0x88`-space registers are written
with FULL writes: reads of that space return 0 from the pump (exp254),
so any RMW would clobber the fields set before it.

1. clear prior capture state (`CAPTRIG_CFG`, WF_COMM retire bits, DFE
   capture mux off),
2. arm: ICAP software reset pulse, packers off, stop-cycle `CR5 = 0x400`;
   grant the capture route (`GRANT_B = 0xff000000`, `WPATH = 0x400`),
3. enable BN capture clocks (`BN_CLK0/1 |= 1<<25`); DFE: `CTRL = 0x2`
   (EN; full write also clears FREEZE/PAIR_HOLD), `MODE = 0x11`
   (domain 0), `LANE = 0x03020100`, C00 domain bits clear,
   `CAPTRIG_CFG = 0x10`,
4. DFE mux ONE full write (`SEL0 | RATE0 m<<16 | ACT0`), `ADDR0` window,
   trigger (`CR0` IDLE→ARM→TRIGGER), poll CR0 busy clear, disarm and
   release the route grant,
5. return. `CR9` ends at `0x3fc` (last beat start unit; 4 units/beat ⇒
   256 beats) and the host reads the window.

**Multi-capture mode** (`tools/pump_ops.py --multi taps|rate`): one pump
run lands four 256-beat sub-captures into four disjoint window regions
with different DFE settings (tap identification or RATE0 m sweep), so a
single window read shows every variant at a fixed region. This replaced
the stateful RATE0 sweep: MCU stores into the capture-window pages are
dropped (exp255), so no scratch word can carry state between runs — the
region position itself encodes the variant.

## Capture window format

The 16 KiB window is at MCU `0x00414000` (host BAR0 `0x094000`). The
4 KiB single capture (`CR2=0, CR3=0x3ff`) writes beats 0–255: live data
= **words 0–511** (2 path-0 samples per beat, in time order); words
512–1023 are NOT written (stale boot-time window contents, stable within
a session); the path-1 half (words 1024–1535, single-chain zeros) covers
the status block. Each 32-bit word is one sample:
`I = signed14(word >> 16 & 0x3fff)`, `Q = signed14(word & 0x3fff)`
(sign-extend bit 13; bits 15:14 are spare). `tools/mt6639_iq.py` decodes
(`decode_live()` for the 4 KiB live half), `tools/analyze_iq_win.py`
reports statistics/FFT.

Observed capture content (exp255–261, measured): the live half is
~90–98% per-tap **DC idle markers** (SEL0 0x05→`0x08010801`,
0x14→`0x22042204`, 0x18→`0x3ff83ff8`; I==Q, clean words) with a few
varying words, plus random word-level write drops (2–9% of words keep
the previous window content — bus-level drops, not a read race). The
markers persist even with the radio provably busy (power_save off +
400pps UDP flood) — the tap never sees AC signal under MODE=0x11, and
the MT7922-style modes (0x13, 0x80000013 "dense ADC") stall entirely.
The vendor WM also writes its own high-entropy non-IQ data (flat-spectrum
white-noise-like debug blobs, dirty spare bits) into window words
0–1023 during association kicks — window-signature changes alone are
not proof of an ICAP capture. Roadmap items 1/3/5 are blocked on this
tap-feed gap (the WM's priming lives in the encrypted RAM code).

## Host data path

```
ICAP window 0x414000  --rawbar-->  daemon/iqd.py  --UDP IQD1-->  soapyiqd  -->  SoapySDR apps
 (BAR0 0x094000)                   (lab host, 20 Hz)     (port 52000)  (client)      (spectrum_demo)
```

`iqd.py` polls the window, detects change, builds a 1024-word snapshot
and sends it in 256-word UDP datagrams (header magic `IQD1`, sequence,
flags bit0 = first chunk, snapshot id). `soapyiqd` binds UDP 52000, reports
`driver=iqd label=mt7927-iqd`, decodes snapshots to CF32. The declared
40 MHz sample rate follows the w1700k reference law for BW20/m=3
(`40 MHz << (3-m)`) but is **uncalibrated on MT6639** — the capture
content is currently DC idle markers, not live IQ (roadmap item 1).
Usage: [daemon/README.md](../daemon/README.md).

## Diskless loader

`scripts/diskless_load.sh <image.bin>` stages a tmpfs upperdir, overlays
the real vendor firmware directory (`/lib/firmware/mediatek/mt7927`) with
it, and bind-mounts the merged view at the vendor path. The Linux firmware
loader prefers the exact plain filename (`WIFI_MT6639_PATCH_MCU_2_1_hdr.bin`)
over `.xz`, so the driver reads our image from RAM. `unload` removes the
mounts; the vendor `.xz` files are never modified. The overlay must stay
mounted for the session because this lab machine's WM recovers often
(~45 s cadence) and every reload re-reads the firmware.

## Build pipeline

```sh
# pump + patch image
python3 tools/pump_ops.py --emit-blob --mode ret
./scripts/build-pump-fw.sh ret 200000
python3 tools/build_patch_image2.py --mode runtimepump --selftest
# -> build/probe/patch-image/gp2runtimepump-patch.bin
```
