#!/bin/bash
# tab-groups の動作をコンテナの中の zellij で確かめる。ホストの zellij セッションには触れない。
#   tab-groups/test/run.sh [シナリオ名...]   (省略すると全部)
# プラグインをビルドし、dotfiles の zellij/ の設定(config.kdl、layouts)をそのまま使って試す。
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/tab-groups/target}"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
(cd "$root/tab-groups" && cargo build --release --target wasm32-wasip1 -q)
wasm="$CARGO_TARGET_DIR/wasm32-wasip1/release/tab-groups.wasm"
docker build -q -t tab-groups-test "$here" >/dev/null
docker run --rm --init \
    -v "$root:/dotfiles:ro" \
    -v "$wasm:/opt/tab-groups.wasm:ro" \
    tab-groups-test python3 -u /dotfiles/tab-groups/test/scenarios.py "$@"
