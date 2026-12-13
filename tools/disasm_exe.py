"""Disassembly rapido de funcoes do EXE (PS-X EXE) para diagnostico.

Uso:
  python tools/disasm_exe.py 0x8002C12C [n_instr] [arquivo]
"""
import struct
import sys

from capstone import Cs, CS_ARCH_MIPS, CS_MODE_MIPS32, CS_MODE_LITTLE_ENDIAN

BASE = 0x80010000
DEFAULT_EXE = r"assets\SLPS_035.53"


def main() -> None:
    va = int(sys.argv[1], 16) if len(sys.argv) > 1 else 0x8002C12C
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 48
    path = sys.argv[3] if len(sys.argv) > 3 else DEFAULT_EXE

    data = open(path, "rb").read()
    hdr_size = 0x800
    off = hdr_size + (va - BASE)
    if off < hdr_size or off >= len(data):
        raise SystemExit(f"VA 0x{va:08X} fora do EXE")

    code = data[off:off + n * 4]
    md = Cs(CS_ARCH_MIPS, CS_MODE_MIPS32 | CS_MODE_LITTLE_ENDIAN)
    md.detail = False
    for ins in md.disasm(code, va):
        raw = struct.unpack_from("<I", code, ins.address - va)[0]
        print(f"0x{ins.address:08X}: {raw:08X}  {ins.mnemonic:<7} {ins.op_str}")


if __name__ == "__main__":
    main()
