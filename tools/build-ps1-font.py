"""PS1 の互換BIOSに入れる、文字の絵を作る。フォントか、この道具を変えたときだけ動かす。

使い方: python3 -I tools/build-ps1-font.py <東雲フォントの bdf フォルダ>
東雲フォント 0.9.11（パブリックドメイン）: http://openlab.ring.gr.jp/efont/shinonome/

本体の BIOS の BFC66000h からと、同じ並びにする。
- 漢字でない文字（16x15）
- 第一水準の漢字（16x15）
- 21h〜7Fh の文字（8x15）
"""

import sys
from pathlib import Path

HEIGHT = 15
# 漢字でない文字の入っている範囲。区・始まりの点・終わりの点。system.c の表と同じ。
SYMBOLS = [
    (1, 1, 94), (2, 1, 14), (2, 26, 33), (2, 42, 48), (2, 60, 74),
    (2, 82, 89), (2, 94, 94), (3, 16, 25), (3, 33, 58), (3, 65, 90),
    (4, 1, 83), (5, 1, 86), (6, 1, 24), (6, 33, 56), (7, 1, 33),
    (7, 49, 81), (8, 1, 32),
]  # fmt: skip
# 第一水準の漢字。最後の区は、51点まで。
KANJI = [(row, 1, 94) for row in range(16, 47)] + [(47, 1, 51)]
LINE_ROW = 8
SIZE = 0x7FE6F - 0x66000

OUTPUT = Path(__file__).parent.parent / "crates/systems/ps1/src/bios/font.bin"


def read_font(path):
    """文字の番号ごとの、上から順に並んだ行。"""
    glyphs, code, rows = {}, None, None
    for line in path.read_text(encoding="latin-1").splitlines():
        word, *values = line.split() or [""]
        if word == "ENCODING":
            code = int(values[0])
        elif word == "BITMAP":
            rows = []
        elif word == "ENDCHAR":
            glyphs[code], rows = rows, None
        elif rows is not None:
            rows.append(int(word, 16))
    return glyphs


def main():
    folder = Path(sys.argv[1])
    kanji, lines, letters = (
        read_font(folder / name) for name in ("shnmk14.bdf", "shnmk16.bdf", "shnm7x14r.bdf")
    )
    data = bytearray()
    for row, first, last in SYMBOLS + KANJI:
        for cell in range(first, last + 1):
            code = (row + 0x20) << 8 | cell + 0x20
            if row == LINE_ROW:
                # 罫線は、並べたときに切れないように、マスいっぱいのものを使う。
                rows = lines[code][1:]
            else:
                # 14x14 の絵を、マスの真ん中に置く。
                rows = [0] + [bits >> 1 for bits in kanji[code]]
            assert len(rows) == HEIGHT
            for bits in rows:
                data += bits.to_bytes(2, "big")
    for code in range(0x21, 0x80):
        data += bytes([0] + letters.get(code, [0] * (HEIGHT - 1)))
    assert len(data) == SIZE
    OUTPUT.write_bytes(data)
    print(f"書き出し: {OUTPUT}（{len(data)}バイト）")


main()
