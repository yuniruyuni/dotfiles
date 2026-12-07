# workspace-keeper (`wk`)

> **個人用に作ったツールです。無保証で、サポートや互換性の維持もしません。** 使う場合は自己責任でお願いします。zellij 0.46.1 と Claude Code / Antigravity CLI (`agy`) の今の内部形式(`~/.claude/sessions/*.json`、transcript の jsonl、`~/.gemini/antigravity-cli/presence/*.lock`、`conversation_summaries.db`)に依存しているので、どちらかが変わると動かなくなることがあります。ライセンスは [MIT](LICENSE) です。

zellij の作業場を保存・停止し、再起動後に戻すためのツールです。

- 再起動の前に `wk save` で、動いている Claude Code / `agy` セッションと、同じ zellij セッションのシェルのタブをすべて記録して止めます。
- 再起動後に `wk restore` で、1 つの zellij セッションの中に claude / agy とシェルを 1 つ 1 タブで、元の並び順に戻します(claude / agy は `--resume`、シェルは同じディレクトリで開くだけ)。
- タブ名は、zellij プラグイン [tab-groups](../tab-groups/) の決まりに合わせて「グループ名:状態マーク 題名」にします。tab-groups が無くても動きますが、その場合はタブ名がそのまま見えるだけです。
- Claude Code / `agy` の hook から、各セッションの状態(応答中・回答待ち・完了)をタブ名に表示します。

```
wk save [--dry-run] [--force] [--timeout SEC] [-z ZELLIJ_SESSION]
wk restore [SNAPSHOT] [--dry-run] [--no-attach] [--again] [--force] [-s SESSION]
wk list [SNAPSHOT] | list --running
wk new [DIR] [-g GROUP] [--agy|--claude] [-- ARGS]   # 今のグループの末尾にエージェントのタブを作る
wk rename-tabs [--dry-run] [--current-pane] [--all]
wk adopt [ID...] [--all] [-g GROUP] [-s SESSION]   # zellij の外で動いている claude / agy を zellij のタブへ移す
wk forks [ID...] [-g GROUP]   # /fork などの裏のセッションを claude attach のタブで開く
wk install-hooks [--dry-run]   # ~/.claude/settings.json と ~/.gemini/config/hooks.json に状態マーク用の hook を足す(何度実行しても同じ)
wk hook                  # Claude Code / agy の hook から呼ぶ(stdin に hook の JSON)
```

対応している環境は Linux(WSL を含む)と macOS です。Linux はプロセスの情報を `/proc` から、macOS は `sysctl` と `ps`・`lsof` から読みます。必要なものは Python 3.9 以上(設定ファイルを読むには 3.11 以上)、zellij 0.46、Claude Code または `agy` です。設定ファイルは `~/.config/workspace-keeper/config.toml` です(無くても動きます)。

```toml
default_group = "misc"     # グループ(タブ名の「グループ名:」)の無いタブを入れるグループ
default_agent = "agy"      # wk new の既定エージェント ("claude" または "agy")
pane_title_width = 60      # 会話の題名から付けるタブの題名の最大表示幅
claude_args = ["--dangerously-skip-permissions"]   # wk new で claude に付ける引数
agy_args = ["--dangerously-skip-permissions"]      # wk new で agy に付ける引数
generate_titles = true     # ai-title の無い会話に、冒頭の発言から題名を作る(false で作らない)
title_model = "haiku"      # 題名を作るときに claude -p に渡すモデル

[marks]                    # 状態マーク(空文字にすると付けない)
busy = "⏳"
attention = "🔔"
done = "✅"
```

## 導入

dotfiles の `setup.sh` が、次の 2 つと tab-groups の導入を行います(何度実行しても同じ結果になります)。

1. `wk` に PATH を通す(dotfiles では `bin/wk` から呼んでいます)。
2. `wk install-hooks` で、`~/.claude/settings.json` に hook を足す。

## save

1. 応答中(busy)のセッションが idle になるまで待ちます。`--force` を付けると待ちません。
2. 次の内容をスナップショットに記録します。
   - `~/.claude/sessions/<pid>.json` の sessionId と cwd
   - claude の起動オプション(Linux は `/proc/<pid>/cmdline`、macOS は `sysctl` から読む。`--resume`、`--continue`、位置引数のプロンプトなどは落とします)
   - zellij のタブの位置と名前、ペインのタイトル
   - 画面のダンプ(書きかけの入力を残すため)
   - 同じ zellij セッションの、claude のいないタブ(シェルのタブ)の名前・位置・ディレクトリ
3. SIGTERM で停止します。10 秒経っても終わらなければ SIGKILL を送ります。
4. プロセスが終了し、transcript の最終行が JSON として読めることを確かめます。
5. claude のタブとシェルのタブを閉じます。claude のタブを `Ctrl y` で分割した一時的なシェルは記録せずに閉じます。全部記録できた zellij セッションは削除します。zellij 標準の resurrect が `--continue` のまま復元してしまうのを防ぐためです。
6. claude の中から実行した場合は、その claude を最後に、setsid した子プロセスから止めます。

スナップショットは `~/.local/state/workspace-keeper/snapshots/` に保存されます。最新のものは `latest` から参照できます。

## restore

- 同じ sessionId がすでに動いているセッションと、復元済みのセッションはスキップします。
- claude とシェルを 1 つ 1 タブで、保存したときの並び順に作ります。
- グループの決め方:
  - 保存時のタブ名に「グループ名:」があれば、そのグループに戻します(手で付け替えたグループ名もそのまま戻ります)。
  - 旧形式(グループのタブに claude を重ねたスタック)で保存したものは、そのタブのグループに戻します。
  - それ以外は `default_group` に入れます。
- シェルのタブは、保存時と同じディレクトリでシェルを開くだけです。そのとき動いていたコマンド(エディタや開発サーバーなど)は起動しません。
- 題名は、自分で付けた題名があればそれ、無ければ transcript の最新の会話の題名(`ai-title`、`/rename` していれば `custom-title`)にします。
- transcript に `ai-title` も `custom-title` も無い会話(Claude Code が題名を付けなかったもの)は、冒頭のユーザーの発言(最大 1500 文字)から `claude -p --model haiku` で題名を作ります。
  - 生成は裏で動く `wk gen-title` が行います。1 回応答があり、最初の発言から 60 秒たった会話が対象です。
  - 作った題名は `~/.local/state/workspace-keeper/generated-titles.json` に記録し、次からはそれを使います。あとで `ai-title` や `/rename` が付けば、そちらを優先します。
  - 失敗したときは 10 分後に作り直します。理由は `hook.log` に残ります。
- 復元先の zellij セッション:
  - `-s` で指定したもの、`config.toml` の `session_name`、今いるセッション、元のセッションの順に決めます。
  - そのセッションが無い(または EXITED の)場合は、全タブを含むレイアウトで新しく作ります。サイドバーなどは `config.kdl` の `default_layout`(tab-groups のレイアウト)のテンプレートを使います。
  - クライアントがつながっているセッションなら、1 つずつ新しいタブで開き、そのグループの末尾に動かします。
  - 動いているがクライアントが無いセッションには追加できないので、`<name>-restored` という名前で作ります。
- 起動を最大 120 秒待ちます(`--wait` で変更可)。起動しないものがあれば、画面から理由を推定して表示します。たとえばホームディレクトリのように信頼が記録されないフォルダでは、信頼確認で止まるのでそう表示します。止まっているものがすべて信頼確認待ちなら、待たずに先へ進みます。
- 動き出したかどうかは、あとから `wk list` の `running` / `not-running` で確認できます。

## new

`wk new [DIR]` を zellij の中で実行すると、今のタブのグループ(`-g` で指定も可)の末尾に、DIR(省略時は今のディレクトリ)で claude を開いた新しいタブを作ります。claude には `config.toml` の `claude_args`(既定は無し)を付けます。claude はシェルの中で起動するので、終わるとそのタブはシェルに戻ります(restore も同じ)。タブ名は最初は「グループ名:claude」で、会話に題名が付くと hook がその題名に変えます。

## adopt

`wk adopt` は、zellij の外(普通の端末や IDE の端末など)で動き始めた claude を、zellij の中へ移します。

1. 対象を選びます。session id の先頭か pid を指定するか、`--all` で全部にします。何も指定しないときは、1 つならそれを、複数なら fzf で選びます(Tab で複数選択)。
2. save と同じく、応答中なら終わるまで待ってから止め、transcript が読めることを確かめます。元の端末の claude は終了します。
3. restore と同じく、zellij の中の新しいタブで `--resume` します。グループは `-g` で指定したもの、無ければ zellij の中から実行したときは今のタブのグループ、それ以外は `default_group` です。

再起動用のスナップショット(`latest`)は変えません。移したものの記録は `snapshots/<日時>-adopt.json` に残ります。`wk adopt` を実行している claude 自身は移せないので、シェルから実行してください。

## forks

Claude Code の `/fork`(と `claude --bg`)は、会話を「裏のセッション」として Claude Code の常駐プロセスの下に立ち上げます。どの端末で開くかを決める設定は無いので、wk がそれを `claude attach <id>` のタブで開きます。

- `/fork` で作られた fork は、SessionStart の hook(`source: "fork"`)で検知して、自動でタブを開きます。
- `wk forks` は、まだタブの無い裏のセッション(`claude --bg` で作ったものなど)をまとめて開きます。

- fork 元のタブ(fork の名前「元の題名 ⑂ …」「元の題名 (2)」から探す)の直下に、子(`↳`)として置きます。題名は「⑂ …」「(2)」の部分だけにし、tab-groups のサイドバーではツリーで表示されます。元のタブが見つからなければ、今のタブのグループ(無ければ `default_group`)の末尾に置きます。`-g` でグループを指定したときも末尾です。
- 題名は Claude Code が付けた fork の名前、状態マークは `claude agents --json` の状態(応答中・回答待ち)と hook の記録(完了・未読)から付けます。
- save は fork のタブも記録し、`claude stop <id>` で止めます(会話は残ります)。restore は `claude attach <id>` のタブで開き直します。

## 状態マーク

`~/.claude/settings.json` の hook(UserPromptSubmit、PostToolUse、Stop、Notification、SessionStart、SessionEnd)から `wk hook` を呼ぶと、タブ名の題名の前に状態マークが付きます(`vtuber:⏳ 題名`)。

```json
{
  "hooks": {
    "Stop": [{ "hooks": [{ "type": "command", "command": "wk hook", "async": true, "timeout": 10 }] }]
  }
}
```

(UserPromptSubmit・PostToolUse・Notification・SessionStart・SessionEnd にも同じものを書きます。)

| マーク | 状態 | 付くとき |
|---|---|---|
| ⏳ | 応答中 | プロンプトの送信、ツールの実行 |
| 🔔 | 回答待ち | 許可や質問の通知(Notification)。60 秒放置の通知(idle_prompt)では付けません |
| ✅ | 完了・未読 | 応答が終わったとき(Stop)。そのペインを見ている間は付けません。見たあとは、どこかで hook が動いたときに消えます |

- 下のバーのグループには、中のタブのうち一番注意が必要な状態(🔔 > ✅ > ⏳ の順)のマークが付きます(今見ているタブは数えません)。
- 題名は会話の題名(`ai-title`、`/rename` していれば `custom-title`)にします。自分で付けた題名は残し、マークだけを付けます(`rename-tabs --all` で上書きします)。このツールが付けた名前は `~/.local/state/workspace-keeper/auto-tab-names.json` に記録して区別しています。
- 1 つのタブに claude が 2 つ以上あるとき(旧形式のスタック)は、従来どおりペイン名にマーク、タブ名に「マーク グループ名」を付けます。
- 状態は `~/.local/state/workspace-keeper/status/<session_id>` に保存します。
- マークは `config.toml` の `[marks]` で変えられます。空文字にすると付きません。
- Notification の中身は、`~/.local/state/workspace-keeper/hook.log` に記録します。
- hook は `async: true` で動くので、claude の動作は止まりません。

## 注意

- zellij のバックグラウンドセッション(クライアント未接続)では `action new-tab` / `new-pane` が効きません。そのため、新しくセッションを作るときは KDL レイアウトを渡して作ります。
- zellij 0.46.1 では、セッションマネージャーで別のセッションに切り替えると、離れた側のセッションが落ちることがあります。そのため、このツールは 1 つの zellij セッションの中で、タブ名でグループを分けます。
