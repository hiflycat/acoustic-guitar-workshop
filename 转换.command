#!/bin/zsh
set -eu
base="${0:A:h}"
if (( $# == 0 )); then
  if [[ ! -d "$base/GuitarWorkshop.app" ]]; then
    echo '找不到 GuitarWorkshop.app。请先在项目目录运行 ./build.command。' >&2
    exit 1
  fi
  exec /usr/bin/open "$base/GuitarWorkshop.app"
fi
export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$PATH"
export GUITAR_ROOT="$base"
cli="$base/target/release/guitar"
if [[ ! -x "$cli" ]]; then
  echo '找不到 Rust 转换程序。请先在项目目录运行 ./build.command --cli-only。' >&2
  exit 1
fi
exec "$cli" "$@"
