# Bluetooth firmware container and WMT download protocol

Transcribed from the Linux Bluetooth stack (`btmtk.c`, `btmtk.h`,
`btmtkuart.c`). No vendor code reproduced.

## Firmware file

For `dev_id == 0x6639`: `mediatek/mt7927/BT_RAM_CODE_MT6639_2_%x_hdr.bin`
with `%x = (fw_ver & 0xff) + 1`; default `BT_RAM_CODE_MT6639_2_1_hdr.bin`.
The BT blob lives under `mt7927/` despite the MT6639 name.

## Container layout (little-endian, packed)

```
offset 0   btmtk_patch_header (32 B)
             u8  datetime[16]
             u8  platform[4]      ("ALPS")
             le16 hwver
             le16 swver
             le32 magicnum
offset 32  btmtk_global_desc (64 B)
             le32 patch_ver
             le32 sub_sys
             le32 feature_opt
             le32 section_num
             u8   reserved[48]
offset 96  section_map[section_num] (64 B each)
             common: le32 sectype, secoffset, secsize
             bin_info_spec (52 B):
               le32 dlAddr, dlsize, seckeyidx, alignlen,
               le32 sectype, dlmodecrctype, crc,
               le32 reserved[6]
then payloads at absolute secoffset
```

Driver validates: file ≥ 96 B, `section_num != 0`,
`96 + 64*section_num <= file_size`, and each downloaded section lies
inside the file.

## WMT transport (HCI vendor commands)

- TX opcode `0xfc6f`, payload:
  `u8 dir=1, u8 op, le16 dlen=payload_len+1, u8 flag`, then payload
  (≤ 255 total).
- RX: vendor event carrying the same 5-byte header, `op` echoed.
- `PATCH_DWNLD` event status: event `whdr.flag`: 2 DONE, 1 PROGRESS,
  other UNDONE (enum: INVALID 0, UNDONE 1, PROGRESS 2, DONE 3,
  ON_UNDONE 4, ON_DONE 5, ON_PROGRESS 6). Note this differs from the
  TX packet-position flag values (`START=1, CONTINUE=2, END=3`).
- WMT ops: `PATCH_DWNLD 0x01`, `TEST 0x02`, `WAKEUP 0x03`, `HIF 0x04`,
  `FUNC_CTRL 0x06`, `RST 0x07`, `REGISTER 0x08`, `SEMAPHORE 0x17`.
- Other HCI opcodes: `0xfc1a` set BD_ADDR, `0xfd5b` coredump trigger.

## Section download

For each section:

1. MT6639 filter: skip when `dlsize > 0` and `(dlmodecrctype & 0xff) !=
   0x01` (the combo blob carries WiFi/other sections that would hang the
   BT core).
2. Arm: WMT `PATCH_DWNLD`, flag 0, payload `{u8 0} + bin_info_spec[52]`
   (53 B). Wait event: `UNDONE` → transfer; `PROGRESS` → sleep 100 ms and
   retry (max 20); `DONE` → skip section; other → EIO.
3. Transfer section bytes in chunks ≤ 250 B via `PATCH_DWNLD` with flags
   START / CONTINUE / END.

## Real blob (2025-06-06 build, 688,341 B)

`sha256 669c5c99a0c59c85c1285d3d1b8b31915c2d31341a2244f4eddcbfd60ffbbc76`.
Header `datetime='20250606201235' platform='ALPS'`, 9 sections:

| # | dlAddr | dlsize | dlmodecrctype | filter |
|:--|:--|:--|:--|:--|
| 0 | `0xe0900000` | `0xfb00` | `0x00000101` | download |
| 1 | `0x00900000` | `0xd240` | `0x00000101` | download |
| 2 | `0xe0917800` | `0x1ffc0` | `0x00000101` | download |
| 3 | `0x0090fc00` | `0x2b540` | `0x00000101` | download |
| 4 | `0x00941000` | `0xf140` | `0x00010101` | download |
| 5 | `0x00941000` | `0xd740` | `0x00020100` | skip |
| 6 | `0x00a00000` | `0x7fc0` | `0x00800100` | skip |
| 7 | `0x00a0a000` | `0x1b380` | `0x00810100` | skip |
| 8 | 0 (metadata) | 0 | 0 | skip |

Section 8 (53 bytes) is the build id:
`t-neptune-trunk-PC_CE_NB_FALCON_FWDRV-20250606200801`. All downloaded
sections carry `keyidx = 0x01000000` (AES type, key 0). Addresses split
between `0x009xxxxx` (same neighborhood as WiFi patch section 0) and
`0xe09xxxxx`.

Newer build (2026-10-21, 573,205 B, sha `c303e8fc5d83e782…`): same
9-section layout and addresses; sizes changed; section 7 empty. The BT
image still ships inside the WiFi package's `mtkwlan.dat`.

## Recovery note

The BT core has no software-only recovery from a wedged/failed download:
FLR, port cycle, xHCI reload, rfkill, driver reload and S5 standby do not
clear it; only true power removal does. Do not experiment with the BT core
on a lab machine without a power-cycle plan.
