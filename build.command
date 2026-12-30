#!/bin/zsh
# Build a local macOS launcher. The Python engine stays next to the app.
set -euo pipefail
cd "${0:A:h}"
app='木吉他工坊.app'
if [[ -e "$app" ]]; then
  echo '当前目录已有木吉他工坊.app。若要重新构建，请先退出并移走旧 App。' >&2
  exit 1
fi
py="$PWD/work/venv/bin/python"
if [[ ! -x "$py" ]]; then
  echo '请先按照 README.md 的步骤创建 work/venv 并安装依赖。' >&2
  exit 1
fi
# Stage outside synced source directories so Finder metadata is not signed.
tmp=$(mktemp -d "${TMPDIR:-/tmp}/GuitarWorkshop.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
contents="$tmp/$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
plutil -lint packaging/Info.plist
cp -X packaging/Info.plist "$contents/Info.plist"
"$py" -B packaging/icon.py "$tmp/Workshop.iconset"
iconutil -c icns "$tmp/Workshop.iconset" -o "$contents/Resources/Workshop.icns"
swiftc -swift-version 5 -O -module-cache-path "$PWD/work/modules" \
  引擎/Workshop.swift -o "$contents/MacOS/GuitarWorkshop"
codesign --sign - "$tmp/$app"
codesign --verify --strict "$tmp/$app"
mv "$tmp/$app" "$app"
echo "已构建：$PWD/$app"
