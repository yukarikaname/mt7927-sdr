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
| mcu.c | `mt7925_run_firmware` | **wm0-firmware only (fw72)**: NIC_CAPA synthesized (antenna/chain 0x3, 2.4+5 GHz); CLC load skipped; fw_log skipped. Vendor WM takes the stock NIC_CAPA → CLC → fw_log path (gate on `wiphy->fw_version` prefix `___wm`) | fw0k–fw0n + fw72 |
| mcu.c | `mt7925_mcu_parse_response` | **fw60: the reset-skip list** — on a response timeout, EFUSE_CTRL / SET_DBDC_PARMS / SET_DOMAIN_INFO / BAND_CONFIG / DEV_INFO_UPDATE / BSS_INFO_UPDATE / SCAN_REQ return -ETIMEDOUT WITHOUT `mt792x_reset` (the reset_work → fw-reload cycle that made every wm0 fire loop); everything else still resets (genuine-hang safety net) | fw60 |
| init.c | `__mt7925_init_hardware` | set_eeprom **tolerated** (try, warn, ret=0); DBDC tolerated (pre-existing) | fw0m + fw59b |
| pci_mac.c | `mt7925e_mac_reset` | set_eeprom **tolerated**; set_dbdc tolerated | fw59 + fw59b |
| main.c | `mt7925_start` (`__mt7925_start`) | set_channel_domain + set_rts_thresh tolerated | fw59 |

**fw60 result**: the reload cycle is GONE — the wm0 probe runs the
full mac_reset path and registers phy + netdev with no patch-reload
spam. ifup remains blocked (the BSS/channel command set beyond the
tolerance list — next increment).

**fw60 recovery lesson**: the reload loop used to BE the recovery
mechanism (each cycle re-read the firmware files, so after
`diskless_load unload` the next cycle loaded the vendor WM). With the
loop killed, the restore's `modprobe mt7925e` is a NO-OP while the
fire's module is loaded — wm0 kept running and the system stayed
disconnected ("connected (local only)", random MAC, repeating
set_channel_domain timeouts). Fix: fire restores must rmmod the
module chain BEFORE the restore modprobe (fw59.sh updated). Manual
recovery = the same rmmod/modprobe cycle + NM restart.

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

| mcu.c | `mt7925_mcu_parse_response` | **fw61e: the skip list grown to 14** — + STA_REC_UPDATE, EDCA_UPDATE, TXPOWER, SET_POWER_LIMIT, POWER_CTRL, HIF_CTRL, RX_HDR_TRANS; plus the **`wm0_diag` module param** (0644, default 0): diagnostic mode skips the reset for ALL timeouts (the timeout log = enumeration) | fw60 + fw61 |
| main.c | `mt7925_add_interface` | **fw61d: `mt7925_mac_link_bss_add` failure tolerated** (warn + ret=0) — the ftrace-located ifup killer (add_interface → bss_add → DEV_INFO_UPDATE timeout → open failed) | fw61d |

**fw61c locator technique**: ftrace `function_graph` + `funcgraph-retval`
(filter `mt7925*`) pinned the -110 exactly: `mt7925_start` returned 0
(tolerated commands), then `mt7925_add_interface → mt7925_mac_link_bss_add
→ parse_response ret=-110` failed the open. 49 trace lines, zero rebuilds.

## Status under wm0 (fw61e)

**ifup works.** Production mode (wm0_diag=0, the 14-command skip list):
probe completes → phy + netdev register → `ip link set up` reaches
**netdev UP** (NO-CARRIER — the radio stays dead until a WM responder
exists) in ~21 s (five 3 s command timeouts, all skipped-reset), with
**zero reload cycles**. fw61d proved the same under diag=1; fw61e
proved the production configuration. The command surface the ifup path
needs from a WM responder (the FW-1 spec, enumerated): DEV_INFO_UPDATE,
BSS_INFO_UPDATE, EDCA_UPDATE, BAND_CONFIG (×2), SET_DOMAIN_INFO,
SET_DBDC_PARMS, EFUSE_CTRL (+ the call-site tolerated: NIC_CAPA, CLC,
fw_log, set_eeprom, set_rts_thresh, add_bss_info).

The probe runs the full `mt7925e_mac_reset` path end-to-end with
every WM-responder command tolerated AND the reset-skip list holding
the timeout → reset_work → reload chain: **phy + netdev register, no
reload cycles** (fw60), and ifup reaches **netdev UP** (fw61d/e).

## fw72: vendor-mode gate for the synthesized path (2026-12-30)

The original `mt7925_run_firmware` hook ran the synthesized NIC_CAPA /
CLC-skip / fw-log-skip block **unconditionally** after
`mt792x_load_firmware`. With the vendor WM loaded (restored `.xz`) that
still forced dual-band 2.4+5 GHz (`has_6ghz` never set), skipped CLC,
and produced `Invalid MAC address, using random address` — the lab card
had no 6 GHz band in `iw phy` (only Band 1/2; regdb already allowed
5925–7125 MHz).

Fix: branch on the loaded RAM image's trailer `fw_ver`, exposed by
`mt76_connac2_load_ram` in `wiphy->fw_version`:

- open wm0 stub trailer = `___wm00000…` → prefix `___wm` → synthesized
  dual-band path (unchanged wm0 behavior);
- vendor trailer = `____000000…` → stock path:
  `mt7925_mcu_get_nic_capability` → `mt7925_load_clc` → `set MCU_RUNNING`
  → `mt7925_mcu_fw_log_2_host`.

Verified on itx with vendor firmware restored: no `wm0:` warns in
dmesg, real NIC_CAP MAC, **Band 4 present with 50 6 GHz channels**
(6015–7115 MHz, US 12 dBm no-IR), and the 5 GHz link reconnected.

## Build + install (on itx)

```sh
cd /home/yukari/mt7927-fire/mt7925e-win/mt76
make -C /lib/modules/$(uname -r)/build M=$PWD modules
D=/lib/modules/$(uname -r)/kernel/drivers/net/wireless/mediatek/mt76/mt7925
cp mt7925/mt7925e.ko mt7925/mt7925-common.ko $D/ && depmod -a
```
