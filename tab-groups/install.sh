#!/bin/bash
# zellij プラグイン tab-groups をビルドして、zellij から使える場所に置く。何度実行しても同じ結果になる。
#   - ~/.config/zellij/plugins/tab-groups.wasm
#   - ~/.config/zellij/layouts/tab-groups.kdl
#   - permissions.kdl に権限を追記(細いサイドバーでは許可の確認画面が使えないため)
#     Linux: ~/.cache/zellij/permissions.kdl / macOS: ~/Library/Caches/org.Zellij-Contributors.Zellij/permissions.kdl
# グループの移動(tab-groups-move)と名前の変更(tab-groups-rename)は dotfiles の bin/ から使う。zellij の config.kdl の設定は README を参照。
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

# zellij は権限を、~ を展開した絶対パスで覚える。必要な権限が増えたときのため、既存の記述は書き直す
wasm="$(cd "$conf/plugins" && pwd -P)/tab-groups.wasm"
touch "$cache/permissions.kdl"
for key in "$wasm" "$HOME/.config/zellij/plugins/tab-groups.wasm"; do
    awk -v k="\"$key\" {" '$0 == k { skip = 1; next } skip && $0 == "}" { skip = 0; next } !skip' \
        "$cache/permissions.kdl" > "$cache/permissions.kdl.new"
    cat >> "$cache/permissions.kdl.new" <<PERM
"$key" {
    ReadApplicationState
    ChangeApplicationState
    MessageAndLaunchOtherPlugins
    RunActionsAsUser
    Reconfigure
    RunCommands
}
PERM
    mv -f "$cache/permissions.kdl.new" "$cache/permissions.kdl"
done
echo "installed: $conf/plugins/tab-groups.wasm, $conf/layouts/tab-groups.kdl"
