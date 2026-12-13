"""Procura referencias (ponteiros e jal) a um endereco dentro do EXE PS-X."""
import struct
import sys

BASE = 0x80010000
DEFAULT_EXE = r"assets\SLPS_035.53"


def main() -> None:
    path = DEFAULT_EXE
    targets = [int(x, 16) for x in sys.argv[1:]] or [0x80047920]
    data = open(path, "rb").read()
    for pat in targets:
        print(f"=== 0x{pat:08X} ===")
        # ponteiro literal
        b = struct.pack("<I", pat)
        i = data.find(b)
        n = 0
        while i != -1 and n < 10:
            va = BASE + (i - 0x800) if i >= 0x800 else None
            print(f"  ptr @file 0x{i:X}" + (f" (VA 0x{va:08X})" if va else " (header)"))
            i = data.find(b, i + 1)
            n += 1
        # jal direto
        jal = 0x0C000000 | ((pat >> 2) & 0x03FFFFFF)
        jb = struct.pack("<I", jal)
        i = data.find(jb)
        n = 0
        while i != -1 and n < 10:
            va = BASE + (i - 0x800) if i >= 0x800 else None
            print(f"  jal @file 0x{i:X}" + (f" (VA 0x{va:08X})" if va else " (header)"))
            i = data.find(jb, i + 1)
            n += 1
        # lui+addiu/ori direto
        hi = (pat >> 16) & 0xFFFF
        lo = pat & 0xFFFF
        lo_signed = lo - 0x10000 if lo >= 0x8000 else lo
        lui = 0x3C000000 | (1 << 21) | hi  # $at
        addiu = 0x24000000 | (1 << 21) | (1 << 21) | (lo_signed & 0xFFFF)
        pat2 = struct.pack("<II", lui, addiu)
        i = data.find(pat2)
        n = 0
        while i != -1 and n < 5:
            va = BASE + (i - 0x800) if i >= 0x800 else None
            print(f"  lui/addiu @file 0x{i:X}" + (f" (VA 0x{va:08X})" if va else ""))
            i = data.find(pat2, i + 1)
            n += 1


if __name__ == "__main__":
    main()
