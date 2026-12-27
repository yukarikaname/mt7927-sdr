#!/bin/sh
# Build the capture pump firmware (clean-room RISC-V op-table interpreter)
# and emit the raw blob for tools/build_patch_image2.py.
#
# Usage: build-pump-fw.sh [ret|halt] [poll_timeout]
#   ret (default):  the pump restores caller context and returns a0=0; the
#                   vendor WM keeps running and re-enters on later dispatches.
#   halt:           the pump spins forever after the ops (host collects
#                   evidence, then power-cycles).
#   poll_timeout:   OP_POLL spin budget override.
#
# Output: build/probe/pump-fw/pump-fw.bin (raw blob; build_patch_image2.py
#   picks it up from there).
set -eu
cd "$(dirname "$0")/.."
ROOT=$(pwd)
# Prefer the rustup toolchain shims over a system/Homebrew cargo (whose
# rustc lacks the riscv32imac rust-std, breaking the no_std build).
if [ -x "$HOME/.cargo/bin/cargo" ]; then PATH="$HOME/.cargo/bin:$PATH"; fi
export PATH

MODE=${1:-ret}
POLL_TO=${2:-}
MULTI=${3:-}
case "$MODE" in ret|halt) ;; *) echo "mode must be ret or halt"; exit 1 ;; esac
case "$MULTI" in
    ""|taps|rate|modes|dense|dtaps|densewarm|mt7922ish|priming2|\
    timing|timing2|timing2s|mbtest|mbtest2) ;;
    *)
        echo "3rd arg: empty, taps, rate, modes, dense, dtaps, densewarm,"
        echo "         mt7922ish, priming2, timing, timing2, timing2s,"
        echo "         mbtest or mbtest2"
        exit 1 ;;
esac

MULTI_FLAG=""
if [ -n "$MULTI" ]; then MULTI_FLAG="--multi $MULTI"; fi
echo "== emit ops blob (mode $MODE, poll_timeout ${POLL_TO:-default}, multi=${MULTI:-single}) =="
if [ -n "$POLL_TO" ]; then
    python3 tools/pump_ops.py --emit-blob --mode "$MODE" --poll-timeout "$POLL_TO" $MULTI_FLAG
else
    python3 tools/pump_ops.py --emit-blob --mode "$MODE" $MULTI_FLAG
fi

OUTDIR="$ROOT/build/probe/pump-fw"
mkdir -p "$OUTDIR"

echo "== cargo build (riscv32imac) =="
cd pump-fw
# DO NOT pipe cargo's output through tail without capturing the exit code
# (stale-ELF incident lesson).
if ! BUILD_OUT=$(cargo build --release 2>&1); then
    echo "$BUILD_OUT" | tail -15
    echo "cargo build FAILED — aborting"
    exit 1
fi
echo "$BUILD_OUT" | tail -2

ELF=target/riscv32imac-unknown-none-elf/release/pump-fw
[ -f "$ELF" ] || { echo "ELF missing"; exit 1; }
# Stale-target guard: sources newer than ELF after build?!
if [ -n "$(find src Cargo.toml ../tools/pump_ops.py -newer "$ELF" 2>/dev/null | head -1)" ]; then
    echo "stale-target guard: sources newer than ELF after build?!"
    exit 1
fi

SYSROOT=$(rustc --print sysroot)
HOST=$(rustc -vV | sed -n 's/^host: //p')
OBJCOPY="$SYSROOT/lib/rustlib/$HOST/bin/llvm-objcopy"
[ -x "$OBJCOPY" ] || { echo "llvm-objcopy missing (rustup component add llvm-tools-preview)"; exit 1; }

"$OBJCOPY" -O binary "$ELF" "$OUTDIR/pump-fw.bin"
SIZE=$(stat -f%z "$OUTDIR/pump-fw.bin" 2>/dev/null || stat -c%s "$OUTDIR/pump-fw.bin")
echo "== raw blob: $SIZE bytes (ULM gap budget 0xa480 = 42112, minus 4 comp word) =="
[ "$SIZE" -le 42108 ] || { echo "BLOB TOO BIG for the ULM gap"; exit 1; }

echo "== ELF sanity (entry + symbols) =="
NM="$SYSROOT/lib/rustlib/$HOST/bin/llvm-nm"
[ -x "$NM" ] && "$NM" "$ELF" | grep -E " (T|t) (_start|pump_run|pump_trap)$" || true
echo "done: $OUTDIR/pump-fw.bin"
