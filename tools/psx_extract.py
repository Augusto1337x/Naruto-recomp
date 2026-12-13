#!/usr/bin/env python3
"""
psx_extract.py - Extrator de ISOs de PlayStation 1 (MODE2/2352 e MODE1/2048).

Uso:
    python tools/psx_extract.py                 # lista o conteudo do disco
    python tools/psx_extract.py --extract-all   # extrai os arquivos para assets/
    python tools/psx_extract.py --extract SLPS_035.53
    python tools/psx_extract.py --exe-header assets/SLPS_035.53

Sem dependencias externas (so stdlib). Testado com o disco
"Naruto - Shinobi no Sato no Jintori Gassen (Japan)" (SLPS-03553).
"""
from __future__ import annotations

import argparse
import glob
import os
import struct
import sys
from dataclasses import dataclass

SECTOR_2352 = 2352
SECTOR_2048 = 2048
DATA_OFF_MODE2_FORM1 = 24  # 12 sync + 4 header + 8 subheader


@dataclass
class Entry:
    name: str
    lba: int
    size: int
    is_dir: bool


class PSXDisc:
    def __init__(self, path: str):
        self.path = path
        self.f = open(path, "rb")
        self.sector_size = self._detect_sector_size()
        self.data_off = DATA_OFF_MODE2_FORM1 if self.sector_size == SECTOR_2352 else 0
        pvd = self.read_sector(16)
        if pvd[0] != 1 or pvd[1:6] != b"CD001":
            raise ValueError(f"PVD nao encontrado em {path}")
        self.volume_id = pvd[40:72].decode("ascii", "replace").strip()
        self.root_lba = struct.unpack_from("<I", pvd, 158)[0]
        self.root_size = struct.unpack_from("<I", pvd, 166)[0]

    def _detect_sector_size(self) -> int:
        self.f.seek(0)
        head = self.f.read(16)
        # MODE2/2352 comeca com o sync pattern 00 FF FF FF FF FF FF FF FF FF FF 00
        if head[:12] == b"\x00\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\x00":
            return SECTOR_2352
        return SECTOR_2048

    def read_sector(self, lba: int, count: int = 1) -> bytes:
        self.f.seek(lba * self.sector_size + self.data_off)
        return self.f.read(2048 * count)

    def list_dir(self, lba: int, size: int) -> list[Entry]:
        data = self.read_sector(lba, (size + 2047) // 2048)
        out: list[Entry] = []
        off = 0
        while off < len(data):
            rec_len = data[off]
            if rec_len == 0:
                off = (off // 2048 + 1) * 2048
                continue
            rec = data[off:off + rec_len]
            ext_lba = struct.unpack_from("<I", rec, 2)[0]
            dsize = struct.unpack_from("<I", rec, 10)[0]
            flags = rec[25]
            name_len = rec[32]
            name = rec[33:33 + name_len].decode("ascii", "replace")
            if name not in ("\x00", "\x01"):
                out.append(Entry(name, ext_lba, dsize, bool(flags & 2)))
            off += rec_len
        return out

    def extract(self, entry: Entry) -> bytes:
        return self.read_sector(entry.lba, (entry.size + 2047) // 2048)[:entry.size]

    def close(self):
        self.f.close()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def find_disc() -> str:
    patterns = [
        "assets/game/*.bin",
        "assets/*.bin",
        "*.bin",
    ]
    for pat in patterns:
        hits = sorted(glob.glob(pat))
        if hits:
            return hits[0]
    raise FileNotFoundError("Nenhum .bin encontrado. Passe o caminho explicitamente.")


def print_exe_header(path: str):
    data = open(path, "rb").read()
    if data[:8] != b"PS-X EXE":
        print(f"{path}: nao e um PS-X EXE")
        return
    u32 = lambda o: struct.unpack_from("<I", data, o)[0]
    print(f"\n=== PS-X EXE: {os.path.basename(path)} ===")
    print(f"  initial PC   : 0x{u32(0x10):08X}")
    print(f"  initial GP   : 0x{u32(0x14):08X}")
    print(f"  load address : 0x{u32(0x18):08X}")
    print(f"  text size    : 0x{u32(0x1C):08X} ({u32(0x1C)} bytes)")
    print(f"  memfill addr : 0x{u32(0x28):08X}")
    print(f"  memfill size : 0x{u32(0x2C):08X}")
    print(f"  stack base   : 0x{u32(0x30):08X}")
    print(f"  stack offset : 0x{u32(0x34):08X}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("disc", nargs="?", help="caminho do .bin (MODE2/2352 ou MODE1/2048)")
    ap.add_argument("--extract", metavar="NOME", action="append", default=[],
                    help="extrai um arquivo (pode repetir)")
    ap.add_argument("--extract-all", action="store_true", help="extrai todos os arquivos")
    ap.add_argument("--out", default="assets", help="destino dos arquivos extraidos")
    ap.add_argument("--exe-header", metavar="ARQ", help="mostra o header de um PS-X EXE")
    args = ap.parse_args()

    if args.exe_header:
        print_exe_header(args.exe_header)
        return 0

    disc_path = args.disc or find_disc()
    with PSXDisc(disc_path) as disc:
        print(f"Disco   : {disc_path}")
        print(f"Volume  : {disc.volume_id}")
        print(f"Setor   : {disc.sector_size} bytes")
        print("\nArquivos:")
        entries = disc.list_dir(disc.root_lba, disc.root_size)
        for e in entries:
            kind = "DIR " if e.is_dir else "FILE"
            print(f"  {kind} {e.name:32s} LBA={e.lba:<6d} size={e.size}")

        wanted = []
        if args.extract_all:
            wanted = [e for e in entries if not e.is_dir]
        elif args.extract:
            by_name = {e.name: e for e in entries}
            for name in args.extract:
                hits = [v for k, v in by_name.items() if k == name or k.startswith(name)]
                if not hits:
                    print(f"!! nao encontrado: {name}", file=sys.stderr)
                wanted.extend(hits)

        if wanted:
            os.makedirs(args.out, exist_ok=True)
            for e in wanted:
                dest = os.path.join(args.out, e.name.split(";")[0])
                blob = disc.extract(e)
                with open(dest, "wb") as g:
                    g.write(blob)
                print(f"\nExtraido: {dest} ({len(blob)} bytes)")
                if blob[:8] == b"PS-X EXE" or dest.upper().endswith(".53") or "SLPS" in dest.upper():
                    print_exe_header(dest)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
