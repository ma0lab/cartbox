#!/bin/bash
# PS1 の互換BIOSを組み立てる。crates/systems/ps1/src/bios の .s・.c・.h を変えたら動かして、
# bios.bin も一緒にコミットする。
# 使い方: tools/build-ps1-bios.sh
# MIPS を扱える clang と、python3 を使う。Xcode の clang は使えない（brew install llvm）。
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
bios="$root/crates/systems/ps1/src/bios"
clang="${CLANG:-/opt/homebrew/opt/llvm/bin/clang}"
objects="$(mktemp -d)"
trap 'rm -rf "$objects"' EXIT

# 分岐の次の1命令に、メモリを読む命令が入ると、呼んだ側が値を早く使いすぎることがある。
# 入れかえを止めて、いつも何もしない命令を置く。
options=(
    -target mipsel-none-elf -march=mips1 -mno-abicalls -fno-pic -G0 -msoft-float
    -mno-check-zero-division -ffreestanding -fno-builtin -fomit-frame-pointer -Os
    -mllvm -disable-mips-delay-filler
    -Wall -Wextra -Werror -Wno-unused-command-line-argument
)
# メモリに写さず、ROM に置いたまま使うもの。割り込みの中では動かず、急がないもの。
# メモリに写した部分とは番地が離れているので、遠くまで届く呼び方をする。
rom=(card_file.c load.c print.c)

mkdir "$objects/rom"
for source in "$bios"/*.s "$bios"/*.c; do
    name="$(basename "$source")"
    extra=()
    if [[ " ${rom[*]} " == *" $name "* ]]; then
        name="rom/$name"
        extra=(-mlong-calls)
    fi
    "$clang" "${options[@]}" ${extra[@]+"${extra[@]}"} -c "$source" -o "$objects/$name.o" 2>&1 |
        { grep -v 'MIPS-I support is experimental' || true; }
done
python3 -I "$root/tools/link-ps1-bios.py" "$bios/bios.bin" "$objects/start.s.o" "$objects"/*.c.o \
    --rom "$objects"/rom/*.o
