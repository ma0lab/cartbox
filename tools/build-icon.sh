#!/bin/bash
# アプリのアイコンを作る。cartbox.svg を変えたら動かして、cartbox.icns も一緒にコミットする。
# 使い方: tools/build-icon.sh
# macOS の iconutil と、rsvg-convert（brew install librsvg）を使う。
set -euo pipefail

icon="$(cd "$(dirname "$0")/.." && pwd)/crates/app/icon"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir "$work/cartbox.iconset"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        name="icon_${size}x${size}"
        [ "$scale" = 1 ] || name="$name@2x"
        pixels=$((size * scale))
        rsvg-convert -w "$pixels" -h "$pixels" "$icon/cartbox.svg" -o "$work/cartbox.iconset/$name.png"
    done
done
iconutil --convert icns "$work/cartbox.iconset" --output "$icon/cartbox.icns"
echo "書き出し: $icon/cartbox.icns"
