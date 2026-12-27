# mt7925e window-read patch (rawbar retirement path)

Goal: eliminate the `mt7927_rawbar` sidecar kernel module. All four
userspace BAR0 paths are blocked on the lab kernel (sysfs `resource0`
mmap EINVAL / pread EIO; `/dev/mem` EPERM under
`CONFIG_IO_STRICT_DEVMEM`; vendor `regidx/regval` returns 0 for SYSRAM —
tested, docs/quirks.md "Host and debug hazards"), so host-side window
access must ride a kernel module. The mt7922-sdr model is the target:
the DRIVER carries the data, userspace reads a debugfs node, no separate
access module.

## What the patch does

`debugfs.c.patch` adds a `win` node to the in-tree mt7925 debugfs
(`drivers/net/wireless/mediatek/mt76/mt7925/debugfs.c`):

- write `"0x<start> <count>"` (count ≤ 8192) → configure the window;
- read → `0x<addr>: 0x<value>` lines, every word re-checked against the
  rawbar allowlist (WFDMA 0x2000-0x7fff, CSR 0xd4000-0xd7fff, pool
  0x70000-0x7ffff, SYSRAM 0x80000-0x8ffff, SYSRAM_CFG/ICAP window
  0x90000-0x9ffff, CONN_INFRA 0xe0000-0xe0fff, plus the four scalar
  registers); REFUSED otherwise;
- reads BAR0 through `dev->mt76.mmio.regs` (the driver's own pcim
  mapping), serialized under a dedicated mutex;
- the device pointer is a file-static set at `mt7925_init_debugfs`
  (debugfs `f->private_data` did NOT reach the seq_file show on this
  kernel — v1 oopsed with `m->private == NULL`; the rawbar-style global
  is the proven pattern).

Only `mt7925-common.ko` changes (debugfs.o lives there). `CONFIG_MODVERSIONS`
is off on the lab kernel, so replacing the single module against the
distro stack is symbol-safe.

## Build (lab host, kernel 7.3.10-300.fc45.x86_64)

    # one-time: stable source matching the running kernel
    curl -L -o linux-7.3.10.tar.xz \
      https://cdn.kernel.org/pub/linux/kernel/v7.x/linux-7.3.10.tar.xz
    tar -xf linux-7.3.10.tar.xz \
      linux-7.3.10/drivers/net/wireless/mediatek/mt76
    cp -R linux-7.3.10/drivers/net/wireless/mediatek/mt76 $HOME/mt7925e-win/
    cd $HOME/mt7925e-win/mt76
    patch -p1 < debugfs.c.patch        # or copy the patched file
    make -C /usr/src/kernels/$(uname -r) M=$PWD modules

## Install / test

    systemctl stop NetworkManager wpa_supplicant
    rmmod mt7925e mt7925_common
    insmod mt7925/mt7925-common.ko mt7925/mt7925e.ko
    systemctl start NetworkManager wpa_supplicant
    D=$(find /sys/kernel/debug/ieee80211 -maxdepth 3 -name regidx |
        head -1 | xargs dirname)     # phy number can shift after reload
    printf '0x094000 8\n' > $D/win && cat $D/win
    # compare against rawbar (same words) then:
    rmmod mt7927_rawbar               # the sidecar is now redundant

## Status: VERIFIED + INSTALLED (rawbar retired)

- v1 oopsed on first win read (debugfs `f->private_data` does not reach
  the seq_file show on this kernel — `m->private` NULL); v2 uses a
  file-static device pointer set at `mt7925_init_debugfs` — works.
- Installed persistently on the lab host (kernel 7.3.10-300.fc45.x86_64):
  patched `mt7925-common.ko` + `mt7925e.ko` replaced the distro files
  in `/lib/modules/.../mt76/mt7925/`, `depmod -a`, verified via
  `modprobe mt7925e` (reload path, not insmod). Distro originals backed
  up in `$HOME/mt7927-fire/distro-kbackup/`.
- **Naming gotcha**: the distro FILE is hyphenated (`mt7925-common.ko.xz`)
  while the MODULE name is underscored (`mt7925_common`) — install with
  the distro's hyphenated name or depmod keeps resolving the old file.
- Verified end-to-end WITHOUT rawbar loaded: win node reads (window
  0x094000, status 0x095000, mailbox 0x0883c0), allowlist refusal for
  out-of-list addresses, and the full daemon path:
  `iqd.py` (auto-resolves the driver win node) → 1024-word burst →
  UDP IQD1 → Mac listener (8 datagrams, correct magic/seq/flags).
- The v1 oops tainted the kernel and a later module churn hung the lab host's SSH
  (recovered by power cycle); a fresh boot + this install is clean.
- Fallback: restore the distro `.ko.xz` backups + `depmod -a`; wired
  SSH (enp11s0) survives any WiFi-side failure.
- A kernel update replaces the distro modules — rebuild after kernel
  upgrades (build recipe above).

## License

The patches modify MediaTek mt76 driver sources (linux 7.3.10
`mt7925/debugfs.c`, `mt76_connac_mcu.c`) which are licensed
**BSD-3-Clause-Clear** (copyright MediaTek Inc. and contributors) —
full text in [`LICENSES/BSD-3-Clause-Clear`](LICENSES/BSD-3-Clause-Clear).
Keep the upstream SPDX/copyright headers when applying (the patches do
not touch them). The patch files themselves record modifications that
are part of this project's MIT-licensed sources.