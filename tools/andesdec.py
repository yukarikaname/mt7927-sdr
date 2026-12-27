def gv(op, pos, length):
    return (op >> pos) & ((1 << length) - 1)


def sext(v, bits):
    if v & (1 << (bits - 1)):
        v -= 1 << bits
    return v


# renode LoadExtractorWord/Byte/DoubleWord, StoreExtractorWord/DoubleWord
def load_ext_word(op):
    return (
        (gv(op, 21, 10) << 1)
        | (gv(op, 20, 1) << 11)
        | (gv(op, 17, 3) << 12)
        | (gv(op, 15, 2) << 15)
        | (gv(op, 31, 1) << 17)
    )


def load_ext_byte(op):
    return load_ext_word(op) | gv(op, 14, 1)


def store_ext_word(op):  # 18-bit imm[17:0] SBGP/SHGP
    return (
        (gv(op, 8, 4) << 1)
        | (gv(op, 25, 6) << 5)
        | (gv(op, 7, 1) << 11)
        | (gv(op, 17, 3) << 12)
        | (gv(op, 15, 2) << 15)
        | (gv(op, 31, 1) << 17)
    )


def store_ext_dword(op):  # 19-bit imm[18:2] SWGP; imm[17] at bit8, imm[18] at bit31
    return (
        (gv(op, 9, 3) << 2)
        | (gv(op, 25, 6) << 5)
        | (gv(op, 7, 1) << 11)
        | (gv(op, 17, 3) << 12)
        | (gv(op, 15, 2) << 15)
        | (gv(op, 8, 1) << 17)
        | (gv(op, 31, 1) << 18)
    )


def load_ext_dword(op):  # 19-bit imm[18:2] LWGP; imm[17] at bit21, imm[18] at bit31
    return (
        (gv(op, 22, 9) << 2)
        | (gv(op, 20, 1) << 11)
        | (gv(op, 17, 3) << 12)
        | (gv(op, 15, 2) << 15)
        | (gv(op, 21, 1) << 17)
        | (gv(op, 31, 1) << 18)
    )


REGS = [
    "zero",
    "ra",
    "sp",
    "gp",
    "tp",
    "t0",
    "t1",
    "t2",
    "s0",
    "s1",
    "a0",
    "a1",
    "a2",
    "a3",
    "a4",
    "a5",
    "a6",
    "a7",
    "s2",
    "s3",
    "s4",
    "s5",
    "s6",
    "s7",
    "s8",
    "s9",
    "s10",
    "s11",
    "t3",
    "t4",
    "t5",
    "t6",
]


def dec_custom(op):
    """Decode Andes custom instruction word. Returns (mnem, operands) or None."""
    opc = op & 0x7F
    rd = gv(op, 7, 5)
    if opc == 0x0B:  # Custom-0: LBGP/LBUGP/SBGP/ADDIGP by bits[13:12]
        f = gv(op, 12, 2)
        if f == 0b00:
            return ("LBGP", f"{REGS[rd]}, [gp{sext(load_ext_byte(op), 18):+#x}]")
        if f == 0b01:
            return ("ADDIGP", f"{REGS[rd]}, {sext(load_ext_byte(op), 18):+#x}")
        if f == 0b10:
            return ("LBUGP", f"{REGS[rd]}, [gp{sext(load_ext_byte(op), 18):+#x}]")
        if f == 0b11:
            rs2 = gv(op, 20, 5)
            return ("SBGP", f"{REGS[rs2]}, [gp{sext(store_ext_word(op), 18):+#x}]")
    if opc == 0x2B:  # Custom-1: LHGP/LHUGP/LWGP/SHGP/SWGP by bits[14:12]
        f = gv(op, 12, 3)
        if f == 0b001:
            return (
                "LHGP",
                f"{REGS[rd]}, [gp{sext(load_ext_word(op), 18) << 1 if False else sext(load_ext_word(op), 18):+#x}]",
            )
        if f == 0b101:
            return ("LHUGP", f"{REGS[rd]}, [gp{sext(load_ext_word(op), 18):+#x}]")
        if f == 0b010:
            return ("LWGP", f"{REGS[rd]}, [gp{sext(load_ext_dword(op), 19):+#x}]")
        if f == 0b000:
            rs2 = gv(op, 20, 5)
            return ("SHGP", f"{REGS[rs2]}, [gp{sext(store_ext_word(op), 18):+#x}]")
        if f == 0b100:
            rs2 = gv(op, 20, 5)
            return ("SWGP", f"{REGS[rs2]}, [gp{sext(store_ext_dword(op), 19):+#x}]")
    return None
