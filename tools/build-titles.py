"""機種ごとの、型番とタイトルの対応表を作る。元のデータか、この道具を変えたときだけ動かす。

使い方: python3 -I tools/build-titles.py <metadata301_json.zip> <wikidata.csv>

metadata301_json.zip: メディア芸術データベース データセットの、ゲームパッケージ
  https://github.com/mediaarts-db/dataset/releases
wikidata.csv: https://query.wikidata.org/ で、次を CSV で取ったもの
  SELECT ?url ?ja ?en WHERE {
    ?game wdt:P7707 ?url . FILTER(CONTAINS(STR(?url), "/games/J/"))
    OPTIONAL { ?game rdfs:label ?ja . FILTER(LANG(?ja) = "ja") }
    OPTIONAL { ?game rdfs:label ?en . FILTER(LANG(?en) = "en") }
  }
"""

import csv
import json
import re
import sys
import unicodedata
import zipfile
from collections import defaultdict
from pathlib import Path

PLATFORM = "プレイステーション"
MEDIA_ARTS = "メディア芸術データベース データセット（版 1.2.23） https://github.com/mediaarts-db/dataset"
HEADER = f"""\
# PS1 の型番とタイトル。tools/build-titles.py で作る。手で書き換えない。
#
# 次の2つを加工して作成した。どちらのデータも、自由に二次利用できる。
# - {MEDIA_ARTS}
# - Wikidata（CC0） https://www.wikidata.org/
"""
CARTRIDGE_HEADER = f"""\
# {{name}} のカセットの中に書かれている番号と、タイトル。tools/build-titles.py で作る。手で書き換えない。
#
# 次のデータを加工して作成した。自由に二次利用できる。
# - {MEDIA_ARTS}
"""
# カセットの機種ごとの、フォルダ・元のデータでの名前・元のデータに無いものと直すもの。
CARTRIDGES = [
    ("gb", "ゲームボーイ", {}),
    (
        "gba",
        "ゲームボーイアドバンス",
        {
            "B4BJ": "ロックマンエグゼ4 トーナメント ブルームーン",
            "BPRJ": "ポケットモンスター ファイアレッド",
        },
    ),
]
# 元のデータに無いものと、間違っているもの。
EXTRA = {
    "SLPM-87056": "WORLD SOCCER Winning Eleven 2002",
    "SLPS-00484": "それいけ×ココロジー ～心が教える 恋・結婚・人生～",
    "SLPS-00930": "GUNBULLET",
    "SLPS-00984": "Wizard's Harmony 2",
    "SLPS-02205": "チョロQワンダフォー!",
}
# 型番の書き間違い。
MISPRINTS = {"SLPS 01887~9": "SLPS 01187~9"}

SERIAL = re.compile(r"S[CIL]PS-\d{5}|SLPM-\d{5}")
# 「SLPS 01919~01920」「SLPM 86179,86180」のように、何枚かをまとめて書いたものもある。
CODES = re.compile(r"(S[CIL]PS|SLPM)\s*-?\s*(\d{5})(?!\d)((?:\s*[~,-]\s*\d{1,5}(?!\d))*)")
JAPANESE = re.compile(r"[ぁ-ヿ一-鿿]")
SERIES = re.compile(r"SIMPLE|SuperLite")
# 同じ名前のほかのものと区別するために、Wikidata が付けたもの。
QUALIFIER = re.compile(r" \((コンピュータ)?ゲーム\)$| \(プレイステーション版?\)$")

# 「AGB-AXVJ-JPN」「AGB-P-BKBJ」のような、箱に書かれている番号。中の4文字が、カセットの中にもある。
# 「ABG」「AGP」「DMJ」は、元のデータの書き間違い。日本のものだけを使う。
CARTRIDGE = re.compile(r"(?:DMG|CGB|AGB|ABG|AGP|DMJ)[^A-Z0-9]+(?:[A-Z][^A-Z0-9]+)?([A-Z0-9]{3}J)(?![A-Z0-9])")

SYSTEMS = Path(__file__).parent.parent / "crates/systems"


def as_list(value):
    return value if isinstance(value, list) else [] if value is None else [value]


def clean(title):
    """全角の英数字と空白を半角にそろえ、名前の後ろに残った、余分なものを除く。"""
    title = re.sub(r"#.*|,$| -$", "", title)
    title = re.sub(r"[Ａ-Ｚａ-ｚ０-９．]", lambda m: unicodedata.normalize("NFKC", m[0]), title)
    return " ".join(title.split())


def serials(text):
    """書かれている型番を、まとまりごとに、順に返す。"""
    text = unicodedata.normalize("NFKC", MISPRINTS.get(text, text)).upper().replace("〜", "~")
    for maker, first, rest in CODES.findall(text):
        numbers = [int(first)]
        for mark, digits in re.findall(r"([~,-])\s*(\d+)", rest):
            number = int(first[: 5 - len(digits)] + digits)
            if mark == ",":
                numbers.append(number)
            elif 0 < number - numbers[-1] < 10:
                numbers.extend(range(numbers[-1] + 1, number + 1))
        yield [f"{maker}-{number:05}" for number in numbers]


def read_all(path):
    with zipfile.ZipFile(path).open("metadata301.json") as file:
        return json.load(file)["@graph"]


def packages_of(packages, platform):
    """`platform` の商品と、そのタイトル。"""
    for package in packages:
        if platform in as_list(package.get("schema:gamePlatform")):
            names = [name for name in as_list(package.get("schema:name")) if isinstance(name, str)]
            yield package, clean(names[0] if names else package["rdfs:label"])


def read_cartridges(packages, platform):
    """カセットの中の番号ごとのタイトル。いくつかあれば、日本語の多いものにする。"""
    found = defaultdict(set)
    for package, title in packages_of(packages, platform):
        for code in as_list(package.get("schema:productID")):
            if match := CARTRIDGE.match(unicodedata.normalize("NFKC", str(code)).upper()):
                found[match[1]].add(title)
    order = lambda title: (-len(JAPANESE.findall(title)), title)
    return {code: min(titles, key=order) for code, titles in found.items()}


def read_packages(packages):
    """型番ごとの、タイトル・組の1枚目の型番・何枚目か。"""
    singles, sets = {}, {}
    for package, title in packages_of(packages, PLATFORM):
        extent = re.match(r"\d+", str(package.get("schema:materialExtent")))
        count = int(extent[0]) if extent else 1
        codes = as_list(package.get("schema:productID"))
        groups = [group for code in codes for group in serials(str(code))]
        together = list(dict.fromkeys(serial for group in groups for serial in group))
        # 型番とディスクの数が合わなければ、どれが何枚目か分からない。
        if len(together) == count:
            groups = [together]
        # ほかの商品だけの型番は、範囲で書かれたものより確か。
        found = singles if len(together) == 1 else sets
        for group in groups:
            for number, serial in enumerate(group, 1):
                disc = (group[0], number) if len(group) == count else (serial, 1)
                found.setdefault(serial, (title, *disc))
    return sets | singles


def read_wikidata(path):
    found = {"ja": defaultdict(set), "en": defaultdict(set)}
    with open(path, encoding="utf-8", newline="") as file:
        for row in csv.DictReader(file):
            serial = SERIAL.search(row["url"])
            for language, titles in found.items():
                if serial and row[language]:
                    title = clean(QUALIFIER.sub("", row[language]))
                    titles[serial[0]].add(title)
    # 違うゲームに同じ型番が付いているものは、どちらが正しいか分からない。
    sure = [{s: min(t) for s, t in found[key].items() if len(t) == 1} for key in ("ja", "en")]
    return sure


def choose(package, japanese, english):
    if not package or not japanese:
        return package or japanese or english
    if SERIES.search(japanese) and not SERIES.search(package):
        return japanese
    if JAPANESE.search(japanese) and not JAPANESE.search(package):
        return japanese
    return package


def write(system, header, titles):
    lines = [f"{key}\t{titles[key]}\n" for key in sorted(titles)]
    (SYSTEMS / system / "src/titles.tsv").write_text(header + "".join(lines), encoding="utf-8")
    print(f"{system}: {len(lines)}本")


def main():
    everything = read_all(sys.argv[1])
    for system, platform, extra in CARTRIDGES:
        titles = read_cartridges(everything, platform) | extra
        write(system, CARTRIDGE_HEADER.format(name=system.upper()), titles)

    packages = read_packages(everything)
    japanese, english = read_wikidata(sys.argv[2])
    titles = {}
    for serial in packages.keys() | japanese.keys() | english.keys():
        title, first, number = packages.get(serial, (None, serial, 1))
        # 組のディスクは、1枚目と同じ名前にする。
        title = choose(title, japanese.get(first), english.get(first))
        titles[serial] = f"{title}（ディスク{number}）" if number > 1 else title
    titles |= EXTRA
    write("ps1", HEADER, titles)


main()
