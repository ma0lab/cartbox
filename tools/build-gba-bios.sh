#!/bin/bash
# GBA の互換BIOSを組み立てる。bios.s か music.s を変えたら動かして、bios.bin も一緒にコミットする。
# 使い方: tools/build-gba-bios.sh
# ARM を扱える clang（Xcode のものでよい）と、python3 を使う。
set -euo pipefail

bios="$(cd "$(dirname "$0")/.." && pwd)/crates/systems/gba/src/bios"
object="$(mktemp)"
trap 'rm -f "$object"' EXIT

clang -target armv4t-none-eabi -I "$bios" -c "$bios/bios.s" -o "$object"
# ELF から .text だけを取り出し、飛び先が後回しにされた命令（BL）に、番地を埋める。
python3 -I - "$object" "$bios/bios.bin" <<'PYTHON'
import struct
import sys

elf = open(sys.argv[1], "rb").read()
(offset,) = struct.unpack_from("<I", elf, 0x20)
size, count, names = struct.unpack_from("<HHH", elf, 0x2E)
sections = [struct.unpack_from("<10I", elf, offset + size * i) for i in range(count)]
table = sections[names][4]


def name(section):
    start = table + section[0]
    return elf[start : elf.index(0, start)].decode()


by_name = {name(section): section for section in sections}
text = by_name[".text"]
data = bytearray(elf[text[4] : text[4] + text[5]])
symbols = by_name[".symtab"][4]
relocations = by_name.get(".rel.text")
if relocations:
    for i in range(relocations[4], relocations[4] + relocations[5], 8):
        place, info = struct.unpack_from("<II", elf, i)
        _, value, _, _, _, section = struct.unpack_from("<IIIBBH", elf, symbols + 16 * (info >> 8))
        # 28 は BL、29 は条件つきの BL。
        if info & 0xFF not in (28, 29) or sections[section] != text:
            sys.exit(f"番地の決まらないものがあります: {place:#x}")
        (opcode,) = struct.unpack_from("<I", data, place)
        target = (value - place >> 2) + opcode & 0xFFFFFF
        struct.pack_into("<I", data, place, opcode & 0xFF000000 | target)
if len(data) != 0x4000:
    sys.exit(f"大きさが16KBではありません: {len(data)}")
open(sys.argv[2], "wb").write(data)
print(f"書き出し: {sys.argv[2]}")
PYTHON
