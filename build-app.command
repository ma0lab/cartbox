#!/bin/bash
# cartbox.app を作って、「アプリケーション」フォルダに入れる。
# Finder でダブルクリックするか、ターミナルから ./build-app.command で動かす。
# 入れる場所は、環境変数 CARTBOX_APP_FOLDER で変えられる。
set -euo pipefail

cd "$(dirname "$0")"
# Finder から開いても、Homebrew か rustup の cargo を見つけられるようにする。
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

id="com.ma0lab.cartbox"
app="${CARTBOX_APP_FOLDER:-/Applications}/cartbox.app"

fail() {
    echo
    echo "✗ $1"
    exit 1
}

check_installed() {
    [ -e "$app" ] || return 0
    local other
    other="$(/usr/libexec/PlistBuddy -c "Print CFBundleIdentifier" "$app/Contents/Info.plist" 2>/dev/null || true)"
    [ "$other" = "$id" ] || fail "同じ名前の別のアプリがあるので、入れ替えません: $app"
    # 遊んでいる途中で入れ替えない。
    if lsof -t "$app/Contents/MacOS/cartbox" >/dev/null 2>&1; then
        fail "cartbox が開いています。閉じてから、もう一度動かしてください。"
    fi
}

command -v cargo >/dev/null || fail "Rust が見つかりません。https://rustup.rs から入れてください。"
check_installed

# 入れる場所と同じフォルダの中で作り、名前を変えるだけで入れ替える。
folder="$(dirname "$app")"
work="$(mktemp -d "$folder/.cartbox.XXXXXX")" || fail "入れる場所に書けません: $folder"
cleanup() {
    # 入れ替えの途中で止まったら、前のアプリを戻す。戻せなければ、消さずに残す。
    if [ ! -e "$app" ] && [ -e "$work/old.app" ]; then
        mv "$work/old.app" "$app" || return
    fi
    rm -rf "$work"
}
trap cleanup EXIT

echo "cartbox をビルドしています…"
cargo build --release --locked --target-dir target -p cartbox || fail "ビルドできませんでした。入っているアプリは、そのままです。"

new="$work/cartbox.app"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
mkdir -p "$new/Contents/MacOS" "$new/Contents/Resources"
cp target/release/cartbox "$new/Contents/MacOS/cartbox"
cp crates/app/icon/cartbox.icns "$new/Contents/Resources/cartbox.icns"
cat >"$new/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleLocalizations</key><array><string>en</string><string>ja</string></array>
    <key>CFBundleExecutable</key><string>cartbox</string>
    <key>CFBundleIconFile</key><string>cartbox</string>
    <key>CFBundleIdentifier</key><string>$id</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>cartbox</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.games</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint -s "$new/Contents/Info.plist"

# 同じ証明書で署名すると、作り直しても、フォルダを使う許可を聞かれ直さない。無ければ、簡易な署名にする。
identity="$(security find-identity -v -p codesigning | awk '/"(Developer ID Application|Apple Development):/ { print $2; exit }')"
codesign --force --sign "${identity:--}" "$new" || fail "署名できませんでした。入っているアプリは、そのままです。"
codesign --verify --strict "$new"

# ビルドしている間に開かれていないか、もう一度確かめてから入れ替える。
check_installed
if [ -e "$app" ]; then
    mv "$app" "$work/old.app"
fi
mv "$new" "$app" || fail "入れられませんでした: $app"

echo
echo "✓ できました: $app"
