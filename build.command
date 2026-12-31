#!/bin/zsh
# Build the local Rust binaries. No audio assets are bundled with the app.
set -euo pipefail
cd "${0:A:h}"
app='GuitarWorkshop.app'
cli_only=0
if [[ "${1:-}" == --cli-only ]]; then
  cli_only=1
  shift
fi
if (( $# )); then
  echo "用法：./build.command [--cli-only]" >&2
  exit 2
fi
if (( !cli_only )) && [[ -e "$app" || -L "$app" ]]; then
  echo "当前目录已有 $app。若要重新构建，请先退出并移走旧 App。" >&2
  exit 1
fi
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$PWD/target"
export MACOSX_DEPLOYMENT_TARGET=$(plutil -extract LSMinimumSystemVersion raw packaging/Info.plist)
cargo build --locked --release --bins
export LIBTORCH="$PWD/work/libtorch"
unset LIBTORCH_USE_PYTORCH
if [[ -f "$LIBTORCH/lib/libtorch_cpu.dylib" && -d "$LIBTORCH/include" ]]; then
  cargo build --locked --release --manifest-path crates/stems/Cargo.toml
else
  echo '未配置 work/libtorch，跳过六轨分离程序。仍可使用 --quick 和编配 JSON。'
fi
if (( cli_only )); then exit 0; fi
cargo build --locked --release --manifest-path crates/launcher/Cargo.toml
# Stage outside synced source directories so Finder metadata is not signed.
tmp=$(mktemp -d "${TMPDIR:-/tmp}/GuitarWorkshop.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
contents="$tmp/$app/Contents"
icons="$tmp/Workshop.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$icons"
plutil -lint packaging/Info.plist
cp -X packaging/Info.plist "$contents/Info.plist"
for size in 16 32 128 256 512; do
  sips -Z "$size" packaging/Workshop.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  sips -Z "$((size*2))" packaging/Workshop.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$contents/Resources/Workshop.icns"
cp -X "$CARGO_TARGET_DIR/release/GuitarWorkshop" "$contents/MacOS/GuitarWorkshop"
codesign --sign - "$tmp/$app"
codesign --verify --strict "$tmp/$app"
# Target the parent so a concurrent build cannot nest one bundle inside another.
mv -n "$tmp/$app" .
if [[ -e "$tmp/$app" ]]; then
  echo "构建期间已出现 $app，保留现有 App。" >&2
  exit 1
fi
echo "已构建：$PWD/$app"
