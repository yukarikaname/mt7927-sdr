# MT7927 SDR data path

```
MT7927 ICAP capture window (host BAR0 0x094000)
  -> patched mt7925 driver "win" debugfs node   [lab host, driver-carried data;
     /sys/kernel/debug/ieee80211/phy*/mt76/win    rawbar sidecar retired]
  -> iqd.py  (UDP IQD1 snapshots, 1024 words)   [lab host, python3, sudo;
     auto-resolves the driver node, rawbar fallback]
  -> UDP <client-host>:52000                     [lab LAN]
  -> soapyiqd  (SoapySDR 0.9 module, LISTEN)    [client, brew module dir]
  -> any SoapySDR app / tools/spectrum_demo.py  [live FFT waterfall]
```

Host placeholders (`<lab-host>`, `<client-host>`) stand for the lab
machines; the original lab subnet was 10.10.10.x — an EXAMPLE netblock,
substitute your own addresses.

## Lab-host side (daemon)

    # 1. firmware: diskless injection (v2 loader — system-wide RAM overlay,
    #    survives the machine's ~45s-cadence WM recovery reloads; the
    #    vendor dir on disk is NEVER written):
    sudo sh $HOME/mt7927-fire/diskless_load.sh \
        $HOME/mt7927-fire/gp2-oneshot-gated-patch.bin
    sudo rmmod mt7925e && sudo modprobe mt7925e   # loads OUR image
    #    (no rawbar insmod needed — the patched distro driver carries the
    #     win node; see kernel/mt7925e-win/README.md)
    # 2. stream:
    sudo python3 $HOME/mt7927-fire/iqd.py \
        --rate 20 --bind 0.0.0.0 --dest <client-host> --port 52000
    # mock mode (no hardware): add --mock
    # restore when done:
    sudo sh $HOME/mt7927-fire/diskless_load.sh unload
    sudo rmmod mt7925e && sudo modprobe mt7925e   # vendor .xz again

NOTE (exp250 lesson): the loader MUST stay mounted for the session —
this machine's WM recovers often (0x20008/0x20016 -> firmware reloads
every ~45-60s), and every reload re-reads the patch file. A
namespace-scoped (v1) overlay vanished at load time and the first
recovery reload silently swapped the vendor firmware back in.

## client side (Mac)

    brew install soapysdr                                # once
    # module install:
    cp soapyiqd/build/libsoapyiqd.so \
       /opt/homebrew/lib/SoapySDR/modules0.9/
    # demo:
    python3 -m venv --system-site-packages /tmp/sdrvenv
    /tmp/sdrvenv/bin/pip install numpy
    /tmp/sdrvenv/bin/python tools/spectrum_demo.py --port 52000

soapyiqd device args: `bind` (listen addr, default any), `port`
(default 52000), `rate` (declared sample rate, default 40e6 — follows
the w1700k reference law for BW20/m=3 (`40 MHz << (3-m)`), uncalibrated
on MT6639: the tap currently emits DC idle markers, see
`docs/roadmap.md` item 1).

## protocol v1 (daemon/iqd.py header)

UDP datagram = 20B header {magic "IQD1", seq, nwords, flags, snap_id}
+ nwords u32 LE. A 1024-word snapshot = 4 datagrams of 256 words
(flags bit0 = first). Word format: I[29:16] / Q[13:0] signed-14
(the module normalizes to CF32 in [-1,1)).

## capture side (firmware)

The patched firmware (`tools/build_patch_image2.py --mode runtimepump`)
captures via the gated pump; the cyclic re-arm gate (floor 50k entries,
one capture per 4096 entries, min-gap 2048) refills the window as entry
flow (association kicks/scans) drives it. One-shot captures persist in
the window until the next capture overwrites them; `docs/architecture.md`
has the full mechanism, `docs/quirks.md` the hazards.
