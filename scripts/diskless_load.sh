#!/bin/sh
# =============================================================================
# diskless_load.sh v2 — RAM-only firmware injection that SURVIVES driver
# firmware reloads (lab host).
#
# Usage:
#   sudo diskless_load.sh <image.bin>          # patch mode (system-wide overlay)
#   sudo diskless_load.sh ram <image.bin>      # RAM mode: inject the RAM-code
#                                              # image (WIFI_RAM_CODE_MT6639_2_1.bin)
#                                              # only; the patch stays vendor .xz
#   sudo diskless_load.sh unload               # remove overlay, vendor back
#
# WHY v2 (exp248/249/250 lesson): the v1 namespace-scoped overlay vanished
# when the loader's namespace exited — so any driver-initiated firmware
# RELOAD (the 0x20008/0x20016 timeout -> "Loading firmware patch" recovery
# cycles this machine does routinely) re-read the VENDOR .xz and swapped
# our stub out mid-session. v2 keeps a SYSTEM-WIDE overlay for the session:
#   1. tmpfs (RAM) holds the overlay upperdir with our image as the plain
#      patch filename;
#   2. overlayfs (lowerdir = the real vendor dir, resolved BEFORE any of
#      our mounts) is mounted at a staging dir;
#   3. a bind mount presents the merged view AT the vendor path — every
#      reader (including recovery reloads) sees our plain .bin first (the
#      firmware loader prefers the exact plain name over .xz);
#   4. the vendor directory ON DISK is never written — upperdir is RAM;
#      `unload` (or the fire script's trap) removes the mounts and the
#      vendor dir reappears byte-pristine.
# Crash caveat: a hard crash can leave the mounts dangling (vendor dir
# hidden until `umount -l`); the fire scripts trap-exit through `unload`.
# =============================================================================
set -eu
FWDIR=/lib/firmware/mediatek/mt7927
NAME=WIFI_MT6639_PATCH_MCU_2_1_hdr.bin
RAMNAME=WIFI_RAM_CODE_MT6639_2_1.bin
RAMDIR=/run/mt7927-fw
# vendor .xz sha prefixes (verify-after-fire invariants)
PATCH_XZ_SHA=9b91e06ed7d48864
RAM_XZ_SHA=ac867fa2661dbf83

if [ "${1:-}" = "unload" ]; then
    umount $FWDIR 2>/dev/null || true          # the bind at the vendor path
    umount $RAMDIR/merged 2>/dev/null || true  # the overlay staging
    umount $RAMDIR 2>/dev/null || true         # the tmpfs
    rm -rf $RAMDIR
    echo "diskless_load: unloaded — vendor dir restored:"
    ls $FWDIR/ | grep -c "^$NAME\$" | xargs -I{} echo "  plain-patch count: {} (expect 0)"
    ls $FWDIR/ | grep -c "^$RAMNAME\$" | xargs -I{} echo "  plain-ram count: {} (expect 0)"
    sha256sum $FWDIR/$NAME.xz 2>/dev/null | cut -c1-16 | xargs -I{} echo "  patch.xz sha: {} (expect $PATCH_XZ_SHA)"
    sha256sum $FWDIR/$RAMNAME.xz 2>/dev/null | cut -c1-16 | xargs -I{} echo "  ram.xz sha: {} (expect $RAM_XZ_SHA)"
    exit 0
fi

MODE=patch
if [ "${1:-}" = "ram" ]; then
    MODE=ram
    shift
fi

IMG="$1"
[ -f "$IMG" ] || { echo "diskless_load: no image at $IMG" >&2; exit 1; }
if [ "$MODE" = "ram" ]; then
    NAME=$RAMNAME
    XZSHA_EXPECT=$RAM_XZ_SHA
else
    XZSHA_EXPECT=$PATCH_XZ_SHA
fi
IMG_SHA=$(sha256sum "$IMG" | cut -c1-16)
echo "diskless_load: [$MODE] injecting $IMG ($IMG_SHA) via system-wide RAM overlay"

# idempotent: clear any stale mounts from a previous crashed run
umount $FWDIR 2>/dev/null || true
umount $RAMDIR/merged 2>/dev/null || true
umount $RAMDIR 2>/dev/null || true
rm -rf $RAMDIR

mkdir -p $RAMDIR
mount -t tmpfs -o size=8M tmpfs $RAMDIR
# subdirs AFTER the tmpfs mount (mkdir before would be shadowed by it)
mkdir -p $RAMDIR/upper $RAMDIR/work $RAMDIR/merged
cp "$IMG" $RAMDIR/upper/$NAME
# lowerdir = the REAL vendor dir (resolved before our mounts exist)
mount -t overlay overlay \
    -o lowerdir=$FWDIR,upperdir=$RAMDIR/upper,workdir=$RAMDIR/work \
    $RAMDIR/merged
# present the merged view at the vendor path (system-wide, survives reloads)
mount --bind $RAMDIR/merged $FWDIR

# sanity: the vendor path must now show OUR image as the plain file,
# plus the vendor .xz untouched underneath
MERGED=$(sha256sum $FWDIR/$NAME | cut -c1-16)
XZSHA=$(sha256sum $FWDIR/$NAME.xz | cut -c1-16)
[ "$MERGED" = "$IMG_SHA" ] || { echo "overlay verify FAILED ($MERGED)" >&2; exit 2; }
[ "$XZSHA" = "$XZSHA_EXPECT" ] || { echo "vendor .xz sha CHANGED ($XZSHA)!" >&2; exit 3; }
echo "  overlay OK: plain $NAME = $MERGED (RAM); .xz = $XZSHA (untouched)"