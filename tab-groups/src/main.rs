//! tab-groups: zellij のタブを「グループ:題名」の名前でまとめて表示する。
//!
//! `ZellijSharedPlugin` としてセッション全体で 1 インスタンスだけ動き、各ペインはスロットとして描画する。
//! 設定の `mode` でスロットの役割を 4 通りに使い分ける。
//! - `groups`: 画面下のバー。zellij 標準の compact-bar と同じ見た目と動きで、タブの代わりにグループを並べる。
//! - `tabs`:   左の縦長の領域。今のグループのタブだけを上下に並べる。
//! - `title`:  作業領域の上の行。今のタブの題名を省略せずに出す(サイドバーに収まらない分の補い)。
//! - `nav`:    `load_plugins` で裏に置く設定スロット(`command_tab` などの設定を受け取り、タブが 0 個の間もインスタンスを保つ)。
//!
//! タブ名の `:` より前がグループ名。`:` が無いタブは `default_group` に入れる。
//! 題名の先頭に状態マーク(busy / attention / done)があれば、グループにも集約して出す。

use std::collections::{BTreeMap, BTreeSet};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use zellij_tile::prelude::actions::Action;
use zellij_tile::prelude::*;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Mode {
    #[default]
    Groups,
    Tabs,
    Title,
    Nav,
}

impl Mode {
    fn from_cfg(cfg: &BTreeMap<String, String>) -> Self {
        match cfg.get("mode").map(String::as_str) {
            Some("tabs") => Mode::Tabs,
            Some("title") => Mode::Title,
            Some("nav") => Mode::Nav,
            _ => Mode::Groups,
        }
    }
}

/// 下のバーの、クリックやホバーの対象になる範囲
#[derive(Clone, PartialEq, Debug)]
enum Region {
    Mode,
    Group(String),
}

/// スロット × クライアントごとの描画当たり判定とホバー状態
#[derive(Default)]
struct SlotClientUi {
    /// groups: 描画した範囲 (開始列, 終了列, 対象)
    regions: Vec<(usize, usize, Region)>,
    /// tabs: 描画した行と、そのタブの position
    rows: Vec<(usize, usize)>,
    /// マウスが乗っているもの(groups は Region、tabs はタブの position)
    hover_region: Option<Region>,
    hover_tab: Option<usize>,
}

/// レイアウト上の各ペイン(スロット)の設定と境界状態
struct SlotState {
    mode: Mode,
    /// groups: 画面下に置くとき true。線を上の行に、バーを下の行に描く(設定の `position "bottom"`)
    bottom: bool,
    /// tabs: 縦線を `├` にする行(題名の下の横線と同じ高さ)。
    /// groups: 下の横線を `┴` / `┬` にする桁(サイドバーの縦線と同じ位置)。どちらも設定の `junction`
    junction: Option<usize>,
    /// tabs: zellij が右端に境界線の桁を取っているとき true(そのときは自分では縦線を描かない)
    zellij_edge: bool,
    /// title: zellij が下端に境界線の行を取っているとき true(そのときは自分では横線を描かない)
    zellij_bottom: bool,
    ui: BTreeMap<ClientId, SlotClientUi>,
}

/// クライアントごとの表示状態(active なタブやモード、グループごとの最後に見ていたタブ)
#[derive(Default)]
struct ClientState {
    tabs: Vec<TabInfo>,
    mode_info: Option<ModeInfo>,
    /// グループごとに最後に見ていたタブの tab_id
    last_in_group: BTreeMap<String, usize>,
}

struct State {
    sep: char,
    default_group: String,
    /// (マーク, 優先度)。優先度が高いものほど、グループに集約したときに勝つ。
    marks: Vec<(String, u8)>,
    /// 新しいタブを開くキーと、そのタブで動かすコマンド(設定の `command_tab`。「キー=コマンド」を ; 区切り)
    command_keys: Vec<(String, String)>,
    slots: BTreeMap<SlotId, SlotState>,
    clients: BTreeMap<ClientId, ClientState>,
    /// キーを自分のインスタンス ID 宛て(MessagePluginId)に差し替え済みのクライアント
    bound_clients: BTreeSet<ClientId>,
    /// 最新のタブ一覧・モード情報(新規接続クライアントの初期値や Tab #N の名前付けに使う)
    latest_tabs: Vec<TabInfo>,
    latest_mode_info: Option<ModeInfo>,
    /// タブの position ごとの、ターミナルのペイン ID(新しいタブの cwd を調べるのに使う)
    terminal_panes: BTreeMap<usize, u32>,
    /// シェルのペインをコマンドのペインに置き換える予定の新しいタブ (tab_id, コマンド, cwd, 作る前からあったペイン)
    pending_commands: Vec<(usize, String, Option<String>, BTreeSet<u32>)>,
    permitted: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sep: ':',
            default_group: "misc".into(),
            marks: vec![("🔔".into(), 3), ("✅".into(), 2), ("⏳".into(), 1)],
            command_keys: Vec::new(),
            slots: BTreeMap::new(),
            clients: BTreeMap::new(),
            bound_clients: BTreeSet::new(),
            latest_tabs: Vec::new(),
            latest_mode_info: None,
            terminal_panes: BTreeMap::new(),
            pending_commands: Vec::new(),
            permitted: false,
        }
    }
}

register_shared_plugin!(State);

const PERMISSIONS: &[PermissionType] = &[
    PermissionType::ReadApplicationState,
    PermissionType::ChangeApplicationState,
    PermissionType::MessageAndLaunchOtherPlugins,
    PermissionType::RunActionsAsUser,
    // キーを自分のインスタンス ID 宛てに差し替える(reconfigure)ため。
    // 権限は install.sh が permissions.kdl に書く。足りないと全部の権限が許可待ちのまま止まるので、
    // 権限を増やしたら install.sh も合わせる
    PermissionType::Reconfigure,
    // command_tab のタブで、シェルをコマンドのペインに置き換えるためと、名前を変える入力欄(tab-groups-rename)を開くため
    PermissionType::RunCommands,
];

/// 受けるキー(Ctrl+Super / Ctrl+Alt と組み合わせる)と、メッセージの名前。config.kdl と揃える
const NAV_KEYS: &[(char, &str)] = &[
    ('h', "prev_group"),
    ('l', "next_group"),
    ('n', "next"),
    ('p', "prev"),
    ('o', "new_tab"),
    ('i', "new_group"),
];

#[derive(PartialEq)]
enum NewTabKind {
    InGroup,
    NewGroup,
}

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

impl State {
    fn apply_config(&mut self, cfg: &BTreeMap<String, String>) {
        if let Some(sep) = cfg.get("separator").and_then(|s| s.chars().next()) {
            self.sep = sep;
        }
        if let Some(dg) = cfg.get("default_group") {
            self.default_group = dg.clone();
        }
        if cfg.contains_key("attention") || cfg.contains_key("done") || cfg.contains_key("busy") {
            let mark = |k: &str, d: &str| cfg.get(k).cloned().unwrap_or_else(|| d.to_string());
            self.marks = vec![
                (mark("attention", "🔔"), 3),
                (mark("done", "✅"), 2),
                (mark("busy", "⏳"), 1),
            ];
            self.marks.retain(|(m, _)| !m.is_empty());
        }
        if let Some(v) = cfg.get("command_tab") {
            let parsed: Vec<(String, String)> = v
                .split(';')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, c)| (k.trim().to_string(), c.trim().to_string()))
                .filter(|(k, c)| !k.is_empty() && !c.is_empty())
                .collect();
            if parsed != self.command_keys {
                self.command_keys = parsed;
                self.bound_clients.clear();
            }
        }
    }

    fn ensure_keys_bound(&mut self, client_id: Option<ClientId>) {
        if !self.permitted {
            return;
        }
        let Some(cid) = client_id else { return };
        if self.bound_clients.insert(cid) {
            self.bind_keys_to_self();
        }
    }
}

impl ZellijSharedPlugin for State {
    fn load(&mut self, cfg: BTreeMap<String, String>) {
        self.apply_config(&cfg);
        request_permission(PERMISSIONS);
        // InitialKeybinds を購読しておくと、毎回の ModeUpdate に全キーバインド一覧が添付されなくなり軽くなる
        subscribe(&[
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::ModeUpdate,
            EventType::InitialKeybinds,
            EventType::Mouse,
            EventType::PermissionRequestResult,
        ]);
    }

    fn slot_added(&mut self, slot: Slot) {
        self.apply_config(&slot.configuration);
        let mode = Mode::from_cfg(&slot.configuration);
        if slot.kind == SlotKind::Pane && mode != Mode::Nav {
            // Alt+h/l などでフォーカスが入らないようにする(クリックは届く)
            set_selectable(false);
        }
        let junction = slot.configuration.get("junction").and_then(|v| v.parse().ok());
        let bottom = slot.configuration.get("position").map(|v| v == "bottom").unwrap_or(false);
        self.slots.insert(
            slot.id,
            SlotState {
                mode,
                bottom,
                junction,
                zellij_edge: false,
                zellij_bottom: false,
                ui: BTreeMap::new(),
            },
        );
    }

    fn slot_removed(&mut self, slot_id: SlotId) {
        self.slots.remove(&slot_id);
    }

    fn client_connected(&mut self, client_id: ClientId) {
        let c = self.clients.entry(client_id).or_default();
        if c.mode_info.is_none() {
            c.mode_info = self.latest_mode_info.clone();
        }
        if c.tabs.is_empty() && !self.latest_tabs.is_empty() {
            c.tabs = self.latest_tabs.clone();
        }
        self.ensure_keys_bound(Some(client_id));
    }

    fn client_disconnected(&mut self, client_id: ClientId) {
        self.clients.remove(&client_id);
        self.bound_clients.remove(&client_id);
        for slot in self.slots.values_mut() {
            slot.ui.remove(&client_id);
        }
    }

    fn update(&mut self, event: Event, context: EventContext) -> RenderResponse {
        self.ensure_keys_bound(context.client_id);
        match event {
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                self.permitted = true;
                self.ensure_keys_bound(context.client_id);
                self.name_default_tabs();
                RenderResponse::All
            }
            Event::InitialKeybinds(_) => {
                if let Some(cid) = context.client_id {
                    self.clients.entry(cid).or_default();
                }
                RenderResponse::Nothing
            }
            Event::TabUpdate(mut tabs) => {
                tabs.sort_by_key(|t| t.position);
                self.latest_tabs = tabs.clone();
                if self.permitted {
                    self.name_default_tabs();
                }
                if let Some(cid) = context.client_id {
                    let active_group_tab = tabs
                        .iter()
                        .find(|t| t.active)
                        .map(|t| (self.split(&t.name).0, t.tab_id));
                    let c = self.clients.entry(cid).or_default();
                    c.tabs = tabs;
                    if let Some((g, tab_id)) = active_group_tab {
                        c.last_in_group.insert(g, tab_id);
                    }
                    RenderResponse::Client(cid)
                } else {
                    for c in self.clients.values_mut() {
                        c.tabs = tabs.clone();
                    }
                    RenderResponse::All
                }
            }
            Event::PaneUpdate(manifest) => {
                self.terminal_panes = manifest
                    .panes
                    .iter()
                    .filter_map(|(pos, ps)| {
                        let tiled = || ps.iter().filter(|p| !p.is_plugin && !p.is_floating);
                        tiled().find(|p| p.is_focused).or_else(|| tiled().next()).map(|p| (*pos, p.id))
                    })
                    .collect();
                if self.permitted {
                    self.run_pending_commands(&manifest);
                    self.name_default_tabs();
                }
                let plugin_panes: BTreeMap<u32, &PaneInfo> = manifest
                    .panes
                    .values()
                    .flatten()
                    .filter(|p| p.is_plugin)
                    .map(|p| (p.id, p))
                    .collect();
                let mut changed_slots = Vec::new();
                for (&slot_id, slot) in self.slots.iter_mut() {
                    let Some(p) = plugin_panes.get(&slot_id) else { continue };
                    let edge = p.pane_content_columns < p.pane_columns;
                    let bottom = p.pane_content_rows < p.pane_rows;
                    let redraw = (edge != slot.zellij_edge && slot.mode == Mode::Tabs)
                        || (bottom != slot.zellij_bottom && slot.mode == Mode::Title);
                    slot.zellij_edge = edge;
                    slot.zellij_bottom = bottom;
                    if redraw {
                        changed_slots.push(slot_id);
                    }
                }
                if changed_slots.is_empty() {
                    RenderResponse::Nothing
                } else {
                    RenderResponse::Slots(changed_slots)
                }
            }
            Event::ModeUpdate(info) => {
                self.latest_mode_info = Some(info.clone());
                if let Some(cid) = context.client_id {
                    self.clients.entry(cid).or_default().mode_info = Some(info);
                    RenderResponse::Client(cid)
                } else {
                    for c in self.clients.values_mut() {
                        c.mode_info = Some(info.clone());
                    }
                    RenderResponse::All
                }
            }
            Event::Mouse(m) => {
                let (Some(slot_id), Some(cid)) = (context.slot_id, context.client_id) else {
                    return RenderResponse::Nothing;
                };
                if self.mouse(slot_id, cid, m) {
                    RenderResponse::Slots(vec![slot_id])
                } else {
                    RenderResponse::Nothing
                }
            }
            _ => RenderResponse::Nothing,
        }
    }

    fn pipe(&mut self, msg: PipeMessage, context: EventContext) -> RenderResponse {
        self.ensure_keys_bound(context.client_id);
        let Some(cid) = context.client_id else {
            return RenderResponse::Nothing;
        };
        match msg.name.as_str() {
            "next" => self.step_tab(cid, 1),
            "prev" => self.step_tab(cid, -1),
            "next_group" => self.step_group(cid, 1),
            "prev_group" => self.step_group(cid, -1),
            "new_tab" => self.create_tab(cid, NewTabKind::InGroup, None),
            "new_group" => self.create_tab(cid, NewTabKind::NewGroup, None),
            "new_command_tab" => self.create_tab(cid, NewTabKind::InGroup, msg.payload),
            "goto_group" => {
                if let Some(g) = msg.payload {
                    self.goto_group(cid, &g);
                }
            }
            _ => {}
        }
        RenderResponse::Nothing
    }

    fn render(&mut self, rows: usize, cols: usize, slot_id: SlotId, client_id: ClientId) {
        if !self.permitted {
            return;
        }
        let Some(mode) = self.slots.get(&slot_id).map(|s| s.mode) else { return };
        match mode {
            Mode::Groups => self.render_groups(rows, cols, slot_id, client_id),
            Mode::Tabs => self.render_tabs(rows, cols, slot_id, client_id),
            Mode::Title => self.render_title(rows, cols, slot_id, client_id),
            Mode::Nav => {}
        }
    }
}

// ---------------------------------------------------------------- タブ名とグループ

impl State {
    /// タブ名を (グループ名, 題名) に分ける。
    fn split(&self, name: &str) -> (String, String) {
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

    fn tabs_of(&self, cid: ClientId) -> &[TabInfo] {
        self.clients
            .get(&cid)
            .filter(|c| !c.tabs.is_empty())
            .map(|c| c.tabs.as_slice())
            .unwrap_or(&self.latest_tabs)
    }

    fn mode_info_of(&self, cid: ClientId) -> Option<&ModeInfo> {
        self.clients
            .get(&cid)
            .and_then(|c| c.mode_info.as_ref())
            .or(self.latest_mode_info.as_ref())
    }

    /// グループ名を、タブに初めて出てくる順に並べる。
    fn groups(&self, cid: ClientId) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for t in self.tabs_of(cid) {
            let g = self.split(&t.name).0;
            if !out.contains(&g) {
                out.push(g);
            }
        }
        out
    }

    fn tabs_in(&self, cid: ClientId, group: &str) -> Vec<&TabInfo> {
        self.tabs_of(cid).iter().filter(|t| self.split(&t.name).0 == group).collect()
    }

    fn active(&self, cid: ClientId) -> Option<&TabInfo> {
        self.tabs_of(cid).iter().find(|t| t.active)
    }

    fn active_group(&self, cid: ClientId) -> Option<String> {
        self.active(cid).map(|t| self.split(&t.name).0)
    }

    /// グループの中で一番注意が必要なマーク。今見ているタブは数えない。
    fn group_mark(&self, cid: ClientId, group: &str) -> Option<String> {
        self.tabs_in(cid, group)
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

    fn step_tab(&self, cid: ClientId, d: isize) {
        let Some(g) = self.active_group(cid) else { return };
        let list = self.tabs_in(cid, &g);
        let Some(i) = list.iter().position(|t| t.active) else { return };
        let n = list.len() as isize;
        if n < 2 {
            return;
        }
        self.switch_to(list[((i as isize + d).rem_euclid(n)) as usize]);
    }

    fn step_group(&self, cid: ClientId, d: isize) {
        let groups = self.groups(cid);
        let Some(cur) = self.active_group(cid) else { return };
        let Some(i) = groups.iter().position(|g| *g == cur) else { return };
        let n = groups.len() as isize;
        if n < 2 {
            return;
        }
        self.goto_group(cid, &groups[((i as isize + d).rem_euclid(n)) as usize]);
    }

    /// そのグループで最後に見ていたタブを開く。覚えていなければ先頭のタブ。
    fn goto_group(&self, cid: ClientId, g: &str) {
        let list = self.tabs_in(cid, g);
        let target = self
            .clients
            .get(&cid)
            .and_then(|c| c.last_in_group.get(g))
            .and_then(|id| list.iter().find(|t| t.tab_id == *id))
            .or(list.first());
        if let Some(t) = target {
            self.switch_to(t);
        }
    }

    // ------------------------------------------------ キーの割り当て
    //
    // O / I や設定の command_tab のキーを足し、H / L / N / P と合わせて自分のインスタンス ID 宛て
    // (MessagePluginId)に割り当てる。reconfigure は呼び出し元のクライアントごとに効くので、
    // 接続したクライアントごとに 1 回ずつ実行する。

    fn bind_keys_to_self(&self) {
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
    // キー(O / I / command_tab)は押したクライアントの client_id 付きで届くので、create_tab が最初から
    // 正しい名前で 1 つだけ作る。仮の名前で作って後から付け替えることはしない。

    /// 新しいタブを、最初から「グループ名:ディレクトリ名」の名前で作り、グループの最後のタブの次へ置く。
    /// cwd は今のタブでフォーカスのあるペインのもの。command があれば、そのタブのシェルをコマンドに置き換える。
    fn create_tab(&mut self, cid: ClientId, kind: NewTabKind, command: Option<String>) {
        let Some(cur) = self.active(cid).cloned() else { return };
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
                let groups = self.groups(cid);
                (1..)
                    .map(|i| if i == 1 { "new".to_string() } else { format!("new{}", i) })
                    .find(|n| !groups.contains(n))
                    .unwrap()
            }
            NewTabKind::InGroup => self.split(&cur.name).0,
        };
        let before: BTreeSet<u32> = self.terminal_panes.values().copied().collect();
        let tabs = self.tabs_of(cid);
        let last = tabs.iter().filter(|t| self.split(&t.name).0 == group).map(|t| t.position).max();
        let total_tabs = tabs.len();
        let Some(id) = new_tab(Some(format!("{}{}{}", group, self.sep, title)), cwd.clone()) else {
            return;
        };
        // 新しいタブは末尾にできる。同じグループの最後のタブの次へ動かす
        if let Some(l) = last {
            if l + 1 < total_tabs {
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

    /// zellij が既定の名前(「Tab #N」。グループの無い `zellij` の起動や CLI の new-tab で付く)を付けたタブを、
    /// 「default_group:ディレクトリ名」に付け替える。
    fn name_default_tabs(&self) {
        for t in &self.latest_tabs {
            let Some(n) = t.name.strip_prefix("Tab #") else { continue };
            if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Some(pane) = self.terminal_panes.get(&t.position) else { continue };
            let cwd = get_pane_cwd(PaneId::Terminal(*pane)).ok().map(|p| p.to_string_lossy().into_owned());
            let title = cwd
                .as_deref()
                .and_then(|c| c.trim_end_matches('/').rsplit('/').next())
                .filter(|s| !s.is_empty())
                .unwrap_or("shell");
            rename_tab_with_id(t.tab_id as u64, format!("{}{}{}", self.default_group, self.sep, title));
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
                .latest_tabs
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

    // ------------------------------------------------ 名前の変更
    //
    // zellij 0.46.1 はプラグインへのキー入力で日本語の文字を壊す(文字コードの下位 1 バイトしか届かない)。
    // そのため名前の入力は、フローティングのペインで動かす tab-groups-rename(端末の入力欄)で受ける。
    // キー(Ctrl+Cmd+U / Y)は config.kdl の Run から、ダブルクリックはここから開く。

    /// tab_id のタブの題名(group なら、そのタブのグループの名前)を変える入力欄を、今のタブに浮かべて開く。
    fn open_rename(&self, cid: ClientId, tab_id: usize, group: bool) {
        if let Some(t) = self.tabs_of(cid).iter().find(|t| t.tab_id == tab_id) {
            if !t.active {
                self.switch_to(t);
            }
        }
        let marks: Vec<&str> = self.marks.iter().map(|(m, _)| m.as_str()).collect();
        let mut args = vec![
            "--tab-id".to_string(),
            tab_id.to_string(),
            "--separator".to_string(),
            self.sep.to_string(),
            "--default-group".to_string(),
            self.default_group.clone(),
            "--marks".to_string(),
            marks.join(","),
            "--close".to_string(),
        ];
        if group {
            args.push("--group".to_string());
        }
        let run = CommandToRun { path: "tab-groups-rename".into(), args, ..Default::default() };
        let at = FloatingPaneCoordinates::new(
            Some("20%".into()),
            Some("20%".into()),
            Some("60%".into()),
            Some("40%".into()),
            None,
            None,
        );
        open_command_pane_floating(run, at, BTreeMap::new());
    }

    fn mouse(&mut self, slot_id: SlotId, cid: ClientId, m: Mouse) -> bool {
        let Some(mode) = self.slots.get(&slot_id).map(|s| s.mode) else { return false };
        match mode {
            Mode::Groups => self.mouse_groups(slot_id, cid, m),
            Mode::Tabs => self.mouse_tabs(slot_id, cid, m),
            Mode::Title | Mode::Nav => false,
        }
    }

    /// compact-bar と同じ: クリックで切り替え、ホイールで前後に移る、
    /// モード表示をクリックすると元のモードに戻る。
    fn mouse_groups(&mut self, slot_id: SlotId, cid: ClientId, m: Mouse) -> bool {
        let Some(slot) = self.slots.get(&slot_id) else { return false };
        let bar_line: isize = if slot.bottom { 1 } else { 0 };
        let hit = |col: usize| {
            slot.ui
                .get(&cid)
                .and_then(|ui| ui.regions.iter().find(|(s, e, _)| *s <= col && col < *e))
                .map(|(_, _, r)| r.clone())
        };
        match m {
            Mouse::LeftClick(line, col) => {
                // 横線の行は対象外
                match if line == bar_line { hit(col) } else { None } {
                    Some(Region::Group(g)) => self.goto_group(cid, &g),
                    Some(Region::Mode) => {
                        if let Some(info) = self.mode_info_of(cid) {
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
            Mouse::DoubleClick(line, col) if line == bar_line => {
                if let Some(Region::Group(g)) = hit(col) {
                    // グループの中で今見ているタブ(無ければ最初のタブ)を開いて、その上で入力する
                    let list = self.tabs_in(cid, &g);
                    let t = list.iter().find(|t| t.active).or(list.first()).map(|t| t.tab_id);
                    if let Some(id) = t {
                        self.open_rename(cid, id, true);
                    }
                }
                false
            }
            Mouse::ScrollUp(_) => {
                self.step_group(cid, 1);
                false
            }
            Mouse::ScrollDown(_) => {
                self.step_group(cid, -1);
                false
            }
            Mouse::Hover(line, col) => {
                let h = if line == bar_line { hit(col) } else { None };
                let ui = self.slots.get_mut(&slot_id).unwrap().ui.entry(cid).or_default();
                let changed = h != ui.hover_region;
                ui.hover_region = h;
                changed
            }
            _ => false,
        }
    }

    fn mouse_tabs(&mut self, slot_id: SlotId, cid: ClientId, m: Mouse) -> bool {
        let hit = |s: &State, line: isize| {
            s.slots
                .get(&slot_id)
                .and_then(|slot| slot.ui.get(&cid))
                .and_then(|ui| ui.rows.iter().find(|(r, _)| *r as isize == line))
                .map(|(_, p)| *p)
        };
        match m {
            Mouse::LeftClick(line, _) => {
                if let Some(pos) = hit(self, line) {
                    switch_tab_to(pos as u32 + 1);
                }
                false
            }
            Mouse::DoubleClick(line, _) => {
                if let Some(pos) = hit(self, line) {
                    if let Some(tab_id) = self.tabs_of(cid).iter().find(|t| t.position == pos).map(|t| t.tab_id) {
                        self.open_rename(cid, tab_id, false);
                    }
                }
                false
            }
            Mouse::ScrollUp(_) => {
                self.step_tab(cid, -1);
                false
            }
            Mouse::ScrollDown(_) => {
                self.step_tab(cid, 1);
                false
            }
            Mouse::Hover(line, _) => {
                let h = hit(self, line);
                let ui = self.slots.get_mut(&slot_id).unwrap().ui.entry(cid).or_default();
                let changed = h != ui.hover_tab;
                ui.hover_tab = h;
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
    fn separator(info: &ModeInfo) -> &'static str {
        // zellij の arrow_fonts は名前と逆で、true のとき simplified_ui(矢印フォント無し)
        if info.capabilities.arrow_fonts { "" } else { "\u{e0b0}" }
    }

    /// 下のバー。compact-bar と同じく「 Zellij (セッション名) モード 」に続けてリボンを並べ、
    /// 入りきらないときは今のグループの周りだけを出して、左右に「← +N」「+N →」を付ける。
    fn render_groups(&mut self, rows: usize, cols: usize, slot_id: SlotId, cid: ClientId) {
        let Some(info) = self.mode_info_of(cid).cloned() else { return };
        let Some((bottom, junction, hover_region)) = self.slots.get(&slot_id).map(|s| {
            let hr = s.ui.get(&cid).and_then(|u| u.hover_region.clone());
            (s.bottom, s.junction, hr)
        }) else {
            return;
        };
        let c = info.style.colors;
        let sep = Self::separator(&info);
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
        let active = self.active_group(cid);
        let fullscreen = self.active(cid).map(|t| t.is_fullscreen_active).unwrap_or(false);
        let sync = self.active(cid).map(|t| t.is_sync_panes_active).unwrap_or(false);
        let groups = self.groups(cid);
        let parts: Vec<Part> = groups
            .iter()
            .map(|g| {
                let is_active = Some(g) == active.as_ref();
                let mut label = match self.group_mark(cid, g) {
                    Some(m) => format!(" {} {} ", m, g),
                    None => format!(" {} ", g),
                };
                if is_active && fullscreen {
                    label = label.trim_end().to_string() + " (FULLSCREEN) ";
                } else if is_active && sync {
                    label = label.trim_end().to_string() + " (SYNC) ";
                }
                let hovered = hover_region == Some(Region::Group(g.clone()));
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
        let mut regions = Vec::new();
        let push = |p: Part, out: &mut String, x: &mut usize, regions: &mut Vec<(usize, usize, Region)>| {
            if let Some(r) = p.region {
                regions.push((*x, *x + p.width, r));
            }
            out.push_str(&p.text);
            out.push_str(RESET);
            *x += p.width;
        };
        for p in prefix {
            push(p, &mut out, &mut x, &mut regions);
        }
        if lo > 0 {
            let mut p = indicator(lo, true);
            p.region = Some(Region::Group(groups[lo - 1].clone()));
            push(p, &mut out, &mut x, &mut regions);
        }
        let n = parts.len();
        for p in parts.into_iter().skip(lo).take(hi - lo) {
            push(p, &mut out, &mut x, &mut regions);
        }
        if hi < n {
            let mut p = indicator(n - hi, false);
            p.region = Some(Region::Group(groups[hi].clone()));
            push(p, &mut out, &mut x, &mut regions);
        }
        out.push_str(&bar);
        out.push_str(&" ".repeat(cols.saturating_sub(x)));
        out.push_str(RESET);
        if let Some(slot) = self.slots.get_mut(&slot_id) {
            slot.ui.entry(cid).or_default().regions = regions;
        }
        // 高さがあれば、ほかの領域との境目に横線を引く(上に置くならバーの下、下に置くならバーの上)
        if rows >= 2 {
            let mut l: Vec<char> = "─".repeat(cols).chars().collect();
            if let Some(j) = junction.filter(|j| *j < cols) {
                l[j] = if bottom { '┴' } else { '┬' };
            }
            let l = format!("{}{}{}", self.line_style(), l.into_iter().collect::<String>(), RESET);
            out = if bottom { format!("{}\r\n{}", l, out) } else { format!("{}\r\n{}", out, l) };
        }
        print!("{}", out);
    }

    /// 左のサイドバー。今のグループのタブを、右端が区切り記号のリボンで上下に並べる。
    fn render_tabs(&mut self, rows: usize, full_cols: usize, slot_id: SlotId, cid: ClientId) {
        let Some(info) = self.mode_info_of(cid).cloned() else { return };
        let Some((zellij_edge, junction, hover_tab)) = self.slots.get(&slot_id).map(|s| {
            let ht = s.ui.get(&cid).and_then(|u| u.hover_tab);
            (s.zellij_edge, s.junction, ht)
        }) else {
            return;
        };
        // 右端の 1 桁は作業領域との境目の線にする(線の桁には背景色を付けない)。
        // zellij がすでに境界線を引いている(レイアウトによってはそうなる)ときは、それに任せる
        let (cols, line) = if zellij_edge {
            (full_cols, String::new())
        } else {
            (full_cols.saturating_sub(1), format!("{}{}│{}", RESET, self.line_style(), RESET))
        };
        let c = info.style.colors;
        let bar_bg = c.text_unselected.background;
        let bar = format!("{}{}", fg(c.text_unselected.base), bg(bar_bg));
        let blank = format!("{}{}{}", bar, " ".repeat(cols), RESET);
        let Some(g) = self.active_group(cid) else {
            if let Some(slot) = self.slots.get_mut(&slot_id) {
                slot.ui.entry(cid).or_default().rows.clear();
            }
            print!("{}", vec![blank + &line; rows].join("\r\n"));
            return;
        };
        let list: Vec<(usize, String, bool)> = self
            .tabs_in(cid, &g)
            .into_iter()
            .map(|t| (t.position, self.split(&t.name).1, t.active))
            .collect();

        let mut row_map = Vec::new();
        let mut lines: Vec<String> = Vec::new();
        let head = format!("{} ({})", g, list.len());
        lines.push(blank.clone());
        lines.push(format!("{}{} {}{}", bar, BOLD, pad(&truncate(&head, cols.saturating_sub(1)), cols.saturating_sub(1)), RESET));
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
            row_map.push((lines.len(), *pos));
            lines.push(if *active {
                format!("{}{}{}{}{}{}{}{}{}", bar, gutter, BOLD, UNDERLINE, t, RESET, bar, rest, RESET)
            } else if hover_tab == Some(*pos) {
                let d = c.ribbon_hover_style();
                format!("{}{}{}{}{}{}", fg(d.base), bg(d.background), gutter, t, rest, RESET)
            } else {
                format!("{}{}{}{}{}", bar, gutter, t, rest, RESET)
            });
        }
        if let Some(slot) = self.slots.get_mut(&slot_id) {
            slot.ui.entry(cid).or_default().rows = row_map;
        }
        while lines.len() < rows {
            lines.push(blank.clone());
        }
        let joint = line.replace('│', "├");
        let lines: Vec<String> = lines
            .into_iter()
            .take(rows)
            .enumerate()
            .map(|(i, l)| l + if Some(i) == junction { &joint } else { &line })
            .collect();
        print!("{}", lines.join("\r\n"));
    }

    /// 作業領域の上。1 行目に今のタブの題名を背景色なしの太字で出し、
    /// 2 行目(高さがあれば)に作業領域との境目の横線を引く。
    fn render_title(&mut self, rows: usize, cols: usize, slot_id: SlotId, cid: ClientId) {
        let Some(info) = self.mode_info_of(cid).cloned() else { return };
        let zellij_bottom = self.slots.get(&slot_id).map(|s| s.zellij_bottom).unwrap_or(false);
        let c = info.style.colors;
        let title = self.breadcrumb(cid);
        let text = pad(&format!(" {}", truncate(&title, cols.saturating_sub(2))), cols);
        let mut out = format!("{}{}{}{}", fg(c.text_unselected.base), BOLD, text, RESET);
        if rows >= 2 && !zellij_bottom {
            out.push_str(&format!("\r\n{}{}{}", self.line_style(), "─".repeat(cols), RESET));
        }
        print!("{}", out);
    }

    /// 今のタブの題名。ツリーの子なら「親 › 子」のように親からの道筋を付ける(状態マークは今のタブだけ)。
    fn breadcrumb(&self, cid: ClientId) -> String {
        let Some(a) = self.active(cid) else { return String::new() };
        let (g, title) = self.split(&a.name);
        let (mut depth, own) = split_tree(&title);
        let mut parts = vec![own.to_string()];
        let list = self.tabs_in(cid, &g);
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
