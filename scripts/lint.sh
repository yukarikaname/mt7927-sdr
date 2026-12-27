#!/bin/sh
# Single-entry lint/format/test gate for mt7927-sdr.
# Run before every commit (scripts/install-hooks.sh wires it into
# .git/hooks/pre-commit).
set -u
cd "$(dirname "$0")/.." || exit 1
status=0
# Prefer the rustup toolchain shims over a system/Homebrew cargo (whose
# rustc lacks the riscv32imac rust-std, breaking the no_std build).
if [ -x "$HOME/.cargo/bin/cargo" ]; then PATH="$HOME/.cargo/bin:$PATH"; fi
export PATH

if [ -f pump-fw/Cargo.toml ]; then
    echo "== rust: fmt check =="
    (cd pump-fw && cargo fmt --check) || status=1

    echo "== rust: clippy (-D warnings) =="
    # Capture the FIRST run's output: a retry after a failure hits the
    # compile cache and prints nothing, hiding the real diagnostics
    # (this cost a CI round-trip when a newer clippy added a lint).
    if ! out=$(cd pump-fw && cargo clippy -- -D warnings 2>&1); then
        echo "clippy failed (pump-fw):"
        printf '%s\n' "$out" | tail -40
        status=1
    fi
fi

if [ -f firmware/proto/Cargo.toml ]; then
    echo "== rust: firmware/proto (fmt + clippy + test) =="
    (cd firmware/proto && cargo fmt --check) || status=1
    if ! out=$(cd firmware/proto && cargo clippy -- -D warnings 2>&1); then
        echo "clippy failed (firmware/proto):"
        printf '%s\n' "$out" | tail -40
        status=1
    fi
    if ! out=$(cd firmware/proto && cargo test 2>&1); then
        echo "tests failed (firmware/proto):"
        printf '%s\n' "$out" | tail -40
        status=1
    fi
fi

if [ -f firmware/wm0/Cargo.toml ]; then
    echo "== rust: firmware/wm0 (fmt + clippy, riscv32imac) =="
    (cd firmware/wm0 && cargo fmt --check) || status=1
    if ! out=$(cd firmware/wm0 && cargo clippy -- -D warnings 2>&1); then
        echo "clippy failed (firmware/wm0):"
        printf '%s\n' "$out" | tail -40
        status=1
    fi
fi

echo "== python: ruff check tools/ =="
if command -v ruff >/dev/null 2>&1; then
    ruff check tools/ || status=1
    echo "== python: ruff format --check tools/ =="
    ruff format --check tools/ || {
        echo "(run: ruff format tools/)"
        status=1
    }
else
    echo "ruff not found — skipping (brew install ruff)"
fi

echo "== kernel module =="
echo "kernel/mt7927-rawbar follows Linux kernel coding style (no local"
echo "clang-format gate). Verify by building on the deck:"
echo "  make -C /lib/modules/\$(uname -r)/build M=\$PWD modules"

echo
if [ "$status" -eq 0 ]; then
    echo "LINT PASS"
else
    echo "LINT FAIL"
fi
exit "$status"
