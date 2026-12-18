#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=14.0
prefix="$PWD/.local/native"
export OPUS_LIB_DIR="${OPUS_LIB_DIR:-$prefix/lib}"
OPUS_LICENSE="${OPUS_LICENSE:-$prefix/licenses/opus.txt}"
export DATACHANNEL_LIB_DIR="${DATACHANNEL_LIB_DIR:-$prefix/lib}"
RTC_LICENSE="${RTC_LICENSE:-$prefix/licenses/rtc.txt}"
app='dist/Pico Voice.app'
contents="$app/Contents"
libs="$contents/Frameworks"
exe="$contents/MacOS/Pico Voice"
features=()
extra=()
variant=local
if [[ "${PICO_NATIVE:-0}" == 1 ]]; then
    if [[ ! -r "$DATACHANNEL_LIB_DIR/libdatachannel.dylib" || ! -s "$RTC_LICENSE" ]]; then
        echo "Build the pinned RTC dependencies (see docs/ci.md) or set DATACHANNEL_LIB_DIR and RTC_LICENSE." >&2
        exit 1
    fi
    features=(--features native)
    extra=(-L "$DATACHANNEL_LIB_DIR" -ldatachannel)
    variant=rtc
fi
if [[ ! -r "$OPUS_LIB_DIR/libopus.0.dylib" || ! -s "$OPUS_LICENSE" ]]; then
    echo "Build the pinned dependencies (see docs/ci.md) or set OPUS_LIB_DIR and OPUS_LICENSE." >&2
    exit 1
fi
cargo build --locked --release -p pico-core "${features[@]}"
mkdir -p "$contents/MacOS" "$contents/Resources" "$libs" target/mac-cache
cp apps/macos/Info.plist "$contents/Info.plist"
cp -L "$OPUS_LIB_DIR/libopus.0.dylib" "$libs/"
cp "$OPUS_LICENSE" "$contents/Resources/opus-LICENSE.txt"
if [[ "$variant" = rtc ]]; then
    cp -L "$DATACHANNEL_LIB_DIR/libdatachannel.dylib" "$libs/"
    install_name_tool -id @rpath/libdatachannel.dylib "$libs/libdatachannel.dylib"
    cp "$RTC_LICENSE" "$contents/Resources/datachannel-LICENSE.txt"
elif [[ -e "$libs/libdatachannel.dylib" ]]; then
    echo "Move the previous RTC app out of dist before building local." >&2
    exit 1
fi
flags=(-Osize -whole-module-optimization -target arm64-apple-macosx14.0 -module-cache-path target/mac-cache -import-objc-header apps/macos/Bridge.h)
swiftc "${flags[@]}" -emit-library -module-name PicoScreen apps/macos/Video/*.swift \
    -Xlinker -install_name -Xlinker @rpath/PicoScreen.dylib -o "$libs/PicoScreen.dylib"
swiftc "${flags[@]}" -parse-as-library apps/macos/Sources/*.swift target/release/libpico_core.a \
    -L "$OPUS_LIB_DIR" -lopus "${extra[@]}" -framework Security -framework SystemConfiguration \
    -Xlinker -dead_strip -Xlinker -rpath -Xlinker @executable_path/../Frameworks -o "$exe"
rewrite() {
    local binary="$1" stem="$2" filename="$3" name
    name=$(otool -L "$binary" | awk -v stem="$stem" '$1 ~ stem { print $1; exit }')
    if [[ -n "$name" && "$name" != "@rpath/$filename" ]]; then
        install_name_tool -change "$name" "@rpath/$filename" "$binary"
    fi
}
rewrite "$exe" 'libopus[.]' libopus.0.dylib
rewrite "$exe" 'libdatachannel[.]' libdatachannel.dylib
for f in "$libs"/*.dylib; do codesign --force -s - "$f"; done
codesign --force -s - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent "$app" "dist/PicoVoice-macos-arm64-$variant.zip"
