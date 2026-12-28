#!/usr/bin/env python3
"""lab-host bridge — run commands on the lab machine via paramiko.

WHY: macOS Directory Services lookup for uid 501 is broken (opendirectoryd
eServerError) which kills the system ssh binary ("No user exists for uid 501"
before it even connects) and sudo. paramiko does no local user lookup, so it
keeps lab fire/test operations alive until the Mac is rebooted.

Connection settings come from the environment, with gitignored local
fallback files in the repo root (never committed):

    LAB_HOST       lab machine address      (fallback: .lab_host)
    LAB_USER       lab machine user         (fallback: .lab_user, else $USER)
    LAB_SUDO_PW    sudo password, --sudo    (fallback: .lab_sudo_pw; required
                                             for --sudo, no default)

Usage (use the lab venv while macOS Directory Services lookup is down; see
daemon/README.md for the SDR-side workflow):
    ~/.local/share/mt7927-sdr/venv-lab/bin/python tools/lab_exec.py 'uname -r'
    ~/.local/share/mt7927-sdr/venv-lab/bin/python tools/lab_exec.py --sudo 'rmmod mt7925e'
    ~/.local/share/mt7927-sdr/venv-lab/bin/python tools/lab_exec.py --put local.bin '$HOME/mt7927-fire/'
    ~/.local/share/mt7927-sdr/venv-lab/bin/python tools/lab_exec.py --get '$HOME/mt7927-fire/log.txt' log.txt

Venv: ~/.local/share/mt7927-sdr/venv-lab (paramiko 5.1.0; wheels cached in
~/.local/share/mt7927-sdr/wheels — built offline via IP-pinned curl while DNS
was broken). Key: ~/.ssh/id_ed25519 (same key the system ssh used).
"""

from __future__ import annotations

import argparse
import getpass
import os
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def _local(name: str) -> str:
    """Gitignored local fallback file <repo>/.lab_<name> (never committed)."""
    try:
        return (REPO / f".lab_{name}").read_text().strip()
    except OSError:
        return ""


HOST = os.environ.get("LAB_HOST", "") or _local("host")
USER = os.environ.get("LAB_USER", "") or _local("user") or getpass.getuser()
KEY = Path.home() / ".ssh" / "id_ed25519"
SUDO_PW = os.environ.get("LAB_SUDO_PW", "") or _local("sudo_pw")


def connect():
    import paramiko

    cli = paramiko.SSHClient()
    cli.load_system_host_keys()
    cli.set_missing_host_key_policy(paramiko.AutoAddPolicy())
    cli.connect(
        HOST,
        username=USER,
        key_filename=str(KEY),
        timeout=8,
        allow_agent=False,
        look_for_keys=False,
    )
    return cli


def wrap(cmd: str, sudo: bool) -> str:
    if sudo:
        return f"echo {SUDO_PW} | sudo -S -p '' bash -c {shquote(cmd)}"
    return cmd


def shquote(s: str) -> str:
    return "'" + s.replace("'", "'\\''") + "'"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("args", nargs="*")
    ap.add_argument("--sudo", action="store_true")
    ap.add_argument("--put", nargs=2, metavar=("LOCAL", "REMOTE"))
    ap.add_argument("--get", nargs=2, metavar=("REMOTE", "LOCAL"))
    ap.add_argument("--timeout", type=float, default=120.0)
    a = ap.parse_args()
    if not a.args and not a.put and not a.get:
        ap.error("need a command, --put, or --get")
    if not HOST:
        ap.error("LAB_HOST not set (env or .lab_host file)")
    if a.sudo and not SUDO_PW:
        ap.error("LAB_SUDO_PW not set (env or .lab_sudo_pw file); --sudo needs it")

    cli = connect()
    try:
        rh = None
        if a.put or a.get:
            # SFTP paths are REMOTE: resolve $HOME / ~ against the remote
            # home (a local expandvars would use the Mac's home).
            _, ho, _ = cli.exec_command("echo $HOME", timeout=8)
            rh = ho.read().decode().strip() or "/"

        def rpath(p: str) -> str:
            if p.startswith("$HOME"):
                return rh + p[len("$HOME") :]
            if p.startswith("~"):
                return rh + p[1:]
            return p

        if a.put:
            src, dst = a.put
            dst = rpath(dst)
            sftp = cli.open_sftp()
            sftp.put(src, dst)
            sftp.close()
            print(f"put {src} -> {HOST}:{dst} OK")
            return 0
        if a.get:
            src, dst = a.get
            src = rpath(src)
            sftp = cli.open_sftp()
            sftp.get(src, dst)
            sftp.close()
            print(f"get {HOST}:{src} -> {dst} OK")
            return 0
        cmd = wrap(" ".join(a.args), a.sudo)
        _, stdout, stderr = cli.exec_command(cmd, timeout=a.timeout)
        out, err = (
            stdout.read().decode(errors="replace"),
            stderr.read().decode(errors="replace"),
        )
        rc = stdout.channel.recv_exit_status()
        if out:
            sys.stdout.write(out)
        if err:
            sys.stderr.write(err)
        return rc
    finally:
        cli.close()


if __name__ == "__main__":
    raise SystemExit(main())
