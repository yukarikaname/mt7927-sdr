#!/usr/bin/env python3
"""Linear disassembler for the MT6639 ROM (AndeStar V5 / RISC-V mixed).

Decodes standard RISC-V (32/16-bit via capstone) plus the Andes custom
opcode families used by the MT6639 ROM:
  Custom-0 (0x0b): LBGP/LBUGP/SBGP/ADDIGP   (GP-relative, 18-bit imm)
  Custom-1 (0x2b): LHGP/LHUGP/LWGP/SHGP/SWGP (GP-relative)
  Custom-2 (0x5b): BBC/BBS/BEQC/BNEC/BFOS/BFOZ/LEA.* (Ghidra decodes these;
                   this tool passes them to a fallback annotation)
16-bit instructions decode via capstone's RISC-V C extension
(CS_MODE_RISCVC) — most formerly-"codense" halves are ordinary compressed
instructions (c.li/c.mv/c.lw/c.sw/...). The genuine Andes EXEC.IT
(XAndesCoDense, quadrant-0 funct3=4) fetches a 32-bit instruction from the
UITB table (user CSR 0x800, 1024 entries, index imm[11:2]) and is labelled
"EXEC.IT uitb[...]"; its exact imm scrambling is not yet resolved against a
live UITB dump. NOTE: Ghidra 12.2 mislabels many Custom-1 GP loads as
"saes32.*" — this tool decodes them correctly (see andesdec.py for the
bit patterns, from renode's Andes_AndeStarV5Extension.cs).

Usage: rom_disasm.py <rom.bin> <start_hex> <end_hex> [--gp=0x2212800] [--base=0x800000]
"""

import argparse
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from andesdec import (
    gv,
    sext,
    load_ext_byte,
    load_ext_word,
    load_ext_dword,
    store_ext_word,
    store_ext_dword,
    REGS,
)

try:
    from capstone import Cs, CS_ARCH_RISCV, CS_MODE_RISCV32, CS_MODE_RISCVC
except ImportError:
    Cs = None


def dec_custom0(w):
    f = gv(w, 12, 2)
    rd = gv(w, 7, 5)
    if f in (0, 2):
        imm = sext(load_ext_byte(w), 18)
        mn = "lbgp" if f == 0 else "lbugp"
        return f"{mn} {REGS[rd]}, [gp{imm:+#x}]"
    if f == 1:
        imm = sext(load_ext_byte(w), 18)
        return f"addigp {REGS[rd]}, {imm:#x}"
    rs2 = gv(w, 20, 5)
    imm = sext(load_ext_byte(w), 18)
    return f"sbgp {REGS[rs2]}, [gp{imm:+#x}]"


def dec_custom1(w):
    f3 = gv(w, 12, 3)
    rd = gv(w, 7, 5)
    rs2 = gv(w, 20, 5)
    if f3 == 0b001:
        off = sext(load_ext_word(w), 18) * 2
        return f"lhgp {REGS[rd]}, [gp{off:+#x}]"
    if f3 == 0b101:
        off = sext(load_ext_word(w), 18) * 2
        return f"lhugp {REGS[rd]}, [gp{off:+#x}]"
    if f3 == 0b010:
        off = sext(load_ext_dword(w), 19)
        return f"lwgp {REGS[rd]}, [gp{off:+#x}]"
    if f3 == 0b000:
        off = sext(store_ext_word(w), 18) * 2
        return f"shgp {REGS[rs2]}, [gp{off:+#x}]"
    if f3 == 0b100:
        off = sext(store_ext_dword(w), 19)
        return f"swgp {REGS[rs2]}, [gp{off:+#x}]"
    return f"cust1? {w:08x}"


def dec_custom2(w, pc):
    f3 = gv(w, 12, 3)
    off = (gv(w, 31, 1) << 10) | (gv(w, 25, 5) << 5) | (gv(w, 8, 4) << 1)
    off = sext(off, 11)
    tgt = pc + off
    if gv(w, 30, 1) == 0 and f3 == 0b111:
        return f"bbc {REGS[gv(w, 15, 5)]}, #{gv(w, 20, 5)}, {tgt:#x}"
    if gv(w, 30, 1) == 1 and f3 == 0b111:
        return f"bbs {REGS[gv(w, 15, 5)]}, #{gv(w, 20, 5)}, {tgt:#x}"
    if f3 == 0b101:
        c = (gv(w, 30, 1) << 6) | (gv(w, 7, 1) << 5) | gv(w, 20, 5)
        return f"beqc {REGS[gv(w, 15, 5)]}, #{c:#x}, {tgt:#x}"
    if f3 == 0b110:
        c = (gv(w, 30, 1) << 6) | (gv(w, 7, 1) << 5) | gv(w, 20, 5)
        return f"bnec {REGS[gv(w, 15, 5)]}, #{c:#x}, {tgt:#x}"
    if gv(w, 31, 1) == 0 and f3 in (0b011, 0b010):
        mn = "bfos" if f3 == 0b011 else "bfoz"
        return (
            f"{mn} {REGS[gv(w, 7, 5)]},{REGS[gv(w, 15, 5)]},"
            f" #{gv(w, 26, 5)},#{gv(w, 20, 5)}"
        )
    if gv(w, 25, 7) in (0b0000101, 0b0000110, 0b0000111):
        sh = {0b0000101: 1, 0b0000110: 2, 0b0000111: 3}[gv(w, 25, 7)]
        mn = {1: "lea.h", 2: "lea.w", 3: "lea.d"}[sh]
        return f"{mn} {REGS[gv(w, 7, 5)]}, {REGS[gv(w, 15, 5)]}, {REGS[gv(w, 20, 5)]}<<{sh}"
    return f"cust2? {w:08x}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("rom")
    ap.add_argument("start", type=lambda x: int(x, 0))
    ap.add_argument("end", type=lambda x: int(x, 0))
    ap.add_argument("--gp", type=lambda x: int(x, 0), default=0x2212800)
    ap.add_argument("--base", type=lambda x: int(x, 0), default=0x800000)
    a = ap.parse_args()
    d = Path(a.rom).read_bytes()
    B = a.base
    md = Cs(CS_ARCH_RISCV, CS_MODE_RISCV32 | CS_MODE_RISCVC) if Cs else None
    pc = a.start
    while pc < a.end:
        off = pc - B
        if off < 0 or off + 4 > len(d):
            break
        hw = struct.unpack_from("<H", d, off)[0]
        raw = d[off : off + 4]
        if (hw & 3) == 3:
            w = struct.unpack_from("<I", d, off)[0]
            opc = w & 0x7F
            if opc == 0x0B:
                txt = dec_custom0(w)
            elif opc == 0x2B:
                txt = dec_custom1(w)
            elif opc == 0x5B:
                txt = dec_custom2(w, pc)
            elif md:
                ins = next(md.disasm(struct.pack("<I", w), pc, 1), None)
                txt = f"{ins.mnemonic} {ins.op_str}" if ins else f"??? {w:08x}"
            else:
                txt = f"??? {w:08x}"
            print(f"{pc:08x}: {raw[:4].hex()} {txt}")
            pc += 4
        else:
            # 16-bit (compressed quadrant 0/1/2, hw&3 != 3).
            #
            # quadrant 0 / funct3=4 (bits[15:13]=100, bits[1:0]=00) is Andes
            # EXEC.IT (XAndesCoDense): fetch a 32-bit instruction from the UITB
            # instruction table (user CSR 0x800, 1024 entries) at index imm[11:2]
            # and execute it. This is what the earlier "codense/??" annotations
            # mostly were. The spec's format table scrambles imm[11:2] across
            # bits[12:2]; the exact bit placement is not yet resolved against a
            # live UITB dump, so we print the raw bits[12:2] index field.
            if (hw & 3) == 0 and ((hw >> 13) & 7) == 4:
                idx = (hw >> 2) & 0x7FF  # bits[12:2] = imm[11:2] region
                txt = f"EXEC.IT uitb[{idx:#05x}] raw={hw:04x}"
            elif md:
                ins = next(md.disasm(struct.pack("<H", hw), pc, 1), None)
                txt = (
                    f"{ins.mnemonic} {ins.op_str}"
                    if ins and ins.mnemonic != "illegal"
                    else f"codense/?? {hw:04x}"
                )
            else:
                txt = f"c?? {hw:04x}"
            print(f"{pc:08x}: {raw[:2].hex()} {txt}")
            pc += 2


if __name__ == "__main__":
    main()
