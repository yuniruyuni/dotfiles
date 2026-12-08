# tab-groups

> **個人用に作った zellij プラグインです。無保証で、サポートや互換性の維持もしません。** zellij 0.46.1 でだけ確かめています。ライセンスは [MIT](LICENSE)、参考にしたソフトウェアは [NOTICE](NOTICE) にまとめています。

zellij のタブを、タブ名の「グループ名:題名」でグループに分けて表示します。グループは画面下のバーに、今のグループのタブは左のサイドバーに並びます。ほかのツールには依存しません([workspace-keeper](../workspace-keeper/) は、このタブ名の決まりに合わせて保存・復元をします)。

## 画面の構成

```
                              │ 🔔 ロマンシングサ・ガ３ ショート切り抜き動画   ← 今のタブの題名(省略しない)
 vtuber (3)                   ├──────────────────────────────────────────────
                              │ (いま開いている claude)
 ⏳ 世界樹の迷宮3 ショート切…  │
    FF Resonance の企画        │                    ← サイドバー: 今のグループのタブ(今のタブは下線)
 🔔 ロマンシングサ・ガ３ シ…   │
──────────────────────────────┴──────────────────────────────────────────────
 Zellij (misc) NORMAL  🔔 vtuber  ✅ dev  misc       ← グループ。中で一番注意が必要な状態のマークが付く
```

- タブ名は「グループ名:状態マーク 題名」です(例: `vtuber:⏳ 世界樹の迷宮3 ショート切り抜き`)。`:` の前がグループ名で、`:` が無いタブは `default_group` に入ります。
- 題名の先頭に `↳` を付けたタブは、直前のタブの子としてサイドバーにツリーで表示します(`↳ ↳` なら孫)。作業領域の上の題名の行には「親 › 子」のように親からの道筋を出します。`Ctrl+Cmd+M` で別のグループへ移すと、`↳` は外れます。

  ```
   ⏳ ゆにるユニ主人公のRPG企画
   ⏳ ├ ⑂ ところでちょっとこの手の作業を…
      └ (2)
      RPG の作曲(BGM 制作)
  ```
- キー操作(いずれも zellij 側の設定。Mac の Cmd は Windows では Alt)

  | キー | 動き |
  |---|---|
  | `Ctrl+Cmd+H` / `L` | 前・次のグループへ(そのグループで最後に見ていたタブを開く) |
  | `Ctrl+Cmd+P` / `N` | グループ内の前・次のタブへ(端では反対の端へ回り込む) |
  | `Ctrl+Cmd+O` | 今のグループの末尾に、シェルのタブを作る |
  | `Ctrl+Cmd+I` | 新しいグループを作る(仮の名前 `new`) |
  | `Ctrl+Cmd+U` | 今のタブの題名を変える(今の題名が入った入力欄で編集して Enter、Esc でやめる) |
  | `Ctrl+Cmd+Y` | 今のグループの名前を変える(同じく入力欄で編集。グループの全タブに反映) |
  | `Ctrl+Cmd+M` | 今のタブを別のグループへ移す。フローティングの fzf で今あるグループから選ぶ(Enter)か、新しい名前を打つ(Alt+Enter) |

  マウスでは、クリックで切り替え、ホイールで前後に移動、ダブルクリック(サイドバーはそのタブ、バーはそのグループ)で同じ入力欄を開いて名前を変えられます。
- Cmd を含むキーは、端末が kitty キーボードプロトコルで送るときだけ届きます(Ghostty は対応)。Windows Terminal は `Ctrl+Alt+H`・`Ctrl+Alt+I`・`Ctrl+Alt+M` を `Alt+Backspace`・`Alt+Tab`・`Alt+Enter` と区別できない形で送るので、設定の `sendInput` で kitty 方式の文字列(例: `\u001b[104;7u`)を送るようにしています。
- グループは、タブ名の `:` の前に保存されている名前だけで決まります(ディレクトリなどから自動で決めることはしません)。
  - 新しいタブ(`Ctrl+Cmd+O`)は、今のタブと同じグループに入ります。
  - どのタブも `Ctrl+Cmd+M` で好きなグループへ移せます。グループ名の変更は `Ctrl+Cmd+Y` です。
  - グループの無いタブ(`Tab #3` など)は、プラグインの設定 `default_group`(既定は `misc`)に入れて扱います。
- 新しいタブは、最初から「グループ名:作業ディレクトリ名」の名前で作ります(作業ディレクトリは今のタブのフォーカスのあるペインのもの)。
  - `Ctrl+Cmd+O` は今のグループの末尾に、`Ctrl+Cmd+I` は新しいグループ(`new`、`new2`、…)として末尾に作ります。
  - nav の設定 `command_tab "キー=コマンド"`(`;` 区切りで複数)で、コマンドが動く新しいタブを今のグループに作るキーを足せます。
  - 仮の名前で作って後から付け替えることはしません。zellij の `NewTab` や CLI で作ったタブは、付いた名前のまま扱います。ただし zellij 既定の名前(`Tab #N`)のタブは「`default_group`:ディレクトリ名」に付け替えます。
- 題名の先頭に状態マーク(既定は ⏳ 🔔 ✅。プラグインの設定 `busy` / `attention` / `done` で変更)があれば、バーのグループにも一番注意が必要なもの(🔔 > ✅ > ⏳)を出します。マークを付けるのは別のツールの役目です(workspace-keeper が Claude Code の状態を付けます)。

## 導入

`install.sh` を実行すると、ビルドして次の場所に置きます(Rust が要ります。`wasm32-wasip1` は無ければ足します)。何度実行しても同じ結果になります。dotfiles では `setup.sh` から呼んでいます。

- `~/.config/zellij/plugins/tab-groups.wasm`
- `~/.config/zellij/layouts/tab-groups.kdl`(サイドバー・題名・バーを並べたレイアウト)
- `~/.cache/zellij/permissions.kdl` への権限の追記(細いサイドバーには許可の確認画面が収まらないため)

移動先の選択(`Ctrl+Cmd+M`)は同じフォルダの `tab-groups-move`、名前の変更(`Ctrl+Cmd+U` / `Y`、ダブルクリック)は `tab-groups-rename` です(どちらも Python と fzf を使う。fzf が無ければ普通の入力欄)。PATH から呼ぶので、dotfiles では `bin/` に置いています。
- 題名の変更では、ツリーの印(`↳`)と状態マーク(⏳ など)はそのまま残し、その後ろの本文だけを編集します。

## zellij の設定

dotfiles の `zellij/config.kdl` が実例です。要点は次のとおりです。

```kdl
default_layout "tab-groups"

load_plugins {
    // 裏に置く設定スロット(画面には出ない)
    "file:~/.config/zellij/plugins/tab-groups.wasm" {
        mode "nav"
        // command_tab "Ctrl q=lazygit"   // 使うときだけ。キーでコマンドが動くタブを今のグループに作る
    }
}

// h/l/n/p は、クライアント接続時にインスタンス ID 宛て(MessagePluginId)へ差し替える。
// o / i と command_tab のキーもそのときに足すので、ここには書かない
keybinds {
    shared_except "locked" {
        bind "Ctrl Super n" "Ctrl Alt n" { MessagePlugin "file:~/.config/zellij/plugins/tab-groups.wasm" { name "next"; mode "nav"; }; }
        // ほかに prev / next_group / prev_group
        bind "Ctrl Super m" "Ctrl Alt m" { Run "tab-groups-move" { floating true; close_on_exit true; width "60%"; height "40%"; x "20%"; y "20%"; }; }
        bind "Ctrl Super u" "Ctrl Alt u" { Run "tab-groups-rename" { floating true; close_on_exit true; width "60%"; height "40%"; x "20%"; y "20%"; }; }
        bind "Ctrl Super y" "Ctrl Alt y" { Run "tab-groups-rename" "--group" { floating true; close_on_exit true; width "60%"; height "40%"; x "20%"; y "20%"; }; }
    }
}
```

zellij 0.46.1 で分かった制約と対処です。

- `ZellijSharedPlugin`(`register_shared_plugin!`)として実装しているため、タブやクライアントが増えてもセッション全体で 1 インスタンスだけが動き、アタッチ時のインスタンス複製は起きません。接続したクライアントごとに `reconfigure` で H / L / N / P / O / I と `command_tab` のキーを `MessagePluginId <自分の ID>` に割り当てます(`rebind_keys` は、プラグインから送ると `KeybindPipe` の中身が落ちるので使えません)。`EventType::InitialKeybinds` も購読し、毎回の `ModeUpdate` に全キーバインド一覧が添付されるのを省いています。
- 権限は `ReadApplicationState`・`ChangeApplicationState`・`MessageAndLaunchOtherPlugins`・`RunActionsAsUser`・`Reconfigure`・`RunCommands`(command_tab のタブと、名前を変える入力欄のため)です。permissions.kdl に足りない権限があると、全部が許可待ちのまま止まります。install.sh が書き直します。

- プラグインへのキー入力では日本語が壊れます(文字コードの下位 1 バイトしか届かない)。名前の入力は、フローティングのペインで動かす `tab-groups-rename`(端末の入力欄)で受けます。
- `children` をプラグインのペインと同じ分割に直接置くと、新しいタブを作れなくなります。`children` は `pane { }` で包みます。


## テスト

`test/run.sh` は、Docker のコンテナの中で zellij を動かしてプラグインを試します。設定には、dotfiles の `zellij/` にある config.kdl とレイアウトをそのまま使います。

- コンテナの中の zellij はホストとソケットを共有しないので、ホストで動いている zellij のセッションには影響しません。
- ダミーの端末は「kitty キーボードプロトコル対応」として振る舞います。そのため Ghostty と同じ形で Ctrl+Cmd のキーを送れます。
- 新しいタブ(O / I / command_tab(テストでは Ctrl q)/ CLI。仮の名前が見えないことも)、クライアント 2 つ、裏で作ったセッション(`wk restore` と同じ)、移動(N / P / H / L)を確かめます。

```sh
tab-groups/test/run.sh                 # 全部
tab-groups/test/run.sh new_tab_basic   # 1 つだけ
```

`test/scenarios.py` にシナリオを足せます。

クライアントが 2 つ以上あるときの H / L / N / P / U / Y は、zellij の `mirror_session` の設定に従います(`true` なら全員が一緒に動き、既定の `false` なら押したクライアントだけが動きます)。

クライアントごとに `reconfigure` でキーをインスタンス ID 宛て(`MessagePluginId`)に割り当て、押したクライアントの `client_id` 付きで受け取ります。この割り当てには `Reconfigure` の権限が要ります(install.sh が permissions.kdl に書きます)。
