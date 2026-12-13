#!/usr/bin/env python3
"""
psx_map.py - Analise estatica rapida de um PS-X EXE (MIPS R3000A).

Requer: pip install capstone
Uso:
    python tools/psx_map.py assets/SLPS_035.53
    python tools/psx_map.py assets/SLPS_035.53 --strings
    python tools/psx_map.py assets/SLPS_035.53 --json mapa.json

O script nao tenta ser um decompilador. Ele levanta o mapa inicial:
  - header do PS-X EXE e mapa de memoria
  - stubs de BIOS (A0/B0/C0) e quantas vezes cada funcao e chamada
  - referencias a strings e a enderecos-chave
  - alvos de jal fora do texto (candidatos a overlay)
"""
from __future__ import annotations

import argparse
import json
import os
import re
import struct
from collections import Counter

try:
    from capstone import Cs, CS_ARCH_MIPS, CS_MODE_MIPS32, CS_MODE_LITTLE_ENDIAN
except ImportError:  # pragma: no cover
    Cs = None


BIOS_NAMES = {
    ("A", 0x00): "open", ("A", 0x01): "lseek", ("A", 0x02): "read", ("A", 0x03): "write",
    ("A", 0x04): "close", ("A", 0x05): "ioctl", ("A", 0x07): "isatty",
    ("A", 0x39): "InitHeap", ("A", 0x41): "LoadTest", ("A", 0x42): "Load",
    ("A", 0x43): "Exec", ("A", 0x44): "FlushCache", ("A", 0x49): "GPU_cw",
    ("A", 0x51): "LoadExec", ("A", 0x55): "_bu_init", ("A", 0x70): "_bu_init",
    ("A", 0x56): "_96_remove", ("A", 0x72): "_96_remove",
    ("A", 0xAB): "_card_info", ("A", 0xAC): "_card_load",
    ("B", 0x07): "DeliverEvent", ("B", 0x08): "OpenEvent", ("B", 0x09): "CloseEvent",
    ("B", 0x0A): "WaitEvent", ("B", 0x0B): "TestEvent", ("B", 0x0C): "EnableEvent",
    ("B", 0x0D): "DisableEvent", ("B", 0x0E): "OpenTh",
    ("B", 0x12): "InitPAD2", ("B", 0x13): "StartPAD2", ("B", 0x15): "PAD_init2",
    ("B", 0x17): "ReturnFromException", ("B", 0x18): "ResetEntryInt",
    ("B", 0x19): "HookEntryInt",
    ("B", 0x20): "UnDeliverEvent",
    ("B", 0x32): "open", ("B", 0x33): "lseek", ("B", 0x34): "read", ("B", 0x35): "write",
    ("B", 0x36): "close", ("B", 0x37): "ioctl",
    ("B", 0x42): "firstfile2", ("B", 0x43): "nextfile",
    ("B", 0x4A): "InitCARD2", ("B", 0x4B): "StartCARD2", ("B", 0x4C): "StopCARD2",
    ("B", 0x4E): "_card_write", ("B", 0x4F): "_card_read", ("B", 0x50): "_new_card",
    ("B", 0x5B): "ChangeClearPAD", ("B", 0x5C): "_card_status", ("B", 0x5D): "_card_wait",
    ("C", 0x02): "SysEnqIntRP", ("C", 0x03): "SysDeqIntRP", ("C", 0x0A): "ChangeClearRCnt",
}


class Exe:
    def __init__(self, path: str):
        self.path = path
        self.raw = open(path, "rb").read()
        if self.raw[:8] != b"PS-X EXE":
            raise ValueError("nao e um PS-X EXE")
        self.entry = self.u32(0x10)
        self.gp = self.u32(0x14)
        self.load_addr = self.u32(0x18)
        self.text_size = self.u32(0x1C)
        self.memfill_addr = self.u32(0x28)
        self.memfill_size = self.u32(0x2C)
        self.stack_base = self.u32(0x30)
        self.stack_offset = self.u32(0x34)
        self.payload = self.raw[0x800:0x800 + self.text_size]
        self.insns = {}

    def u32(self, off: int) -> int:
        return struct.unpack_from("<I", self.raw, off)[0]

    def disassemble(self):
        if Cs is None:
            raise RuntimeError("instale capstone: pip install capstone")
        md = Cs(CS_ARCH_MIPS, CS_MODE_MIPS32 + CS_MODE_LITTLE_ENDIAN)
        md.detail = True
        for off in range(0, len(self.payload) - 3, 4):
            for ins in md.disasm(self.payload[off:off + 4], self.load_addr + off):
                self.insns[ins.address] = ins
                break
        return self

    @staticmethod
    def reg(ins, i) -> str:
        return ins.reg_name(ins.operands[i].reg)

    def find_bios_stubs(self):
        stubs = {}
        for a, ins in self.insns.items():
            if ins.mnemonic != "addiu":
                continue
            try:
                rd, rs, v = self.reg(ins, 0), self.reg(ins, 1), ins.operands[2].imm
            except Exception:
                continue
            if rd in ("t2", "t3") and rs == "zero" and v in (0xA0, 0xB0, 0xC0):
                j = self.insns.get(a + 4)
                f = self.insns.get(a + 8)
                if (j and j.mnemonic == "jr" and j.op_str.strip().lstrip("$") == rd
                        and f and f.mnemonic == "addiu"):
                    try:
                        if self.reg(f, 0) == "t1" and self.reg(f, 1) == "zero":
                            stubs[a] = (v, f.operands[2].imm)
                    except Exception:
                        pass
        return stubs

    def resolve_refs(self, target: int):
        out = []
        for a, ins in self.insns.items():
            if ins.mnemonic != "lui":
                continue
            try:
                rt, hi = self.reg(ins, 0), ins.operands[1].imm & 0xFFFF
            except Exception:
                continue
            for step in range(1, 10):
                b = self.insns.get(a + step * 4)
                if b is None:
                    break
                if b.mnemonic in ("addiu", "ori"):
                    try:
                        rd, rs, lo = self.reg(b, 0), self.reg(b, 1), b.operands[2].imm
                    except Exception:
                        break
                    if rs == rt:
                        ea = ((hi << 16) + (lo & 0xFFFFFFFF)) & 0xFFFFFFFF
                        if ea == target:
                            out.append((a, b.address))
                        break
                    if rd == rt:
                        break
        return out

    def strings(self, min_len: int = 4):
        out = []
        for m in re.finditer(rb"[\x20-\x7e]{%d,}" % min_len, self.raw):
            off = m.start()
            if off < 0x800:
                continue
            out.append((self.load_addr + (off - 0x800), m.group().decode("ascii", "replace")))
        return out

    def report(self, show_strings: bool = False) -> dict:
        self.disassemble()
        stubs = self.find_bios_stubs()
        counts = Counter()
        for ins in self.insns.values():
            if ins.mnemonic == "jal":
                try:
                    t = ins.operands[0].imm
                except Exception:
                    continue
                if t in stubs:
                    counts[stubs[t]] += 1

        text_end = self.load_addr + self.text_size
        bss_end = None
        # padrao do crt0: lui v0,hi ; addiu v0,v0,lo ; lui v1,hi2 ; addiu v1,v1,lo2 ; loop sw zero
        for a, ins in self.insns.items():
            if ins.mnemonic != "lui":
                continue
            try:
                if self.reg(ins, 0) != "v0" or (ins.operands[1].imm & 0xFFFF) != 0x8007:
                    continue
            except Exception:
                continue
            for step in range(1, 8):
                b = self.insns.get(a + step * 4)
                if b and b.mnemonic == "lui" and self.reg(b, 0) == "v1":
                    n = self.insns.get(b.address + 4)
                    if n and n.mnemonic == "addiu" and self.reg(n, 0) == "v1":
                        bss_end = ((b.operands[1].imm & 0xFFFF) << 16) + (n.operands[2].imm & 0xFFFFFFFF)
                        bss_end &= 0xFFFFFFFF
                        break
            if bss_end:
                break

        # alvos de jal fora do texto (candidatos a overlay / codigo carregado)
        outside = Counter()
        for ins in self.insns.values():
            if ins.mnemonic != "jal":
                continue
            try:
                t = ins.operands[0].imm
            except Exception:
                continue
            if not (self.load_addr <= t < text_end) and 0x80000000 <= t < 0x80200000:
                outside[t] += 1

        result = {
            "path": self.path,
            "header": {
                "entry": self.entry, "gp": self.gp, "load_addr": self.load_addr,
                "text_size": self.text_size, "text_end": text_end,
                "memfill_addr": self.memfill_addr, "memfill_size": self.memfill_size,
                "stack_base": self.stack_base, "stack_offset": self.stack_offset,
                "bss_end_detectado": bss_end,
            },
            "instrucoes_decodificadas": len(self.insns),
            "bios": [
                {"vetor": {0xA0: "A", 0xB0: "B", 0xC0: "C"}.get(vec, "?"),
                 "func": f"{fn:02X}",
                 "nome": BIOS_NAMES.get(({0xA0: "A", 0xB0: "B", 0xC0: "C"}.get(vec, "?"), fn), "?"),
                 "chamadas": c}
                for (vec, fn), c in counts.most_common()
            ],
            "jal_fora_do_texto": [
                {"destino": t, "chamadas": c} for t, c in outside.most_common(40)
            ],
        }
        if show_strings:
            result["strings"] = [{"va": va, "texto": s} for va, s in self.strings()]
        return result


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("exe")
    ap.add_argument("--strings", action="store_true", help="inclui a tabela de strings")
    ap.add_argument("--json", metavar="ARQ", help="salva o resultado em JSON")
    args = ap.parse_args()

    exe = Exe(args.exe)
    rep = exe.report(show_strings=args.strings)

    h = rep["header"]
    print(f"=== {rep['path']} ===")
    print(f"entry        : 0x{h['entry']:08X}")
    print(f"load address : 0x{h['load_addr']:08X}")
    print(f"text         : 0x{h['load_addr']:08X} .. 0x{h['text_end']:08X} ({h['text_size']} bytes)")
    if h["bss_end_detectado"]:
        print(f"BSS (detectado): ate 0x{h['bss_end_detectado']:08X}")
    print(f"stack        : 0x{h['stack_base']:08X} + 0x{h['stack_offset']:X}")
    print(f"instrucoes   : {rep['instrucoes_decodificadas']}")

    print("\n=== BIOS (A0/B0/C0) por numero de chamadas ===")
    for b in rep["bios"]:
        print(f"  {b['vetor']}:{b['func']}  {b['nome']:22s} x{b['chamadas']}")

    print("\n=== jal para fora do texto (overlays / codigo carregado) ===")
    for j in rep["jal_fora_do_texto"]:
        print(f"  0x{j['destino']:08X}  x{j['chamadas']}")

    if args.json:
        parent = os.path.dirname(os.path.abspath(args.json))
        if parent:
            os.makedirs(parent, exist_ok=True)
        with open(args.json, "w", encoding="utf-8") as f:
            json.dump(rep, f, ensure_ascii=False, indent=2)
        print(f"\nJSON salvo em {args.json}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
