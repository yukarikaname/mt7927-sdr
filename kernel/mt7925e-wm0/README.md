# mt7925e-wm0 — the driver-side tolerance hooks (extracted 2026-12-30)

The stock mt7925e driver cannot survive a WM without a vendor-WM
responder: runtime MCU commands time out (3 s each) and the probe
retries forever. Strategy B patches the driver to tolerate/synthesize
the post-load commands. This directory holds the three patched files
as of fw59b, extracted from the itx tree
`/home/yukari/mt7927-fire/mt7925e-win/mt76` (the local
`build/mt7925e-win` snapshot is STALE — Dec 27, pre-hooks).

## Hook inventory (all print `wm0:` warns)

| File | Function | Hook | Era |
|:--|:--|:--|:--|
| mcu.c (itx-only, NOT extracted) | `mt7925_run_firmware` | NIC_CAPA synthesized (antenna/chain 0x3, 2.4+5 GHz); CLC load skipped; fw_log skipped | fw0k–fw0n |
| init.c | `__mt7925_init_hardware` | set_eeprom **tolerated** (try, warn, ret=0); DBDC tolerated (pre-existing) | fw0m + fw59b |
| pci_mac.c | `mt7925e_mac_reset` | set_eeprom **tolerated**; set_dbdc tolerated | fw59 + fw59b |
| main.c | `__mt7925_start` | set_channel_domain + set_rts_thresh tolerated | fw59 |

mcu.c lives only on itx (its hooks predate this extraction); the file
is unchanged by fw59/fw59b.

## The fw59 regression lesson (why TOLERATE, never SKIP)

fw59's first attempt made the pci_mac.c set_eeprom site an
unconditional SKIP. Under the vendor WM that broke the flow: the efuse
never loaded → SCAN_REQ (0x20016) timed out → the probe retry-looped
and WiFi stayed down ("connected (local only)", NO-CARRIER). Recovery:
rollback to `mt7925e.ko.bak-fw58` / `mt7925-common.ko.bak-fw58`
(installed in `/lib/modules/$(uname -r)/kernel/drivers/net/wireless/
mediatek/mt76/mt7925/`) + module reload + NM restart → associated.
The TOLERATE pattern (try → warn → err=0) is correct: under the
vendor WM the calls SUCCEED (efuse loads, nothing tolerated); under
wm0 each times out once (3 s) and the probe proceeds.

## Command IDs decoded (fw59 dmesg)

| Msg | Command | Site | wm0 behavior |
|:--|:--|:--|:--|
| 0x2002d | EFUSE_CTRL | set_eeprom ×2 | timeout → tolerated |
| 0x20028 | SET_DBDC_PARMS | set_dbdc ×2 | timeout → tolerated |
| 0x20015 | SET_DOMAIN_INFO | set_channel_domain | timeout → tolerated |
| 0x20008 | BAND_CONFIG | set_rts_thresh | timeout → tolerated |
| 0x20016 | SCAN_REQ | NM scan | vendor-broken symptom only |
| 0x20001 | DEV_INFO_UPDATE | `mt7925_mcu_add_bss_info` (wait_resp=true, return ignored) | **THE REMAINING WALL**: timeout → mt76 recovery → "Loading firmware patch" reload cycle |

## fw59b status under wm0

The probe now runs the full `mt7925e_mac_reset` path end-to-end with
every WM-responder command tolerated: **phy + netdev register**
("renamed from wlan0"), then the DEV_INFO_UPDATE (0x20001) timeout in
the BSS-info sync still triggers the patch-reload cycle. Fixing that
wall needs a wed/timeout-tolerance design in the BSS-info path (next
increment) — full probe completion + ifup are then in reach.

## Build + install (on itx)

```sh
cd /home/yukari/mt7927-fire/mt7925e-win/mt76
make -C /lib/modules/$(uname -r)/build M=$PWD modules
D=/lib/modules/$(uname -r)/kernel/drivers/net/wireless/mediatek/mt76/mt7925
cp mt7925/mt7925e.ko mt7925/mt7925-common.ko $D/ && depmod -a
```
