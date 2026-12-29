"""PS1 の互換BIOSの部品を1つにつなぐ。build-ps1-bios.sh から呼ぶ。

出力は、BFC00000h から順に、起動の部分（200h バイト）、80000500h に写して使う部分、
ROM に置いたまま使う部分。
"""

import struct
import sys

RESET = 0xBFC00000
RESET_SIZE = 0x200
# 同じところを、命令のキャッシュを通して見る番地。
CACHED_ROM = 0x9FC00000
KERNEL = 0x80000500
# ここから先は、割り当てに使うメモリと、ゲームが自分のために使う場所。
KERNEL_LIMIT = 0x8000DF80

NOBITS = 8
SYMTAB = 2
REL = 9
ALLOC = 2

R_32, R_26, R_HI16, R_LO16 = 2, 4, 5, 6


class Object:
    def __init__(self, path):
        self.path = path
        self.data = open(path, "rb").read()
        (offset,) = struct.unpack_from("<I", self.data, 0x20)
        size, count, names = struct.unpack_from("<HHH", self.data, 0x2E)
        self.sections = [
            struct.unpack_from("<10I", self.data, offset + size * i) for i in range(count)
        ]
        self.names = [self.text(self.sections[names], section[0]) for section in self.sections]
        # つないだあとの番地と、中身。使わないものは入れない。
        self.address = {}
        self.content = {}
        table = next(section for section in self.sections if section[1] == SYMTAB)
        strings = self.sections[table[6]]
        self.symbols = []
        for place in range(table[4], table[4] + table[5], 16):
            name, value, _, info, _, section = struct.unpack_from("<IIIBBH", self.data, place)
            self.symbols.append((self.text(strings, name), value, info >> 4, section))

    def text(self, section, offset):
        start = section[4] + offset
        return self.data[start : self.data.index(0, start)].decode()

    def place(self, prefixes, address, limit=None):
        """名前が合う部分を `address` から置いて、終わりの番地を返す。"""
        for index, (name, section) in enumerate(zip(self.names, self.sections)):
            if not section[2] & ALLOC or not section[5]:
                continue
            if not any(name == prefix or name.startswith(prefix + ".") for prefix in prefixes):
                continue
            align = max(section[8], 4)
            address = (address + align - 1) // align * align
            self.address[index] = address
            if section[1] != NOBITS:
                self.content[index] = bytearray(self.data[section[4] : section[4] + section[5]])
            address += section[5]
        return address


def link(objects, rom_objects):
    start = objects[0]
    if start.place([".reset"], RESET) != RESET + RESET_SIZE:
        sys.exit("起動の部分の大きさが違います")
    address = KERNEL
    for prefixes in ([".text"], [".rodata"]):
        for item in objects:
            address = item.place(prefixes, address)
    every = objects + rom_objects
    for item in every:
        address = item.place([".data"], address)
    symbols = {"kernel_end": (address + 3) // 4 * 4}
    address = symbols["kernel_end"]
    for item in every:
        address = item.place([".bss"], address)
    symbols["bss_end"] = (address + 3) // 4 * 4
    if address > KERNEL_LIMIT:
        sys.exit(f"大きすぎます: {address:#x}")
    address = CACHED_ROM + RESET_SIZE + symbols["kernel_end"] - KERNEL
    for prefixes in ([".text"], [".rodata"]):
        for item in rom_objects:
            address = item.place(prefixes, address)
    for item in every:
        for name, value, binding, section in item.symbols:
            if binding and section in item.address:
                if name in symbols:
                    sys.exit(f"名前が重なっています: {name}")
                symbols[name] = item.address[section] + value
    for item in every:
        relocate(item, symbols)
    image = bytearray(address - CACHED_ROM)
    for item in every:
        for index, content in item.content.items():
            place = item.address[index]
            if place >= RESET:
                offset = place - RESET
            elif place >= CACHED_ROM:
                offset = place - CACHED_ROM
            else:
                offset = place - KERNEL + RESET_SIZE
            image[offset : offset + len(content)] = content
    return image, symbols


def relocate(item, symbols):
    for section in item.sections:
        if section[1] != REL or section[7] not in item.content:
            continue
        content, base = item.content[section[7]], item.address[section[7]]
        highs = []
        for place in range(section[4], section[4] + section[5], 8):
            offset, info = struct.unpack_from("<II", item.data, place)
            name, value, _, index = item.symbols[info >> 8]
            if index in item.address:
                target = item.address[index] + value
            elif name in symbols:
                target = symbols[name]
            else:
                sys.exit(f"{item.path}: {name or index} がありません")
            (word,) = struct.unpack_from("<I", content, offset)
            kind = info & 0xFF
            if kind == R_32:
                word = word + target & 0xFFFFFFFF
            elif kind == R_26:
                target += (word & 0x3FFFFFF) << 2
                if target >> 28 != base + offset >> 28:
                    sys.exit(f"{item.path}: {name} まで届きません")
                word = word & 0xFC000000 | target >> 2 & 0x3FFFFFF
            elif kind == R_HI16:
                # 足す値の下半分は、組になる LO16 のほうにある。
                highs.append((offset, info >> 8))
                continue
            elif kind == R_LO16:
                low = (word & 0xFFFF ^ 0x8000) - 0x8000
                for high, symbol in highs:
                    if symbol != info >> 8:
                        sys.exit(f"{item.path}: 上半分と下半分の組が合いません")
                    (upper,) = struct.unpack_from("<I", content, high)
                    full = target + ((upper & 0xFFFF) << 16) + low
                    upper = upper & 0xFFFF0000 | full + 0x8000 >> 16 & 0xFFFF
                    struct.pack_into("<I", content, high, upper)
                highs.clear()
                word = word & 0xFFFF0000 | target + low & 0xFFFF
            else:
                sys.exit(f"{item.path}: 知らない種類の番地です: {kind}")
            struct.pack_into("<I", content, offset, word)
        if highs:
            sys.exit(f"{item.path}: 上半分と組になる下半分がありません")


def main():
    output, *paths = sys.argv[1:]
    split = paths.index("--rom")
    objects, rom_objects = [
        [Object(path) for path in part] for part in (paths[:split], paths[split + 1 :])
    ]
    image, symbols = link(objects, rom_objects)
    open(output, "wb").write(image)
    size, end = len(image), symbols["bss_end"]
    print(f"書き出し: {output}（{size}バイト、メモリは {end:#x} まで）")


main()
