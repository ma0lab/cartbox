#!/bin/bash
# テストデータを取得する。Git には入れない。
# 使い方: tools/fetch-testdata.sh [置き場]
# 置き場を省くと、環境変数 CARTBOX_TESTDATA、それも無ければ testdata/ を使う。
set -euo pipefail

SM83_REV=f9c30210245dd691661db39f5ace022c465ecc2f
BLARGG_REV=c240dd7d700e5c0b00a7bbba52b53e4ee67b5f15
MOONEYE_REV=mts-20260714-0944-31510e1
DMG_ACID2_TAG=v1.0
DMG_ACID2_REV=8a98ce731f96dde032ffb22ec36dc985d78fdb18
CGB_ACID2_TAG=v1.1
CGB_ACID2_REV=04c6ca40cf75b6a93513fe596de4ab797efaff97
ARM7TDMI_REV=e3097d88d428752736b949d94c094d5da50f0db6
GBA_TESTS_REV=a7113b67e63f83a9b321696ddd7042ccfad6c881
GBA_TIMING_TESTS_REV=1a56d4fea3f00e18552a2a640353908eb836ea1f
HW_TEST_REV=3932a0e54dbb5d94b84798d2d5e462e080b95599
MGBA_SUITE_REV=e6942030d25ffe3ba76c72b73a86da073ec857cc
DESTOER_REV=d714cda49375b84183f8437b35848adb80c19562
R3000_REV=51e227447d0b93882a8f13c87c6cee72819efdd3
PS1_TESTS_TAG=build-158

dest="${1:-${CARTBOX_TESTDATA:-$(cd "$(dirname "$0")/.." && pwd)/testdata}}"
mkdir -p "$dest"
# 途中で止まっても半端なデータが残らないよう、置き場と同じディスクで展開してから移す。
tmp="$(mktemp -d "$dest/.fetch.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT

is_current() { # 置き場 版
  [ -e "$1" ] && [ "$(cat "$1.rev" 2>/dev/null)" = "$2" ] && echo "取得済み: $1"
}

install() { # 取得したもの 置き場 版
  if [ ! -e "$1" ]; then
    echo "取り出すものがありません: $1" >&2
    exit 1
  fi
  mkdir -p "$(dirname "$2")"
  rm -rf "$2" "$2.rev"
  mv "$1" "$2"
  echo "$3" > "$2.rev"
  echo "取得: $2"
}

fetch_archive() { # URL 版 取り出すパス（空なら全部） 置き場
  is_current "$4" "$2" && return
  local work
  work="$(mktemp -d "$tmp/XXXXXX")"
  # 同じ圧縮ファイルから、いくつも取り出すことがある。
  # 一番大きいものは約1GBあるため、時間の上限を長くする。
  [ -e "$tmp/$2.tar" ] || curl -fsSL --max-time 1800 "$1" -o "$tmp/$2.tar"
  tar -xf "$tmp/$2.tar" -C "$work" --strip-components 1
  install "$work${3:+/$3}" "$4" "$2"
}

fetch_zip() { # URL 版 取り出すパス（空なら全部） 置き場
  is_current "$4" "$2" && return
  local work
  work="$(mktemp -d "$tmp/XXXXXX")"
  curl -fsSL --max-time 300 "$1" -o "$work.zip"
  unzip -q "$work.zip" -d "$work"
  install "$work${3:+/$3}" "$4" "$2"
}

fetch_file() { # URL 版 置き場
  is_current "$3" "$2" && return
  local work
  work="$(mktemp "$tmp/XXXXXX")"
  curl -fsSL --max-time 300 "$1" -o "$work"
  install "$work" "$3" "$2"
}

github=https://codeload.github.com
fetch_archive "$github/SingleStepTests/sm83/tar.gz/$SM83_REV" "$SM83_REV" v1 "$dest/gb/sm83"
for name in cpu_instrs interrupt_time dmg_sound cgb_sound; do
  fetch_archive "$github/retrio/gb-test-roms/tar.gz/$BLARGG_REV" "$BLARGG_REV" "$name" \
    "$dest/gb/blargg/$name"
done
fetch_archive "https://gekkio.fi/files/mooneye-test-suite/$MOONEYE_REV/$MOONEYE_REV.tar.xz" \
  "$MOONEYE_REV" "" "$dest/gb/mooneye"
fetch_file "https://github.com/mattcurrie/dmg-acid2/releases/download/$DMG_ACID2_TAG/dmg-acid2.gb" \
  "$DMG_ACID2_TAG" "$dest/gb/dmg-acid2/dmg-acid2.gb"
fetch_file "https://raw.githubusercontent.com/mattcurrie/dmg-acid2/$DMG_ACID2_REV/img/reference-dmg.png" \
  "$DMG_ACID2_REV" "$dest/gb/dmg-acid2/reference-dmg.png"
fetch_file "https://github.com/mattcurrie/cgb-acid2/releases/download/$CGB_ACID2_TAG/cgb-acid2.gbc" \
  "$CGB_ACID2_TAG" "$dest/gb/cgb-acid2/cgb-acid2.gbc"
fetch_file "https://raw.githubusercontent.com/mattcurrie/cgb-acid2/$CGB_ACID2_REV/img/reference.png" \
  "$CGB_ACID2_REV" "$dest/gb/cgb-acid2/reference.png"

fetch_archive "$github/SingleStepTests/ARM7TDMI/tar.gz/$ARM7TDMI_REV" "$ARM7TDMI_REV" v1 \
  "$dest/gba/arm7tdmi"
fetch_archive "$github/jsmolka/gba-tests/tar.gz/$GBA_TESTS_REV" "$GBA_TESTS_REV" "" \
  "$dest/gba/gba-tests"
fetch_archive "$github/alyosha-tas/gba-tests/tar.gz/$GBA_TIMING_TESTS_REV" \
  "$GBA_TIMING_TESTS_REV" "" "$dest/gba/gba-timing-tests"
# 全部だと約43MBあるため、使うものだけを取る。
for path in bus/128kb-boundary dma/burst-into-tears dma/force-nseq-access dma/latch \
  dma/start-delay haltcnt irq/irq-delay ppu/bgx ppu/dispcnt-latch \
  ppu/sprite-hmosaic ppu/status-irq-dma ppu/vram-mirror timer/reload timer/start-stop; do
  name="$(basename "$path")"
  fetch_file "https://raw.githubusercontent.com/nba-emu/hw-test/$HW_TEST_REV/$path/$name.gba" \
    "$HW_TEST_REV" "$dest/gba/hw-test/$name.gba"
done
for name in bgx dispcnt-latch sprite-hmosaic; do
  fetch_file "https://raw.githubusercontent.com/nba-emu/hw-test/$HW_TEST_REV/ppu/$name/expected.png" \
    "$HW_TEST_REV" "$dest/gba/hw-test/$name.png"
done
fetch_file "https://raw.githubusercontent.com/mgba-emu/suite/$MGBA_SUITE_REV/src/bios-math.c" \
  "$MGBA_SUITE_REV" "$dest/gba/mgba-suite/bios-math.c"
for name in lyc_midline window_midframe; do
  fetch_file "https://raw.githubusercontent.com/destoer/gba_tests/$DESTOER_REV/$name/$name.gba" \
    "$DESTOER_REV" "$dest/gba/destoer/$name.gba"
done
fetch_file "https://raw.githubusercontent.com/destoer/gba_tests/$DESTOER_REV/window_midframe/expected.png" \
  "$DESTOER_REV" "$dest/gba/destoer/window_midframe.png"

fetch_archive "$github/SingleStepTests/r3000/tar.gz/$R3000_REV" "$R3000_REV" v1 "$dest/ps1/r3000"
fetch_zip "https://github.com/JaCzekanski/ps1-tests/releases/download/$PS1_TESTS_TAG/tests.zip" \
  "$PS1_TESTS_TAG" "" "$dest/ps1/ps1-tests"
