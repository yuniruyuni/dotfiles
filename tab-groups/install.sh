#!/bin/bash
# zellij プラグイン tab-groups をビルドして、zellij から使える場所に置く。何度実行しても同じ結果になる。
#   - ~/.config/zellij/plugins/tab-groups.wasm
#   - ~/.config/zellij/layouts/tab-groups.kdl
#   - permissions.kdl に権限を追記(細いサイドバーでは許可の確認画面が使えないため)
#     Linux: ~/.cache/zellij/permissions.kdl / macOS: ~/Library/Caches/org.Zellij-Contributors.Zellij/permissions.kdl
# グループの移動(tab-groups-move)は dotfiles の bin/tab-groups-move から使う。zellij の config.kdl の設定は README を参照。
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
conf="${ZELLIJ_CONFIG_DIR:-$HOME/.config/zellij}"
# macOS の zellij は ~/Library/Caches/org.Zellij-Contributors.Zellij/ を使う
if [ "$(uname)" = "Darwin" ]; then
    cache="$HOME/Library/Caches/org.Zellij-Contributors.Zellij"
else
    cache="${XDG_CACHE_HOME:-$HOME/.cache}/zellij"
fi
# Windows 側のファイルシステム(/mnt/c など)でのビルドは遅いので、ビルド結果は手元に置く
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/tab-groups/target}"

# setup.sh で rustup を入れた直後でも cargo が見つかるように
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
rustup target list --installed | grep -qx wasm32-wasip1 || rustup target add wasm32-wasip1
(cd "$here" && cargo build --release --target wasm32-wasip1)

mkdir -p "$conf/plugins" "$conf/layouts" "$cache"
cp "$CARGO_TARGET_DIR/wasm32-wasip1/release/tab-groups.wasm" "$conf/plugins/tab-groups.wasm.new"
mv -f "$conf/plugins/tab-groups.wasm.new" "$conf/plugins/tab-groups.wasm"
cp "$here/tab-groups.kdl" "$conf/layouts/tab-groups.kdl"

# zellij は権限を、~ を展開した絶対パスで覚える
wasm="$(cd "$conf/plugins" && pwd -P)/tab-groups.wasm"
for key in "$wasm" "$HOME/.config/zellij/plugins/tab-groups.wasm"; do
    if ! grep -qF "\"$key\"" "$cache/permissions.kdl" 2>/dev/null; then
        cat >> "$cache/permissions.kdl" <<PERM
"$key" {
    ReadApplicationState
    ChangeApplicationState
    MessageAndLaunchOtherPlugins
    RunActionsAsUser
}
PERM
    fi
done
echo "installed: $conf/plugins/tab-groups.wasm, $conf/layouts/tab-groups.kdl"
