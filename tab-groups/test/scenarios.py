#!/usr/bin/env python3
"""tab-groups のシナリオテスト。コンテナの中(run.sh から)で動かす前提。

dotfiles の zellij 設定をそのまま ~/.config/zellij に置き、ダミーの端末(pty)で zellij のクライアントを動かして
キーを送り、`zellij action list-tabs` などで結果を確かめる。

ダミーの端末は、zellij の問い合わせに「kitty キーボードプロトコル対応」と答える。
そのため Ctrl+Super などのキーを、Ghostty と同じ CSI u の形で送れる。
"""

from __future__ import annotations

import fcntl
import json
import os
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import termios
import threading
import time
import traceback

HOME = os.path.expanduser("~")
CONF = f"{HOME}/.config/zellij"
WORK = "/work"


# ------------------------------------------------------------ 準備

def setup() -> None:
    os.makedirs(f"{CONF}/plugins", exist_ok=True)
    shutil.copy("/dotfiles/zellij/config.kdl", f"{CONF}/config.kdl")
    shutil.copytree("/dotfiles/zellij/layouts", f"{CONF}/layouts", dirs_exist_ok=True)
    shutil.copy("/opt/tab-groups.wasm", f"{CONF}/plugins/tab-groups.wasm")
    os.makedirs(f"{HOME}/.cache/zellij", exist_ok=True)
    with open(f"{HOME}/.cache/zellij/permissions.kdl", "w") as f:
        f.write(f'"{CONF}/plugins/tab-groups.wasm" {{\n    ReadApplicationState\n    ChangeApplicationState\n'
                "    MessageAndLaunchOtherPlugins\n    RunActionsAsUser\n    Reconfigure\n    RunCommands\n}\n")
    for d in ("alpha", "beta", "gamma"):
        os.makedirs(f"{WORK}/{d}", exist_ok=True)
    # Ctrl q(nav の command_tab)が起動する claude の代わり
    with open("/usr/local/bin/claude", "w") as f:
        f.write("#!/bin/sh\nwhile :; do sleep 1; done\n")
    os.chmod("/usr/local/bin/claude", 0o755)
    # config.kdl の Run が PATH から呼ぶスクリプト(dotfiles では bin/ から呼ぶ)
    for cmd in ("tab-groups-move", "tab-groups-rename"):
        dst = f"/usr/local/bin/{cmd}"
        if not os.path.exists(dst):
            os.symlink(f"/dotfiles/tab-groups/{cmd}", dst)


def layout(tabs: list[tuple[str, str]], focus: int = 0) -> str:
    """tab-groups の既定レイアウトに、名前付きのタブを足したレイアウトファイルを作る(wk restore と同じ形)。"""
    tmpl = open(f"{CONF}/layouts/tab-groups.kdl").read().rstrip()
    assert tmpl.endswith("}")
    body = "".join(
        f'    tab name="{n}" cwd="{c}"{" focus=true" if i == focus else ""} {{\n        pane\n    }}\n'
        for i, (n, c) in enumerate(tabs))
    path = f"/tmp/layout-{time.monotonic_ns()}.kdl"
    with open(path, "w") as f:
        f.write(tmpl[:-1] + body + "}\n")
    return path


class Fail(Exception):
    pass


# ------------------------------------------------------------ zellij

def zj(session: str, *args: str, check: bool = True) -> str:
    r = subprocess.run(["zellij", "-s", session, *args], capture_output=True, text=True, timeout=20)
    if check and r.returncode != 0:
        raise RuntimeError(f"zellij {' '.join(args)}: {r.stderr.strip()}")
    return r.stdout


def tabs(session: str) -> list[dict]:
    out = []
    for line in zj(session, "action", "list-tabs").splitlines()[1:]:
        p = line.split(None, 2)
        if len(p) >= 2 and p[0].isdigit():
            out.append({"id": int(p[0]), "pos": int(p[1]), "name": p[2] if len(p) > 2 else ""})
    return sorted(out, key=lambda t: t["pos"])


MARKERS = ("+tab", "+group")


def names(session: str) -> list[str]:
    out = [t["name"] for t in tabs(session)]
    seen = [n for n in out if n in MARKERS]
    if seen:
        # 仮の名前は(差し替えた割り当てでは)一瞬でも見えてはいけない
        raise Fail(f"仮の名前が見えた: {out}")
    return out


def pane_commands(session: str, tab_name: str) -> list[str]:
    """そのタブのターミナルのペインで動いているコマンド。"""
    tab_id = next(t["id"] for t in tabs(session) if t["name"] == tab_name)
    panes = json.loads(zj(session, "action", "list-panes", "--json", "-a", "--command"))
    return [p.get("pane_command") or p.get("terminal_command") or ""
            for p in panes if not p.get("is_plugin") and p.get("tab_id") == tab_id]


def focused(session: str) -> dict[int, str]:
    """クライアント ID → そのクライアントが見ているタブの名前。"""
    panes = json.loads(zj(session, "action", "list-panes", "--json", "-a"))
    tab_of = {f"terminal_{p['id']}": p["tab_id"] for p in panes if not p.get("is_plugin")}
    tab_of.update({f"plugin_{p['id']}": p["tab_id"] for p in panes if p.get("is_plugin")})
    by_id = {t["id"]: t["name"] for t in tabs(session)}
    out = {}
    for line in zj(session, "action", "list-clients").splitlines()[1:]:
        p = line.split()
        if len(p) >= 2 and p[0].isdigit() and p[1] in tab_of:
            out[int(p[0])] = by_id.get(tab_of[p[1]], "?")
    return out


def kill(session: str) -> None:
    subprocess.run(["zellij", "kill-session", session], capture_output=True)
    subprocess.run(["zellij", "delete-session", "-f", session], capture_output=True)


class Client:
    """ダミーの端末で動く zellij のクライアント。"""

    def __init__(self, args: list[str], rows: int = 30, cols: int = 120):
        pid, fd = pty.fork()
        if pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            os.execvp("zellij", ["zellij", *args])
        self.pid, self.fd = pid, fd
        self.alive = True
        self.tail = b""
        threading.Thread(target=self._read, daemon=True).start()
        # 問い合わせへの返事が届かない場合に備えて、少し待ってからもう一度答える
        time.sleep(0.8)
        self._answer()

    def _answer(self) -> None:
        # kitty キーボードプロトコル対応(flags 0) / VT220 互換
        self.send(b"\x1b[?0u\x1b[?62;22c")

    def _read(self) -> None:
        while self.alive:
            try:
                r, _, _ = select.select([self.fd], [], [], 0.2)
                if not r:
                    continue
                data = os.read(self.fd, 65536)
            except OSError:
                return
            if not data:
                return
            buf = self.tail + data
            if b"\x1b[?u" in buf or b"\x1b[c" in buf or b"\x1b[0c" in buf:
                self._answer()
            self.tail = buf[-16:]

    def send(self, data: bytes) -> None:
        os.write(self.fd, data)

    def key(self, ch: str, *, ctrl=False, alt=False, super_=False, shift=False) -> None:
        mods = 1 + (1 if shift else 0) + (2 if alt else 0) + (4 if ctrl else 0) + (8 if super_ else 0)
        self.send(f"\x1b[{ord(ch)};{mods}u".encode())

    def cmd(self, ch: str) -> None:
        """Ctrl+Cmd(Super)+ch。Mac の Ghostty から届く形。"""
        self.key(ch, ctrl=True, super_=True)

    def close(self) -> None:
        self.alive = False
        try:
            os.kill(self.pid, 9)
            os.waitpid(self.pid, 0)
        except OSError:
            pass
        os.close(self.fd)


# ------------------------------------------------------------ 判定

def wait(desc: str, cond, timeout: float = 6.0):
    """cond() が真になるまで待つ。最後の値を返す。"""
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            last = cond()
            if last:
                # 遅れて余計なタブができないかを見るため、少し待ってからもう一度確かめる
                time.sleep(0.8)
                last = cond()
                if last:
                    return last
        except RuntimeError:
            pass
        time.sleep(0.2)
    raise Fail(f"{desc}: 満たされない(最後の値: {last!r})")


def expect_names(session: str, want: list[str], desc: str) -> None:
    got: list[str] = []

    def ok():
        nonlocal got
        got = names(session)
        return got == want
    try:
        wait(desc, ok)
    except Fail:
        raise Fail(f"{desc}\n      期待: {want}\n      実際: {got}")


def expect_focus(session: str, cid: int, want: str, desc: str) -> None:
    got = ""

    def ok():
        nonlocal got
        got = focused(session).get(cid, "")
        return got == want
    try:
        wait(desc, ok)
    except Fail:
        raise Fail(f"{desc}: 期待 {want!r} / 実際 {got!r}")


def ready(session: str, n_tabs: int) -> None:
    """セッションが立ち上がり、プラグインが動き出すまで待つ。"""
    wait("起動", lambda: len(tabs(session)) == n_tabs and all(not t["name"].startswith("Tab #") for t in tabs(session)),
         timeout=15)


def client_ids(session: str) -> list[int]:
    return sorted(focused(session))


# ------------------------------------------------------------ シナリオ

SCENARIOS = {}


def scenario(fn):
    SCENARIOS[fn.__name__] = fn
    return fn


def start(session: str, tabs_: list[tuple[str, str]] | None = None, focus: int = 0,
          background: bool = False) -> Client:
    kill(session)
    lay = layout(tabs_, focus) if tabs_ else None
    if background:
        # wk restore と同じく、クライアント無しで作ってから attach する
        args = ["attach", "--create-background", session, "options", "--default-layout", lay or "tab-groups"]
        subprocess.run(["zellij", *args], check=True, capture_output=True, cwd=f"{WORK}/alpha")
        time.sleep(1.5)
        c = Client(["attach", session])
    else:
        os.chdir(f"{WORK}/alpha")
        c = Client(["-s", session, *(["-n", lay] if lay else [])])
    ready(session, len(tabs_) if tabs_ else 1)
    if tabs_:
        # 裏で作ったセッションでは、レイアウトの focus が効かず最初のタブから始まるので、明示的に移る
        zj(session, "action", "go-to-tab-name", tabs_[focus][0])
        wait("最初のフォーカス", lambda: set(focused(session).values()) == {tabs_[focus][0]})
    return c


@scenario
def new_tab_basic():
    """O でグループ内に 1 つ、I で新しいグループに 1 つ。閉じたタブの ID が使い回されても整う。"""
    s = "t-basic"
    c = start(s)
    try:
        expect_names(s, ["misc:alpha"], "最初のタブ(Tab #1)が misc に入る")
        c.cmd("o")
        expect_names(s, ["misc:alpha", "misc:alpha"], "O で misc にタブが 1 つ増える")
        c.cmd("i")
        expect_names(s, ["misc:alpha", "misc:alpha", "new:alpha"], "I で新しいグループ new ができる")
        c.cmd("o")
        expect_names(s, ["misc:alpha", "misc:alpha", "new:alpha", "new:alpha"], "I の後の O は new に入る")
        zj(s, "action", "close-tab")
        expect_names(s, ["misc:alpha", "misc:alpha", "new:alpha"], "閉じる")
        c.cmd("o")
        expect_names(s, ["misc:alpha", "misc:alpha", "new:alpha", "new:alpha"], "閉じた後の O(ID の使い回し)")
        zj(s, "action", "close-tab")
        zj(s, "action", "close-tab")
        expect_names(s, ["misc:alpha", "misc:alpha"], "new を全部閉じる")
        c.cmd("i")
        expect_names(s, ["misc:alpha", "misc:alpha", "new:alpha"], "閉じた後の I(ID の使い回し)")
        c.cmd("i")
        expect_names(s, ["misc:alpha", "misc:alpha", "new:alpha", "new2:alpha"], "続けて I で new2")
    finally:
        c.close()
        kill(s)


@scenario
def new_tab_placement():
    """O はグループの最後のタブの次へ、I は末尾へ。名前はフォーカスしていたペインの cwd から。"""
    s = "t-place"
    base = [("dev:a", f"{WORK}/alpha"), ("dev:b", f"{WORK}/beta"),
            ("rpg:c", f"{WORK}/gamma"), ("rpg:d", f"{WORK}/alpha")]
    c = start(s, base, focus=0)
    try:
        c.cmd("o")
        expect_names(s, ["dev:a", "dev:b", "dev:alpha", "rpg:c", "rpg:d"], "dev:a から O → dev の末尾へ")
        zj(s, "action", "go-to-tab-name", "rpg:c")
        expect_focus(s, client_ids(s)[0], "rpg:c", "rpg:c へ移動")
        c.cmd("o")
        expect_names(s, ["dev:a", "dev:b", "dev:alpha", "rpg:c", "rpg:d", "rpg:gamma"], "rpg:c から O → rpg の末尾へ")
        zj(s, "action", "go-to-tab-name", "dev:b")
        expect_focus(s, client_ids(s)[0], "dev:b", "dev:b へ移動")
        c.cmd("i")
        expect_names(s, ["dev:a", "dev:b", "dev:alpha", "rpg:c", "rpg:d", "rpg:gamma", "new:beta"],
                     "I → 末尾に new")
    finally:
        c.close()
        kill(s)


@scenario
def new_tab_background_session():
    """wk restore と同じく裏で作ったセッションに attach した場合。"""
    s = "t-bg"
    c = start(s, [("dev:a", f"{WORK}/alpha"), ("rpg:c", f"{WORK}/gamma")], focus=1, background=True)
    try:
        c.cmd("o")
        expect_names(s, ["dev:a", "rpg:c", "rpg:gamma"], "O → rpg に入る")
        c.cmd("i")
        expect_names(s, ["dev:a", "rpg:c", "rpg:gamma", "new:gamma"], "I → new")
        zj(s, "action", "close-tab")
        expect_names(s, ["dev:a", "rpg:c", "rpg:gamma"], "閉じる")
        c.cmd("o")
        expect_names(s, ["dev:a", "rpg:c", "rpg:gamma", "rpg:gamma"], "閉じた後の O")
        c.cmd("i")
        expect_names(s, ["dev:a", "rpg:c", "rpg:gamma", "rpg:gamma", "new:gamma"], "閉じた後の I")
    finally:
        c.close()
        kill(s)


@scenario
def new_tab_two_clients():
    """クライアントが 2 つ。新しいタブは、押したクライアントが直前にいたグループに 1 つだけできる。

    ナビゲーション(H/L/N/P)はクライアントを区別できない(キーからのメッセージに送り主が無い)ので、
    ここではクライアントごとの移動に zellij 自身の NewTab だけを使う。
    """
    s = "t-two"
    a = start(s, [("dev:a", f"{WORK}/alpha"), ("rpg:c", f"{WORK}/gamma")], focus=0)
    b = Client(["attach", s])
    try:
        wait("2 つ目のクライアント", lambda: len(client_ids(s)) == 2, timeout=10)
        ca, cb = client_ids(s)
        b.cmd("i")
        expect_names(s, ["dev:a", "rpg:c", "new:alpha"], "B の I → new が 1 つ")
        expect_focus(s, ca, "dev:a", "A は dev:a のまま")
        a.cmd("o")
        expect_names(s, ["dev:a", "dev:alpha", "rpg:c", "new:alpha"], "A の O → dev に 1 つ")
        b.cmd("o")
        expect_names(s, ["dev:a", "dev:alpha", "rpg:c", "new:alpha", "new:alpha"], "B の O → new に 1 つ")
        expect_focus(s, ca, "dev:alpha", "A は自分の新しいタブ")
    finally:
        b.close()
        a.close()
        kill(s)


@scenario
def new_claude_tab():
    """Ctrl q(nav の command_tab)は、今のグループに claude が動くタブを 1 つ作る。
    dotfiles の config.kdl は command_tab を使っていないので、このシナリオの間だけ足す。"""
    s = "t-claude"
    conf = f"{CONF}/config.kdl"
    orig = open(conf).read()
    with open(conf, "w") as f:
        f.write(re.sub(r'(load_plugins \{.*?mode "nav"\n)', r'\1        command_tab "Ctrl q=claude"\n',
                       orig, count=1, flags=re.S))
    c = start(s, [("dev:a", f"{WORK}/alpha"), ("rpg:c", f"{WORK}/gamma")], focus=0)
    try:
        c.send(b"\x11")
        expect_names(s, ["dev:a", "dev:alpha", "rpg:c"], "Ctrl q → dev に 1 つ")
        wait("新しいタブで claude が動く", lambda: any("claude" in x for x in pane_commands(s, "dev:alpha")))
        cmds = pane_commands(s, "dev:alpha")
        if len(cmds) != 1:
            raise Fail(f"新しいタブのペインは 1 つのはず: {cmds}")
    finally:
        c.close()
        kill(s)
        with open(conf, "w") as f:
            f.write(orig)


@scenario
def new_tab_from_cli():
    """CLI の名前の無い new-tab(zellij 既定の Tab #N)は default_group:ディレクトリ名 になる。"""
    s = "t-cli"
    c = start(s, [("dev:a", f"{WORK}/alpha"), ("rpg:c", f"{WORK}/gamma")], focus=1)
    try:
        zj(s, "action", "new-tab", "--cwd", f"{WORK}/beta")
        wait("CLI の new-tab → misc:beta",
             lambda: [t["name"] for t in tabs(s)] == ["dev:a", "rpg:c", "misc:beta"])
    finally:
        c.close()
        kill(s)


@scenario
def navigation():
    """N/P はグループの中で回り込み、H/L はグループを移り、戻るとそのグループで最後に見ていたタブへ。"""
    s = "t-nav"
    c = start(s, [("dev:a", WORK), ("dev:b", WORK), ("dev:↳ c", WORK),
                  ("rpg:d", WORK), ("rpg:e", WORK)], focus=0)
    try:
        cid = client_ids(s)[0]
        for k, want in [("n", "dev:b"), ("n", "dev:↳ c"), ("n", "dev:a"), ("p", "dev:↳ c"),
                        ("l", "rpg:d"), ("n", "rpg:e"), ("n", "rpg:d"), ("p", "rpg:e"),
                        ("h", "dev:↳ c"), ("l", "rpg:e"), ("l", "dev:↳ c")]:
            c.cmd(k)
            expect_focus(s, cid, want, f"{k.upper()} → {want}")
    finally:
        c.close()
        kill(s)


def two_clients(s: str):
    a = start(s, [("dev:a", WORK), ("dev:b", WORK), ("rpg:c", WORK), ("rpg:d", WORK)], focus=0)
    b = Client(["attach", s])
    wait("2 つ目のクライアント", lambda: len(client_ids(s)) == 2, timeout=10)
    return a, b, *client_ids(s)


@scenario
def nav_two_clients():
    """既定(mirror_session false)では、H/L/N/P は押したクライアントだけを動かす。"""
    s = "t-nav2"
    a, b, ca, cb = two_clients(s)
    try:
        b.cmd("l")
        expect_focus(s, cb, "rpg:c", "B の L → B は rpg")
        expect_focus(s, ca, "dev:a", "A は dev:a のまま")
        a.cmd("n")
        expect_focus(s, ca, "dev:b", "A の N → A は dev:b")
        expect_focus(s, cb, "rpg:c", "B は rpg:c のまま")
        b.cmd("p")
        expect_focus(s, cb, "rpg:d", "B の P → B は rpg:d(回り込み)")
        expect_focus(s, ca, "dev:b", "A は dev:b のまま")
        a.cmd("l")
        expect_focus(s, ca, "rpg:c", "A の L → A は rpg:c(A がその前に rpg で見ていたタブは無い)")
        b.cmd("h")
        expect_focus(s, cb, "dev:a", "B の H → B は dev:a(B が最後に見ていた dev のタブ)")
        expect_focus(s, ca, "rpg:c", "A は rpg:c のまま")
    finally:
        b.close()
        a.close()
        kill(s)


@scenario
def nav_mirror_session():
    """mirror_session true では、zellij と同じく全員が一緒に動く。"""
    s = "t-mirror"
    conf = f"{CONF}/config.kdl"
    orig = open(conf).read()
    with open(conf, "a") as f:
        f.write("\nmirror_session true\n")
    try:
        a, b, ca, cb = two_clients(s)
        try:
            b.cmd("l")
            expect_focus(s, cb, "rpg:c", "B の L → B は rpg")
            expect_focus(s, ca, "rpg:c", "A も rpg")
            a.cmd("n")
            expect_focus(s, ca, "rpg:d", "A の N → A は rpg:d")
            expect_focus(s, cb, "rpg:d", "B も rpg:d")
            b.cmd("o")
            expect_names(s, ["dev:a", "dev:b", "rpg:c", "rpg:d", "rpg:work"], "B の O → 1 つだけ")
            expect_focus(s, ca, "rpg:work", "A も新しいタブ")
        finally:
            b.close()
            a.close()
            kill(s)
    finally:
        open(conf, "w").write(orig)


def floating_panes(session: str) -> list[dict]:
    panes = json.loads(zj(session, "action", "list-panes", "--json", "-a"))
    return [p for p in panes if p.get("is_floating") and not p.get("is_plugin")]


@scenario
def rename_two_clients():
    """U / Y は押したクライアントのタブに、今の名前が入った入力欄を開く。日本語も打てて、終わると閉じる。"""
    s = "t-rename"
    a, b, ca, cb = two_clients(s)
    try:
        b.cmd("l")
        expect_focus(s, cb, "rpg:c", "B が rpg へ")
        b.cmd("u")
        wait("B の U で入力欄が開く", lambda: len(floating_panes(s)) == 1)
        time.sleep(0.8)
        b.send("2題".encode())  # 今の題名「c」の後ろに足す
        time.sleep(0.3)
        b.send(b"\r")
        expect_names(s, ["dev:a", "dev:b", "rpg:c2題", "rpg:d"], "B の U → rpg:c の題名が c2題")
        wait("入力欄が閉じる", lambda: not floating_panes(s))
        a.cmd("y")
        wait("A の Y で入力欄が開く", lambda: len(floating_panes(s)) == 1)
        time.sleep(0.8)
        a.send(b"\x15")  # Ctrl+U で今の名前を消す
        a.send("仕事\r".encode())
        expect_names(s, ["仕事:a", "仕事:b", "rpg:c2題", "rpg:d"], "A の Y → dev が 仕事 に")
        wait("入力欄が閉じる", lambda: not floating_panes(s))
        b.cmd("u")
        wait("Esc 用の入力欄が開く", lambda: len(floating_panes(s)) == 1)
        time.sleep(0.8)
        b.send(b"zzz\x1b")
        wait("Esc で閉じる", lambda: not floating_panes(s))
        expect_names(s, ["仕事:a", "仕事:b", "rpg:c2題", "rpg:d"], "Esc では変わらない")
    finally:
        b.close()
        a.close()
        kill(s)


@scenario
def rename_keeps_marks():
    """題名の変更では、ツリーの印(↳)と状態マーク(✅ など)を残し、本文だけを編集する。"""
    s = "t-rename-mark"
    c = start(s, [("dev:a", WORK), ("dev:↳ ✅ foo", WORK)], focus=1)
    try:
        c.cmd("u")
        wait("入力欄が開く", lambda: len(floating_panes(s)) == 1)
        time.sleep(0.8)
        c.send(b"\x15bar\r")
        expect_names(s, ["dev:a", "dev:↳ ✅ bar"], "印を残して題名だけ bar に")
    finally:
        c.close()
        kill(s)


@scenario
def rename_double_click():
    """サイドバーのタブをダブルクリックすると、そのタブの題名の入力欄が開く。"""
    s = "t-rename-click"
    c = start(s, [("dev:a", WORK), ("dev:b", WORK)], focus=0)
    try:
        time.sleep(1.0)
        # サイドバー(左端)の行を上から順にダブルクリックして、入力欄が開く行を探す(SGR のマウス入力)
        for row in range(1, 12):
            for _ in range(2):
                c.send(f"\x1b[<0;5;{row}M\x1b[<0;5;{row}m".encode())
                time.sleep(0.05)
            time.sleep(0.6)
            if floating_panes(s):
                break
        wait("ダブルクリックで入力欄が開く", lambda: len(floating_panes(s)) == 1)
        time.sleep(0.8)
        c.send(b"\x15clicked\r")
        wait("どちらかのタブが dev:clicked に", lambda: "dev:clicked" in names(s))
        wait("入力欄が閉じる", lambda: not floating_panes(s))
    finally:
        c.close()
        kill(s)


def main() -> int:
    setup()
    picked = sys.argv[1:] or list(SCENARIOS)
    failed = 0
    for name in picked:
        fn = SCENARIOS[name]
        t0 = time.time()
        try:
            fn()
            print(f"ok    {name}  ({time.time() - t0:.1f}s)")
        except Fail as e:
            failed += 1
            print(f"FAIL  {name}: {e}")
        except Exception:
            failed += 1
            print(f"ERROR {name}")
            traceback.print_exc()
    print(f"\n{len(picked) - failed}/{len(picked)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
