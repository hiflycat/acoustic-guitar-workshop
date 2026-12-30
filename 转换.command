#!/bin/zsh
set -eu
base="${0:A:h}"
if (( $# == 0 )); then
  exec /usr/bin/open "$base/木吉他工坊.app"
fi
export PYTHONDONTWRITEBYTECODE=1 PYTHONNOUSERSITE=1
export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$PATH"
runtime="$base/work"
# Keep the original outputs/<app> + work/ installation working in place.
if [[ ! -d "$runtime" && ${base:h:t} == outputs && -x "$base/../../work/venv/bin/python" ]]; then
  runtime="${base:h:h}/work"
fi
if [[ ! -x "$runtime/venv/bin/python" ]]; then
  echo '本机转换环境未找到。请按 README.md 在项目目录内创建 work/venv。' >&2
  exit 1
fi
export TMPDIR="$runtime/studio/tmp"
mkdir -p "$TMPDIR"
exec "$runtime/venv/bin/python" -B -u "$base/引擎/guitar.py" "$@"
