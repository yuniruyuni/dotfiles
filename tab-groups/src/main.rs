//! tab-groups: zellij のタブを「グループ:題名」の名前でまとめて表示する。
//!
//! 同じ wasm を設定の `mode` で 3 通りに使う。
//! - `groups`: 画面下の 1 行。zellij 標準の compact-bar と同じ見た目と動きで、
//!   タブの代わりにグループを並べる。
//! - `tabs`:   左の縦長の領域。今のグループのタブだけを上下に並べる。
//! - `title`:  作業領域の上の 1 行。今のタブの題名を省略せずに出す(サイドバーに収まらない分の補い)。
//! - `nav`:    `load_plugins` で裏に常駐させ、キー(MessagePlugin)を受けて移動・名前の変更をする。
//!   (タブの作成は tab-groups-new が行う。プラグインは複数インスタンスで動きうるため。)
//!   `groups` / `tabs` はタブごとに 1 つずつ置かれるので、キーを受けるのはこれだけにする。
//!
//! タブ名の `:` より前がグループ名。`:` が無いタブは `default_group` に入れる。
//! 題名の先頭に状態マーク(busy / attention / done)があれば、グループにも集約して出す。

use std::collections::BTreeMap;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use zellij_tile::prelude::actions::Action;
use zellij_tile::prelude::*;

#[derive(Default, PartialEq, Clone, Copy)]
enum Mode {
    #[default]
    Groups,
    Tabs,
    Title,
    Nav,
}

/// 下のバーの、クリックやホバーの対象になる範囲
#[derive(Clone, PartialEq, Debug)]
enum Region {
    Mode,
    Group(String),
}

#[derive(Default)]
struct State {
    mode: Mode,
    sep: char,
    default_group: String,
    /// (マーク, 優先度)。優先度が高いものほど、グループに集約したときに勝つ。
    marks: Vec<(String, u8)>,
    tabs: Vec<TabInfo>,
    mode_info: Option<ModeInfo>,
    /// 裏で常駐している nav のプラグイン ID(load_plugins で読み込まれ、画面には出ない)
    nav_id: Option<u32>,
    /// nav: グループごとに最後に見ていたタブの tab_id
    last_in_group: BTreeMap<String, usize>,
    /// groups: 描画した範囲 (開始列, 終了列, 対象)
    regions: Vec<(usize, usize, Region)>,
    /// tabs: 描画した行と、そのタブの position
    rows: Vec<(usize, usize)>,
    /// マウスが乗っているもの(groups は Region、tabs はタブの position)
    hover_region: Option<Region>,
    hover_tab: Option<usize>,
    permitted: bool,
    /// nav のキーを自分のプラグイン ID 宛てに差し替えたか
    keys_bound: bool,
    /// nav: クライアントごとの、直前に見ていた(新しいタブの印が付いていない)タブのグループ。
    /// 新しいタブを、それを開いたクライアントがいたグループに入れるのに使う
    last_group: BTreeMap<ClientId, String>,
    /// nav: タブの position ごとの、ターミナルのペイン ID(新しいタブの cwd を調べるのに使う)
    terminal_panes: BTreeMap<usize, u32>,
    /// nav: 新しいタブを開くキーと、そのタブで動かすコマンド(設定の `command_tab`。「キー=コマンド」を ; 区切り)
    command_keys: Vec<(String, String)>,
    /// nav: シェルのペインをコマンドのペインに置き換える予定の新しいタブ (tab_id, コマンド, cwd, 作る前からあったペイン)
    pending_commands: Vec<(usize, String, Option<String>, std::collections::BTreeSet<u32>)>,
    /// nav: 整え終えた新しいタブ(同じタブを二度扱わないため)
    adopted: std::collections::BTreeSet<usize>,
    /// nav: 名前の変更中の状態
    renaming: Option<Renaming>,
    /// tabs: zellij が右端に境界線の桁を取っているとき true(そのときは自分では縦線を描かない)
    zellij_edge: bool,
    /// title: zellij が下端に境界線の行を取っているとき true(そのときは自分では横線を描かない)
    zellij_bottom: bool,
    /// groups: 画面下に置くとき true。線を上の行に、バーを下の行に描く(設定の `position "bottom"`)
    bottom: bool,
    /// tabs: 縦線を `├` にする行(題名の下の横線と同じ高さ)。
    /// groups: 下の横線を `┬` にする桁(サイドバーの縦線と同じ位置)。どちらも設定の `junction`
    junction: Option<usize>,
}

register_plugin!(State);

/// 新しいタブの印。キーの割り当てで zellij の NewTab にこの名前を付けると、nav が
/// 「グループ名:作業ディレクトリ名」に付け替えて、グループの末尾へ動かす。
/// - "+tab": 直前に見ていたタブのグループに入れる(zellij 既定の「Tab #N」も同じ扱い)
/// - "+group": 新しいグループ(new, new2, …)を作る
const PERMISSIONS: &[PermissionType] = &[
    PermissionType::ReadApplicationState,
    PermissionType::ChangeApplicationState,
    PermissionType::MessageAndLaunchOtherPlugins,
    PermissionType::RunActionsAsUser,
    // nav のキーを自分のプラグイン ID 宛てに差し替える(reconfigure)ため。
    // 権限は install.sh が permissions.kdl に書く。足りないと全部の権限が許可待ちのまま止まるので、
    // 権限を増やしたら install.sh も合わせる
    PermissionType::Reconfigure,
    // command_tab のタブで、シェルをコマンドのペインに置き換えるため
    PermissionType::RunCommands,
];
/// nav が受けるキー(Ctrl+Super / Ctrl+Alt と組み合わせる)と、メッセージの名前。config.kdl と揃える
const NAV_KEYS: &[(char, &str)] = &[
    ('h', "prev_group"),
    ('l', "next_group"),
    ('n', "next"),
    ('p', "prev"),
    ('u', "rename_tab"),
    ('y', "rename_group"),
    ('o', "new_tab"),
    ('i', "new_group"),
];
const NEW_TAB: &str = "+tab";
const NEW_GROUP: &str = "+group";

#[derive(PartialEq)]
enum NewTabKind {
    InGroup,
    NewGroup,
}

fn new_tab_kind(name: &str) -> Option<NewTabKind> {
    let n = name.trim();
    if n == NEW_GROUP {
        Some(NewTabKind::NewGroup)
    } else if n == NEW_TAB || (n.starts_with("Tab #") && n[5..].chars().all(|c| c.is_ascii_digit())) {
        Some(NewTabKind::InGroup)
    } else {
        None
    }
}

/// グループ名の入力中に、タブ名の先頭に置く印
const EDIT_MARK: &str = "✎";
/// 題名の先頭のこの印の数が、ツリーの深さ(直前のタブの子・孫)
const CHILD_MARK: char = '↳';

/// 題名を (ツリーの深さ, 印を除いた題名) に分ける。
fn split_tree(title: &str) -> (usize, &str) {
    let mut rest = title.trim_start();
    let mut depth = 0;
    while let Some(r) = rest.strip_prefix(CHILD_MARK) {
        depth += 1;
        rest = r.trim_start();
    }
    (depth, rest)
}
/// タブを別のグループへ移すとき、移し先のグループ名の入力中にタブ名の先頭に置く印
const MOVE_MARK: &str = "→";

enum RenameKind {
    Move { title: String },
    Tab { prefix: String, mark: Option<String> },
    Group { group: String },
}

struct Renaming {
    kind: RenameKind,
    /// 入力を受けているタブ
    tab_id: usize,
    /// やめたときに戻す名前
    originals: Vec<(usize, String)>,
    /// RenameTab モードに入ったのを見届けたら true(入る前のモード変更で終わらせないため)
    entered: bool,
}

impl ZellijPlugin for State {
    fn load(&mut self, cfg: BTreeMap<String, String>) {
        self.mode = match cfg.get("mode").map(String::as_str) {
            Some("tabs") => Mode::Tabs,
            Some("title") => Mode::Title,
            Some("nav") => Mode::Nav,
            _ => Mode::Groups,
        };
        self.sep = cfg.get("separator").and_then(|s| s.chars().next()).unwrap_or(':');
        self.default_group = cfg.get("default_group").cloned().unwrap_or_else(|| "misc".into());
        let mark = |k: &str, d: &str| cfg.get(k).cloned().unwrap_or_else(|| d.to_string());
        self.marks = vec![
            (mark("attention", "🔔"), 3),
            (mark("done", "✅"), 2),
            (mark("busy", "⏳"), 1),
        ];
        self.marks.retain(|(m, _)| !m.is_empty());
        self.junction = cfg.get("junction").and_then(|v| v.parse().ok());
        self.command_keys = cfg
            .get("command_tab")
            .map(|v| {
                v.split(';')
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, c)| (k.trim().to_string(), c.trim().to_string()))
                    .filter(|(k, c)| !k.is_empty() && !c.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        self.bottom = cfg.get("position").map(|v| v == "bottom").unwrap_or(false);
        request_permission(PERMISSIONS);
        subscribe(&[
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::ModeUpdate,
            EventType::Mouse,
            EventType::PermissionRequestResult,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                if self.mode == Mode::Nav && !self.keys_bound {
                    self.keys_bound = true;
                    self.bind_keys_to_self();
                }
                self.permitted = true;
                if self.mode != Mode::Nav {
                    // Alt+h/l などでフォーカスが入らないようにする(クリックは届く)
                    set_selectable(false);
                }
                true
            }
            Event::TabUpdate(tabs) => {
                self.tabs = tabs;
                self.tabs.sort_by_key(|t| t.position);
                if self.mode == Mode::Nav {
                    self.adopt_new_tabs();
                    // 各クライアントが今見ているグループを覚える(新しいタブの印のタブは除く)
                    for t in &self.tabs {
                        if new_tab_kind(&t.name).is_some() {
                            continue;
                        }
                        let g = self.split(&t.name).0;
                        for c in self.focusing_clients(t) {
                            self.last_group.insert(c, g.clone());
                        }
                    }
                }
                if let Some(t) = self.tabs.iter().find(|t| t.active) {
                    if new_tab_kind(&t.name).is_none() {
                        let g = self.split(&t.name).0;
                        self.last_in_group.insert(g, t.tab_id);
                    }
                }
                self.mode != Mode::Nav
            }
            Event::PaneUpdate(manifest) => {
                if self.mode == Mode::Nav {
                    self.terminal_panes = manifest
                        .panes
                        .iter()
                        .filter_map(|(pos, ps)| {
                            let tiled = || ps.iter().filter(|p| !p.is_plugin && !p.is_floating);
                            tiled().find(|p| p.is_focused).or_else(|| tiled().next()).map(|p| (*pos, p.id))
                        })
                        .collect();
                    self.adopt_new_tabs();
                    self.run_pending_commands(&manifest);
                }
                let me = get_plugin_ids().plugin_id;
                let all: Vec<&PaneInfo> = manifest.panes.values().flatten().collect();
                let mine = all.iter().find(|p| p.is_plugin && p.id == me);
                let edge = mine.map(|p| p.pane_content_columns < p.pane_columns).unwrap_or(false);
                let bottom = mine.map(|p| p.pane_content_rows < p.pane_rows).unwrap_or(false);
                let redraw = (edge != self.zellij_edge && self.mode == Mode::Tabs)
                    || (bottom != self.zellij_bottom && self.mode == Mode::Title);
                self.zellij_edge = edge;
                self.zellij_bottom = bottom;
                let url = mine.and_then(|p| p.plugin_url.clone());
                if let Some(url) = url {
                    self.nav_id = all
                        .iter()
                        .find(|p| {
                            p.is_plugin
                                && p.is_suppressed
                                && p.id != me
                                && p.plugin_url.as_deref() == Some(url.as_str())
                        })
                        .map(|p| p.id);
                }
                redraw
            }
            Event::ModeUpdate(info) => {
                self.mode_info = Some(info);
                if self.mode == Mode::Nav {
                    self.on_mode_change();
                }
                self.mode != Mode::Nav
            }
            Event::Mouse(m) => self.mouse(m),
            _ => false,
        }
    }

    fn pipe(&mut self, msg: PipeMessage) -> bool {
        // キーは bind_keys_to_self で自分のプラグイン ID 宛て(MessagePluginId)にしてあるので、
        // 押したクライアントのインスタンスにだけ、1 回だけ届く。
        if self.mode != Mode::Nav {
            return false;
        }
        match msg.name.as_str() {
            "next" => self.step_tab(1),
            "prev" => self.step_tab(-1),
            "next_group" => self.step_group(1),
            "prev_group" => self.step_group(-1),
            "rename_tab" => self.rename_tab(msg.payload.as_deref()),
            "rename_group" => self.rename_group(msg.payload.as_deref()),
            "move_tab" => self.move_tab_to_group(),
            "new_tab" => self.create_tab(NewTabKind::InGroup, None),
            "new_group" => self.create_tab(NewTabKind::NewGroup, None),
            "new_command_tab" => self.create_tab(NewTabKind::InGroup, msg.payload),
            "goto_group" => {
                if let Some(g) = msg.payload {
                    self.goto_group(&g);
                }
            }
            _ => {}
        }
        false
    }

    fn render(&mut self, rows: usize, cols: usize) {
        if !self.permitted {
            return;
        }
        match self.mode {
            Mode::Groups => self.render_groups(rows, cols),
            Mode::Tabs => self.render_tabs(rows, cols),
            Mode::Title => self.render_title(rows, cols),
            Mode::Nav => {}
        }
    }
}

// ---------------------------------------------------------------- タブ名とグループ

impl State {
    /// タブ名を (グループ名, 題名) に分ける。
    fn split(&self, name: &str) -> (String, String) {
        if name.starts_with(EDIT_MARK) || name.starts_with(MOVE_MARK) {
            return (name.to_string(), String::new());
        }
        match name.split_once(self.sep) {
            Some((g, t)) if !g.trim().is_empty() => (g.trim().to_string(), t.trim().to_string()),
            _ => (self.default_group.clone(), name.trim().to_string()),
        }
    }

    fn mark_of(&self, title: &str) -> Option<(&str, u8)> {
        let title = split_tree(title).1;
        self.marks
            .iter()
            .find(|(m, _)| title.starts_with(m.as_str()))
            .map(|(m, p)| (m.as_str(), *p))
    }

    /// グループ名を、タブに初めて出てくる順に並べる。
    fn groups(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for t in &self.tabs {
            let g = self.split(&t.name).0;
            if !out.contains(&g) {
                out.push(g);
            }
        }
        out
    }

    fn tabs_in(&self, group: &str) -> Vec<&TabInfo> {
        self.tabs.iter().filter(|t| self.split(&t.name).0 == group).collect()
    }

    fn active(&self) -> Option<&TabInfo> {
        self.tabs.iter().find(|t| t.active)
    }

    fn active_group(&self) -> Option<String> {
        self.active().map(|t| self.split(&t.name).0)
    }

    /// グループの中で一番注意が必要なマーク。今見ているタブは数えない。
    fn group_mark(&self, group: &str) -> Option<String> {
        self.tabs_in(group)
            .into_iter()
            .filter(|t| !t.active)
            .filter_map(|t| {
                let title = self.split(&t.name).1;
                self.mark_of(&title).map(|(m, p)| (m.to_string(), p))
            })
            .max_by_key(|(_, p)| *p)
            .map(|(m, _)| m)
    }
}

// ---------------------------------------------------------------- 移動

impl State {
    fn switch_to(&self, t: &TabInfo) {
        switch_tab_to(t.position as u32 + 1);
    }

    fn step_tab(&self, d: isize) {
        let Some(g) = self.active_group() else { return };
        let list = self.tabs_in(&g);
        let Some(i) = list.iter().position(|t| t.active) else { return };
        let n = list.len() as isize;
        if n < 2 {
            return;
        }
        self.switch_to(list[((i as isize + d).rem_euclid(n)) as usize]);
    }

    fn step_group(&self, d: isize) {
        let groups = self.groups();
        let Some(cur) = self.active_group() else { return };
        let Some(i) = groups.iter().position(|g| *g == cur) else { return };
        let n = groups.len() as isize;
        if n < 2 {
            return;
        }
        self.goto_group(&groups[((i as isize + d).rem_euclid(n)) as usize].clone());
    }

    /// そのグループで最後に見ていたタブを開く。覚えていなければ先頭のタブ。
    fn goto_group(&self, g: &str) {
        let list = self.tabs_in(g);
        let target = self
            .last_in_group
            .get(g)
            .and_then(|id| list.iter().find(|t| t.tab_id == *id))
            .or(list.first());
        if let Some(t) = target {
            self.switch_to(t);
        }
    }

    // ------------------------------------------------ キーの割り当て
    //
    // config.kdl の MessagePlugin(URL 宛て)は、つないでいるクライアントの数だけあるインスタンス全部に届き、
    // 誰が押したかも分からない。そのため、押していないクライアントのタブまで動いてしまう。
    // MessagePluginId(プラグイン ID 宛て)なら、押したクライアントのインスタンスにだけ届く。ただしプラグイン ID は
    // 起動するまで分からないので、nav が起動したときに自分の ID 宛てへ割り当てを差し替える。
    // こうすると、どのタブを見るかは zellij の mirror_session の設定どおりになる(true なら全員、false なら押した人だけ)。
    // 差し替えられなかった場合(権限が無いなど)は、config.kdl の割り当てがそのまま使われる。

    fn bind_keys_to_self(&self) {
        // rebind_keys は Action をプラグインから送るときに KeybindPipe の中身(名前や ID)が落ちるので、
        // KDL の文字列で渡せる reconfigure を使う(既存の設定に重ねられる)
        let me = get_plugin_ids().plugin_id;
        let binds: String = NAV_KEYS
            .iter()
            .map(|(ch, name)| {
                format!(
                    "        bind \"Ctrl Super {ch}\" \"Ctrl Alt {ch}\" {{ MessagePluginId {me} {{ name \"{name}\"; }}; }}\n"
                )
            })
            .chain(self.command_keys.iter().map(|(key, cmd)| {
                let esc = |v: &str| v.replace('\\', "\\\\").replace('"', "\\\"");
                format!(
                    "        bind \"{}\" {{ MessagePluginId {me} {{ name \"new_command_tab\"; payload \"{}\"; }}; }}\n",
                    esc(key),
                    esc(cmd)
                )
            }))
            .collect();
        reconfigure(format!("keybinds {{\n    shared_except \"locked\" {{\n{binds}    }}\n}}\n"), false);
    }

    // ------------------------------------------------ 新しいタブ
    //
    // キー(O / I / command_tab)は押したクライアントのインスタンスにだけ届くので、create_tab が最初から
    // 正しい名前で 1 つだけ作る。zellij の NewTab や CLI で「+tab」「+group」の名前で作られたタブ
    // (差し替え前の予備の割り当てなど)は、adopt_new_tabs が後から名前と位置を整える。

    /// 新しいタブを、最初から「グループ名:ディレクトリ名」の名前で作り、グループの最後のタブの次へ置く。
    /// cwd は今のタブでフォーカスのあるペインのもの。command があれば、そのタブのシェルをコマンドに置き換える。
    fn create_tab(&mut self, kind: NewTabKind, command: Option<String>) {
        let Some(cur) = self.active().cloned() else { return };
        let cwd = self
            .terminal_panes
            .get(&cur.position)
            .and_then(|p| get_pane_cwd(PaneId::Terminal(*p)).ok())
            .map(|p| p.to_string_lossy().into_owned());
        let title = cwd
            .as_deref()
            .and_then(|c| c.trim_end_matches('/').rsplit('/').next())
            .filter(|s| !s.is_empty())
            .unwrap_or("shell")
            .to_string();
        let group = match kind {
            NewTabKind::NewGroup => {
                let groups = self.groups();
                (1..)
                    .map(|i| if i == 1 { "new".to_string() } else { format!("new{}", i) })
                    .find(|n| !groups.contains(n))
                    .unwrap()
            }
            NewTabKind::InGroup => self.split(&cur.name).0,
        };
        let before: std::collections::BTreeSet<u32> = self.terminal_panes.values().copied().collect();
        let Some(id) = new_tab(Some(format!("{}{}{}", group, self.sep, title)), cwd.clone()) else {
            return;
        };
        // 新しいタブは末尾にできる。同じグループの最後のタブの次へ動かす
        let last = self.tabs.iter().filter(|t| self.split(&t.name).0 == group).map(|t| t.position).max();
        if let Some(l) = last {
            if l + 1 < self.tabs.len() {
                run_action(
                    Action::MoveTabToPosition { id: id as u64, position: (l + 1) as u64 },
                    BTreeMap::new(),
                );
            }
        }
        if let Some(cmd) = command {
            self.pending_commands.push((id, cmd, cwd, before));
        }
    }

    /// 新しいタブのペインが見えたら、そのシェルをコマンドのペインに置き換える。
    fn run_pending_commands(&mut self, manifest: &PaneManifest) {
        if self.pending_commands.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_commands);
        for (tab_id, cmd, cwd, before) in pending {
            // そのタブの position(TabUpdate が先に届いている必要がある)で、作る前に無かったペインを探す
            let pane = self
                .tabs
                .iter()
                .find(|t| t.tab_id == tab_id)
                .and_then(|t| manifest.panes.get(&t.position))
                .and_then(|ps| {
                    ps.iter().find(|p| !p.is_plugin && !p.is_floating && !before.contains(&p.id))
                });
            let Some(pane) = pane else {
                self.pending_commands.push((tab_id, cmd, cwd, before));
                continue;
            };
            let mut words = cmd.split_whitespace().map(String::from);
            let Some(path) = words.next() else { continue };
            let run = CommandToRun { path: path.into(), args: words.collect(), cwd: cwd.map(Into::into), ..Default::default() };
            open_command_pane_in_place_of_pane_id(PaneId::Terminal(pane.id), run, true, BTreeMap::new());
        }
    }

    /// そのタブを今見ているクライアント。このインスタンスのクライアントは active で、
    /// ほかのクライアントは other_focused_clients で分かる。
    ///
    /// プラグインはクライアントごとなどに複数のインスタンスで動き、インスタンスの「自分のクライアント」が
    /// 実際に操作しているクライアントとは限らない(例: セッションを裏で作ったときのクライアント)。
    /// そのため「自分のクライアントが見ているか」ではなく、誰が見ているかで判断する。
    fn focusing_clients(&self, t: &TabInfo) -> Vec<ClientId> {
        let mut out = t.other_focused_clients.clone();
        if t.active {
            out.push(get_plugin_ids().client_id);
        }
        out.sort();
        out.dedup();
        out
    }

    fn adopt_new_tabs(&mut self) {
        // 誰かが見ている新しいタブ(NewTab はそれを押したクライアントを新しいタブへ移す)を整える。
        // どのインスタンスも同じ情報から同じ結果を出すので、複数のインスタンスが行っても結果は 1 つになる

        // 整え済みの印は、名前の付け替えが反映されるまでの二重処理よけ。zellij は閉じたタブの ID を
        // 次の新しいタブに使い回すので、付け替えが済んだタブや、もう無いタブの ID は忘れる
        let still_new: std::collections::BTreeSet<usize> = self
            .tabs
            .iter()
            .filter(|t| new_tab_kind(&t.name).is_some())
            .map(|t| t.tab_id)
            .collect();
        self.adopted.retain(|id| still_new.contains(id));

        let pending: Vec<(usize, usize, NewTabKind, Option<ClientId>)> = self
            .tabs
            .iter()
            .filter(|t| !self.adopted.contains(&t.tab_id))
            .filter_map(|t| {
                let who = self.focusing_clients(t);
                if who.is_empty() {
                    return None;
                }
                new_tab_kind(&t.name).map(|k| (t.tab_id, t.position, k, who.first().copied()))
            })
            .collect();
        for (tab_id, position, kind, who) in pending {
            // 新しいタブのペインがまだ見えていなければ、次の更新で扱う(cwd が要るため)
            let Some(pane) = self.terminal_panes.get(&position) else { continue };
            let cwd = get_pane_cwd(PaneId::Terminal(*pane)).ok().map(|p| p.to_string_lossy().into_owned());
            let title = cwd
                .as_deref()
                .and_then(|c| c.trim_end_matches('/').rsplit('/').next())
                .filter(|s| !s.is_empty())
                .unwrap_or("shell")
                .to_string();
            let group = match kind {
                NewTabKind::NewGroup => {
                    let groups = self.groups();
                    (1..)
                        .map(|i| if i == 1 { "new".to_string() } else { format!("new{}", i) })
                        .find(|n| !groups.contains(n))
                        .unwrap()
                }
                NewTabKind::InGroup => who
                    .and_then(|c| self.last_group.get(&c).cloned())
                    .unwrap_or_else(|| self.default_group.clone()),
            };
            self.adopted.insert(tab_id);
            rename_tab_with_id(tab_id as u64, format!("{}{}{}", group, self.sep, title));
            // 同じグループの最後のタブの次へ(新しいグループなら末尾のまま)
            let last = self
                .tabs
                .iter()
                .filter(|t| t.tab_id != tab_id && self.split(&t.name).0 == group)
                .map(|t| t.position)
                .max();
            if let Some(l) = last {
                let target = if l < position { l + 1 } else { l };
                if target != position {
                    run_action(
                        Action::MoveTabToPosition { id: tab_id as u64, position: target as u64 },
                        BTreeMap::new(),
                    );
                }
            }
        }
    }

    // ------------------------------------------------ 名前の変更
    //
    // zellij 0.46.1 はプラグインへのキー入力で日本語の文字を壊す(文字コードの下位 1 バイトしか届かない)。
    // そのため入力は zellij 自身のタブ名の入力(RenameTab モード。日本語も通る)で受ける。
    // 入力はタブ名の末尾に足されるので、入る前にタブ名を「入力欄」の形にしておき、
    // モードが戻ったところで、入力された部分を取り出して正しい名前に組み立て直す。

    /// 今のタブ(payload に tab_id があればそのタブ)の題名を変える。
    /// タブ名を「グループ名:」にしてから入力に入るので、打った文字がそのまま題名になる。
    fn rename_tab(&mut self, target: Option<&str>) {
        let tab = match target.and_then(|t| t.parse::<usize>().ok()) {
            Some(id) => self.tabs.iter().find(|t| t.tab_id == id),
            None => self.active(),
        };
        let Some(t) = tab.cloned() else { return };
        if !t.active {
            self.switch_to(&t);
        }
        let (g, title) = self.split(&t.name);
        let mark = self.mark_of(&title).map(|(m, _)| m.to_string());
        let depth = split_tree(&title).0;
        let prefix = format!("{}{}{}", g, self.sep, format!("{} ", CHILD_MARK).repeat(depth));
        rename_tab_with_id(t.tab_id as u64, prefix.clone());
        self.renaming = Some(Renaming {
            kind: RenameKind::Tab { prefix, mark },
            tab_id: t.tab_id,
            originals: vec![(t.tab_id, t.name.clone())],
            entered: false,
        });
        switch_to_input_mode(&InputMode::RenameTab);
    }

    /// 今のグループ(payload にグループ名があればそのグループ)の名前を変える。
    /// 今のタブの名前を「✎」にしてから入力に入る。打っている間は「✎打った名前」が
    /// 仮のグループとして見え、確定するとグループの全タブの名前を付け替える。
    fn rename_group(&mut self, target: Option<&str>) {
        let g = match target {
            Some(g) => g.to_string(),
            None => match self.active_group() {
                Some(g) => g,
                None => return,
            },
        };
        let list: Vec<TabInfo> = self.tabs_in(&g).into_iter().cloned().collect();
        let Some(t) = list.iter().find(|t| t.active).or(list.first()).cloned() else { return };
        if !t.active {
            self.switch_to(&t);
        }
        rename_tab_with_id(t.tab_id as u64, EDIT_MARK.to_string());
        self.renaming = Some(Renaming {
            kind: RenameKind::Group { group: g },
            tab_id: t.tab_id,
            originals: list.iter().map(|t| (t.tab_id, t.name.clone())).collect(),
            entered: false,
        });
        switch_to_input_mode(&InputMode::RenameTab);
    }

    /// 今のタブを別のグループへ移す。移し先のグループ名を入力する(今あるグループでも、新しい名前でもよい)。
    /// 打っている間は「→打った名前」が仮のグループとして見える。
    fn move_tab_to_group(&mut self) {
        let Some(t) = self.active().cloned() else { return };
        let title = self.split(&t.name).1;
        rename_tab_with_id(t.tab_id as u64, MOVE_MARK.to_string());
        self.renaming = Some(Renaming {
            kind: RenameKind::Move { title },
            tab_id: t.tab_id,
            originals: vec![(t.tab_id, t.name.clone())],
            entered: false,
        });
        switch_to_input_mode(&InputMode::RenameTab);
    }

    /// tab_id のタブを、グループ g の最後のタブの次へ動かす(g にほかのタブが無ければ末尾へ)。
    fn move_to_group_end(&self, tab_id: usize, g: &str) {
        let Some(cur) = self.tabs.iter().find(|t| t.tab_id == tab_id).map(|t| t.position) else { return };
        let last = self
            .tabs
            .iter()
            .filter(|t| t.tab_id != tab_id && self.split(&t.name).0 == g)
            .map(|t| t.position)
            .max();
        let target = match last {
            Some(l) if l < cur => l + 1,
            Some(l) => l,
            None => self.tabs.len().saturating_sub(1),
        };
        if target != cur {
            run_action(
                Action::MoveTabToPosition { id: tab_id as u64, position: target as u64 },
                BTreeMap::new(),
            );
        }
    }

    /// モードが変わるたびに呼ぶ。名前の入力が終わっていたら、名前を組み立て直す。
    fn on_mode_change(&mut self) {
        let typing = self.mode_info.as_ref().map(|i| i.mode == InputMode::RenameTab).unwrap_or(false);
        let Some(r) = self.renaming.as_mut() else { return };
        if typing {
            r.entered = true;
            return;
        }
        if !r.entered {
            return;
        }
        let r = self.renaming.take().unwrap();
        // 入力の結果は、キャッシュではなく zellij から直接読む(TabUpdate より先にここへ来ることがある)
        let now = get_tab_info(r.tab_id).map(|t| t.name).unwrap_or_default();
        let restore = |r: &Renaming| {
            for (id, name) in &r.originals {
                rename_tab_with_id(*id as u64, name.clone());
            }
        };
        match &r.kind {
            RenameKind::Move { title } => {
                let typed: String = now
                    .strip_prefix(MOVE_MARK)
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .filter(|c| *c != self.sep)
                    .collect();
                if typed.is_empty() {
                    restore(&r);
                } else {
                    rename_tab_with_id(r.tab_id as u64, format!("{}{}{}", typed, self.sep, title));
                    self.move_to_group_end(r.tab_id, &typed);
                    self.last_in_group.insert(typed, r.tab_id);
                }
            }
            RenameKind::Tab { prefix, mark } => {
                let prefix = prefix.clone();
                let typed = now.strip_prefix(&prefix).unwrap_or("").trim().to_string();
                if typed.is_empty() {
                    restore(&r); // Esc、または何も打たなかった
                } else {
                    let mark = mark.as_ref().map(|m| format!("{} ", m)).unwrap_or_default();
                    rename_tab_with_id(r.tab_id as u64, format!("{}{}{}", prefix, mark, typed));
                }
            }
            RenameKind::Group { group } => {
                let typed: String = now
                    .strip_prefix(EDIT_MARK)
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .filter(|c| *c != self.sep)
                    .collect();
                if typed.is_empty() {
                    restore(&r);
                } else {
                    for (id, name) in &r.originals {
                        let title = self.split(name).1;
                        rename_tab_with_id(*id as u64, format!("{}{}{}", typed, self.sep, title));
                    }
                    if let Some(last) = self.last_in_group.remove(group) {
                        self.last_in_group.insert(typed, last);
                    }
                }
            }
        }
        // Esc で抜けると zellij はタブのモードに入るので、通常に戻す
        switch_to_input_mode(&InputMode::Normal);
    }

    /// 最後に見ていたタブは裏の nav が覚えているので、グループ間の移動はそちらに頼む。
    fn ask_nav(&self, name: &str, payload: Option<&str>) {
        match self.nav_id {
            Some(id) => {
                let mut m = MessageToPlugin::new(name).with_destination_plugin_id(id);
                if let Some(p) = payload {
                    m = m.with_payload(p);
                }
                pipe_message_to_plugin(m);
            }
            None => match (name, payload) {
                ("goto_group", Some(g)) => {
                    if let Some(t) = self.tabs_in(g).first() {
                        self.switch_to(t);
                    }
                }
                ("next_group", _) => self.step_group(1),
                ("prev_group", _) => self.step_group(-1),
                _ => {}
            },
        }
    }

    fn mouse(&mut self, m: Mouse) -> bool {
        match self.mode {
            Mode::Groups => self.mouse_groups(m),
            Mode::Tabs => self.mouse_tabs(m),
            Mode::Title | Mode::Nav => false,
        }
    }

    /// compact-bar と同じ: クリックで切り替え、ホイールで前後に移る、
    /// モード表示をクリックすると元のモードに戻る。
    /// バーを描いている行(下に置くときは、上に線がある分 1 行下)
    fn bar_line(&self) -> isize {
        if self.bottom { 1 } else { 0 }
    }

    fn mouse_groups(&mut self, m: Mouse) -> bool {
        let at = |col: usize| {
            self.regions
                .iter()
                .find(|(s, e, _)| *s <= col && col < *e)
                .map(|(_, _, r)| r.clone())
        };
        match m {
            Mouse::LeftClick(line, col) => {
                // 横線の行は対象外
                match if line == self.bar_line() { at(col) } else { None } {
                    Some(Region::Group(g)) => self.ask_nav("goto_group", Some(&g)),
                    Some(Region::Mode) => {
                        if let Some(info) = &self.mode_info {
                            let base = info.base_mode.unwrap_or(InputMode::Normal);
                            if info.mode != base {
                                switch_to_input_mode(&base);
                            }
                        }
                    }
                    None => {}
                }
                false
            }
            Mouse::DoubleClick(line, col) if line == self.bar_line() => {
                if let Some(Region::Group(g)) = at(col) {
                    self.ask_nav("rename_group", Some(&g));
                }
                false
            }
            Mouse::ScrollUp(_) => {
                self.ask_nav("next_group", None);
                false
            }
            Mouse::ScrollDown(_) => {
                self.ask_nav("prev_group", None);
                false
            }
            Mouse::Hover(line, col) => {
                let h = if line == self.bar_line() { at(col) } else { None };
                let changed = h != self.hover_region;
                self.hover_region = h;
                changed
            }
            _ => false,
        }
    }

    fn mouse_tabs(&mut self, m: Mouse) -> bool {
        let at = |line: isize| {
            self.rows.iter().find(|(r, _)| *r as isize == line).map(|(_, p)| *p)
        };
        match m {
            Mouse::LeftClick(line, _) => {
                if let Some(pos) = at(line) {
                    switch_tab_to(pos as u32 + 1);
                }
                false
            }
            Mouse::DoubleClick(line, _) => {
                if let Some(pos) = at(line) {
                    if let Some(t) = self.tabs.iter().find(|t| t.position == pos) {
                        self.ask_nav("rename_tab", Some(&t.tab_id.to_string()));
                    }
                }
                false
            }
            Mouse::ScrollUp(_) => {
                self.step_tab(-1);
                false
            }
            Mouse::ScrollDown(_) => {
                self.step_tab(1);
                false
            }
            Mouse::Hover(line, _) => {
                let h = at(line);
                let changed = h != self.hover_tab;
                self.hover_tab = h;
                changed
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------- 描画

const RESET: &str = "\u{1b}[0m";
const BOLD: &str = "\u{1b}[1m";
const UNDERLINE: &str = "\u{1b}[4m";

fn color(c: PaletteColor, layer: u8) -> String {
    match c {
        PaletteColor::Rgb((r, g, b)) => format!("\u{1b}[{};2;{};{};{}m", layer, r, g, b),
        PaletteColor::EightBit(n) => format!("\u{1b}[{};5;{}m", layer, n),
    }
}
fn fg(c: PaletteColor) -> String {
    color(c, 38)
}
fn bg(c: PaletteColor) -> String {
    color(c, 48)
}

/// 表示幅で max に収まるように切り、はみ出したら末尾を … にする。
fn truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw > max - 1 {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

fn pad(s: &str, width: usize) -> String {
    let w = s.width();
    if w >= width {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(width - w))
    }
}

/// zellij 標準のタブと同じ形のリボン: 区切り記号 + 太字の「 名前 」+ 区切り記号。
fn ribbon(label: &str, tf: PaletteColor, tb: PaletteColor, bar_bg: PaletteColor, sep: &str) -> String {
    format!(
        "{}{}{}{}{}{}{}{}{}{}",
        fg(bar_bg),
        bg(tb),
        sep,
        fg(tf),
        BOLD,
        label,
        RESET,
        fg(tb),
        bg(bar_bg),
        sep,
    ) + RESET
}

/// 1 つ分の描画部品(表示幅と、クリック対象)
struct Part {
    text: String,
    width: usize,
    region: Option<Region>,
}

impl State {
    fn separator(&self) -> &'static str {
        // zellij の arrow_fonts は名前と逆で、true のとき simplified_ui(矢印フォント無し)
        match &self.mode_info {
            Some(i) if i.capabilities.arrow_fonts => "",
            _ => "\u{e0b0}",
        }
    }

    /// 下のバー。compact-bar と同じく「 Zellij (セッション名) モード 」に続けてリボンを並べ、
    /// 入りきらないときは今のグループの周りだけを出して、左右に「← +N」「+N →」を付ける。
    fn render_groups(&mut self, rows: usize, cols: usize) {
        let Some(info) = self.mode_info.clone() else { return };
        let c = info.style.colors;
        let sep = self.separator();
        let sepw = sep.width();
        let bar_bg = c.text_unselected.background;
        let bar = format!("{}{}", fg(c.text_unselected.base), bg(bar_bg));

        // 左の固定部分
        let mut prefix: Vec<Part> = Vec::new();
        prefix.push(Part { text: format!("{}{} Zellij ", bar, BOLD), width: 8, region: None });
        if let (Some(s), false) = (&info.session_name, info.style.hide_session_name) {
            let t = format!("({})", s);
            prefix.push(Part { width: t.width(), text: format!("{}{}{}", bar, BOLD, t), region: None });
        }
        let mode_text = format!(" {} ", format!("{:?}", info.mode).to_uppercase());
        let mode_color = match info.mode {
            InputMode::Locked => c.text_unselected.emphasis_3,
            InputMode::Normal => c.text_unselected.emphasis_2,
            _ => c.text_unselected.emphasis_0,
        };
        prefix.push(Part {
            width: mode_text.width(),
            text: format!("{}{}{}{}", fg(mode_color), bg(bar_bg), BOLD, mode_text),
            region: Some(Region::Mode),
        });

        // グループのリボン
        let active = self.active_group();
        let fullscreen = self.active().map(|t| t.is_fullscreen_active).unwrap_or(false);
        let sync = self.active().map(|t| t.is_sync_panes_active).unwrap_or(false);
        let groups = self.groups();
        let parts: Vec<Part> = groups
            .iter()
            .map(|g| {
                let is_active = Some(g) == active.as_ref();
                let mut label = match self.group_mark(g) {
                    Some(m) => format!(" {} {} ", m, g),
                    None => format!(" {} ", g),
                };
                if is_active && fullscreen {
                    label = label.trim_end().to_string() + " (FULLSCREEN) ";
                } else if is_active && sync {
                    label = label.trim_end().to_string() + " (SYNC) ";
                }
                let hovered = self.hover_region == Some(Region::Group(g.clone()));
                let decl = if is_active {
                    c.ribbon_selected
                } else if hovered {
                    c.ribbon_hover_style()
                } else {
                    c.ribbon_unselected
                };
                Part {
                    width: label.width() + sepw * 2,
                    text: ribbon(&label, decl.base, decl.background, bar_bg, sep),
                    region: Some(Region::Group(g.clone())),
                }
            })
            .collect();

        // 入りきる範囲を、今のグループから左右に広げて決める
        let used: usize = prefix.iter().map(|p| p.width).sum();
        let room = cols.saturating_sub(used);
        let ai = groups.iter().position(|g| Some(g) == active.as_ref()).unwrap_or(0);
        let indicator = |n: usize, left: bool| -> Part {
            let t = if left { format!(" ← +{} ", n) } else { format!(" +{} → ", n) };
            Part {
                width: t.width() + sepw * 2,
                text: ribbon(&t, c.ribbon_unselected.base, c.text_selected.emphasis_0, bar_bg, sep),
                region: None,
            }
        };
        let (mut lo, mut hi) = (ai, ai + 1);
        if parts.is_empty() {
            hi = 0;
        } else {
            loop {
                let width_of = |lo: usize, hi: usize| -> usize {
                    let body: usize = parts[lo..hi].iter().map(|p| p.width).sum();
                    let l = if lo > 0 { indicator(lo, true).width } else { 0 };
                    let r = if hi < parts.len() { indicator(parts.len() - hi, false).width } else { 0 };
                    body + l + r
                };
                let can_left = lo > 0 && width_of(lo - 1, hi) <= room;
                let can_right = hi < parts.len() && width_of(lo, hi + 1) <= room;
                if can_left && (ai - lo <= hi - ai - 1 || !can_right) {
                    lo -= 1;
                } else if can_right {
                    hi += 1;
                } else {
                    break;
                }
            }
        }

        let mut out = String::new();
        let mut x = 0;
        self.regions.clear();
        let push = |p: Part, out: &mut String, x: &mut usize, regions: &mut Vec<(usize, usize, Region)>| {
            if let Some(r) = p.region {
                regions.push((*x, *x + p.width, r));
            }
            out.push_str(&p.text);
            out.push_str(RESET);
            *x += p.width;
        };
        for p in prefix {
            push(p, &mut out, &mut x, &mut self.regions);
        }
        if lo > 0 {
            let mut p = indicator(lo, true);
            p.region = Some(Region::Group(groups[lo - 1].clone()));
            push(p, &mut out, &mut x, &mut self.regions);
        }
        let n = parts.len();
        for p in parts.into_iter().skip(lo).take(hi - lo) {
            push(p, &mut out, &mut x, &mut self.regions);
        }
        if hi < n {
            let mut p = indicator(n - hi, false);
            p.region = Some(Region::Group(groups[hi].clone()));
            push(p, &mut out, &mut x, &mut self.regions);
        }
        out.push_str(&bar);
        out.push_str(&" ".repeat(cols.saturating_sub(x)));
        out.push_str(RESET);
        // 高さがあれば、ほかの領域との境目に横線を引く(上に置くならバーの下、下に置くならバーの上)
        if rows >= 2 {
            let mut l: Vec<char> = "─".repeat(cols).chars().collect();
            if let Some(j) = self.junction.filter(|j| *j < cols) {
                l[j] = if self.bottom { '┴' } else { '┬' };
            }
            let l = format!("{}{}{}", self.line_style(), l.into_iter().collect::<String>(), RESET);
            out = if self.bottom { format!("{}\r\n{}", l, out) } else { format!("{}\r\n{}", out, l) };
        }
        print!("{}", out);
    }

    /// 左のサイドバー。今のグループのタブを、右端が区切り記号のリボンで上下に並べる。
    fn render_tabs(&mut self, rows: usize, full_cols: usize) {
        let Some(info) = self.mode_info.clone() else { return };
        // 右端の 1 桁は作業領域との境目の線にする(線の桁には背景色を付けない)。
        // zellij がすでに境界線を引いている(レイアウトによってはそうなる)ときは、それに任せる
        let (cols, line) = if self.zellij_edge {
            (full_cols, String::new())
        } else {
            (full_cols.saturating_sub(1), format!("{}{}│{}", RESET, self.line_style(), RESET))
        };
        let c = info.style.colors;
        let bar_bg = c.text_unselected.background;
        let bar = format!("{}{}", fg(c.text_unselected.base), bg(bar_bg));
        let blank = format!("{}{}{}", bar, " ".repeat(cols), RESET);
        self.rows.clear();
        let Some(g) = self.active_group() else {
            print!("{}", vec![blank + &line; rows].join("\r\n"));
            return;
        };
        let list: Vec<(usize, String, bool)> = self
            .tabs_in(&g)
            .into_iter()
            .map(|t| (t.position, self.split(&t.name).1, t.active))
            .collect();

        let mut lines: Vec<String> = Vec::new();
        let head = format!("{} ({})", g, list.len());
        lines.push(blank.clone());
        lines.push(format!("{}{} {}{}", bar, BOLD, pad(&truncate(&head, cols.saturating_sub(1)), cols - 1), RESET));
        lines.push(blank.clone());
        let top = lines.len();
        // 今のタブが見える位置までずらす
        let room = rows.saturating_sub(top).max(1);
        let ai = list.iter().position(|(_, _, a)| *a).unwrap_or(0);
        let skip = if ai >= room { ai + 1 - room } else { 0 };
        // 状態マークは左端の決まった幅の欄に出し、マークの有無で題名の開始位置がずれないようにする。
        // 選択中のタブは、題名に下線を引いて太字にする(行は塗らない)。
        // マウスが乗ったタブは、行全体をホバーの色で塗る。
        let mw = self.marks.iter().map(|(m, _)| m.width()).max().unwrap_or(0);
        // 題名の先頭の ↳ の数がツリーの深さ。直前のタブより 2 段以上深くはしない
        let mut depths: Vec<usize> = Vec::new();
        for (_, title, _) in &list {
            let d = split_tree(title).0;
            let prev = depths.last().copied().unwrap_or(0);
            depths.push(if depths.is_empty() { 0 } else { d.min(prev + 1) });
        }
        // i 番目より後に、深さ level の兄弟が(より浅いタブを挟まずに)あるか
        let has_next = |i: usize, level: usize| -> bool {
            for &d in &depths[i + 1..] {
                if d < level {
                    return false;
                }
                if d == level {
                    return true;
                }
            }
            false
        };
        for (i, (pos, title, active)) in list.iter().enumerate().skip(skip).take(room) {
            let d = depths[i];
            let mut tree = String::new();
            for level in 1..=d {
                tree.push_str(match (level == d, has_next(i, level)) {
                    (true, true) => "├ ",
                    (true, false) => "└ ",
                    (false, true) => "│ ",
                    (false, false) => "  ",
                });
            }
            let title = split_tree(title).1.to_string();
            let (mark, title) = match self.mark_of(&title) {
                Some((m, _)) => (m.to_string(), title[m.len()..].trim_start().to_string()),
                None => (String::new(), title.clone()),
            };
            let title = format!("{}{}", tree, title);
            let gutter = if mw > 0 { format!(" {} ", pad(&mark, mw)) } else { " ".to_string() };
            let gw = gutter.width();
            let t = truncate(&title, cols.saturating_sub(gw + 1));
            let rest = " ".repeat(cols.saturating_sub(gw + t.width()));
            self.rows.push((lines.len(), *pos));
            lines.push(if *active {
                format!("{}{}{}{}{}{}{}{}{}", bar, gutter, BOLD, UNDERLINE, t, RESET, bar, rest, RESET)
            } else if self.hover_tab == Some(*pos) {
                let d = c.ribbon_hover_style();
                format!("{}{}{}{}{}{}", fg(d.base), bg(d.background), gutter, t, rest, RESET)
            } else {
                format!("{}{}{}{}{}", bar, gutter, t, rest, RESET)
            });
        }
        while lines.len() < rows {
            lines.push(blank.clone());
        }
        let joint = line.replace('│', "├");
        let lines: Vec<String> = lines
            .into_iter()
            .take(rows)
            .enumerate()
            .map(|(i, l)| l + if Some(i) == self.junction { &joint } else { &line })
            .collect();
        print!("{}", lines.join("\r\n"));
    }

    /// 作業領域の上。1 行目に今のタブの題名を背景色なしの太字で出し、
    /// 2 行目(高さがあれば)に作業領域との境目の横線を引く。
    fn render_title(&mut self, rows: usize, cols: usize) {
        let Some(info) = self.mode_info.clone() else { return };
        let c = info.style.colors;
        let title = self.breadcrumb();
        let text = pad(&format!(" {}", truncate(&title, cols.saturating_sub(2))), cols);
        let mut out = format!("{}{}{}{}", fg(c.text_unselected.base), BOLD, text, RESET);
        if rows >= 2 && !self.zellij_bottom {
            out.push_str(&format!("\r\n{}{}{}", self.line_style(), "─".repeat(cols), RESET));
        }
        print!("{}", out);
    }

    /// 今のタブの題名。ツリーの子なら「親 › 子」のように親からの道筋を付ける(状態マークは今のタブだけ)。
    fn breadcrumb(&self) -> String {
        let Some(a) = self.active() else { return String::new() };
        let (g, title) = self.split(&a.name);
        let (mut depth, own) = split_tree(&title);
        let mut parts = vec![own.to_string()];
        let list = self.tabs_in(&g);
        let Some(i) = list.iter().position(|t| t.tab_id == a.tab_id) else { return own.to_string() };
        for t in list[..i].iter().rev() {
            if depth == 0 {
                break;
            }
            let pt = self.split(&t.name).1;
            let (pd, ptitle) = split_tree(&pt);
            if pd < depth {
                let ptitle = match self.mark_of(ptitle) {
                    Some((m, _)) => ptitle[m.len()..].trim_start(),
                    None => ptitle,
                };
                parts.push(ptitle.to_string());
                depth = pd;
            }
        }
        parts.reverse();
        parts.join(" › ")
    }

    /// 境目の線の色。zellij が引く境界線(フォーカスの無いペインの側)と同じく、端末の既定の文字色にする
    fn line_style(&self) -> String {
        RESET.to_string()
    }
}
