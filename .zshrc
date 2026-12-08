# ------------------------- zinit modules
# auto install zinit
ZINIT_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}/zinit/zinit.git"
if [[ ! -d $ZINIT_HOME  ]]; then
  mkdir -p "$(dirname $ZINIT_HOME)"
  git clone https://github.com/zdharma-continuum/zinit.git "$ZINIT_HOME"
fi

source "${ZINIT_HOME}/zinit.zsh"

# ------------------------- variables

# ----------- locale
export LANGUAGE=ja_JP.UTF-8
export LC_ALL=ja_JP.UTF-8
export LANG=ja_JP.UTF-8

# ----------- terminfo
# Hosts without the terminal's terminfo entry (e.g. xterm-ghostty over SSH)
# fall back to xterm-256color; otherwise keep what the terminal set.
infocmp "$TERM" &>/dev/null || export TERM=xterm-256color

# ----------- local
export HOME_LOCAL="${HOME}/.local/"

# ----------- dotfiles
# set by the ~/.zshrc that setup.sh generates; fall back to the usual location
export SETTINGS_ROOT="${SETTINGS_ROOT:-${HOME}/dotfiles}"

# ----------- man
export MANPATH="${HOME_LOCAL}/man:/usr/local/man:${MANPATH}"

# ----------- editor
export EDITOR="nvim"

# ----------- golang
export GOPATH=$HOME

# ------------------------- bat
export BAT_THEME="OneHalfLight"

# ------------------------- mcat
export MCAT_THEME="makurai-light"
# mcat は環境変数(TERM/TERM_PROGRAM)で画像プロトコルを判定するため、
# TERM=xterm-256color になる zellij 内では ASCII 描画に落ちる。
# zellij 自体は kitty graphics に対応しているので明示的に指定する。
[[ -n "$ZELLIJ" ]] && alias mcat='mcat --kitty'

# ------------------------- fzf
export FZF_DEFAULT_OPTS='--height 40% --reverse --border'
export FZF_DEFAULT_COMMAND='fd --type f --hidden --follow --exclude .git'

# 画像ブラウザ: fzf で選びながら mcat でプレビューする。
# 使い方: imgf [dir]
#   Enter  フォルダなら中に入る(../ で親へ)。画像なら通常表示して終了。
#   Esc    終了。
# - 指定ディレクトリ直下のフォルダと画像だけを並べる(再帰しない)。
# - プレビューは fzf の非対話シェルで動くので alias が効かない。--kitty を明示する。
# - mcat は --no-center を付けても端末全体の幅で中央寄せするため、先頭の ESC[<n>C を sed で落とす。
# - FZF_DEFAULT_OPTS の --height 40% だと代替スクリーンを使わず、終了後に画像が残る。
#   --no-height で全画面にし、終了前に代替スクリーン上の画像を消しておく。
# - プレビュー枠は右 30%。パスを読みやすくし、画像の転送量も抑えるため狭めにしている。
# - --style full で入力・パス・一覧を左列、プレビューを右列に枠で分ける。
#   スクロールバーは枠線(細線)と見分けがつくよう太線にしている。
# - $(...) の中は対話シェルでは実行時にパースされ、# がコメントにならないので中に書かないこと。
imgf() {
  local dir=${1:-.} sel
  local clear='execute-silent(printf "\033_Ga=d,d=A\033\\\\" >/dev/tty)'
  dir=${dir:A}
  [[ -d $dir ]] || { print -u2 "imgf: not a directory: $dir"; return 1 }
  while true; do
    sel=$(
      builtin cd -q -- "$dir" && {
        [[ $dir != / ]] && print -r -- ../
        fd --max-depth 1 --type d --follow --no-ignore . | sort -V
        fd --max-depth 1 --type f --follow --no-ignore -e png -e jpg -e jpeg -e gif -e webp -e bmp -e svg . | sort -V
      } | fzf --no-height --no-sort --style full --no-border --scrollbar '┃' --header "$dir" --preview-window 'right,30%' \
            --bind "esc:$clear+abort" --bind "ctrl-c:$clear+abort" --bind "enter:$clear+accept" \
            --preview 'if [ -d {} ]; then ls -1 --color=always {}; else mcat --kitty --silent --img-width "${FZF_PREVIEW_COLUMNS}c" --img-height "$((FZF_PREVIEW_LINES - 1))c" {} | sed "1s/^\x1b\[[0-9]*C//"; fi'
    ) || return 0
    if [[ $sel == */ ]]; then
      dir=$dir/${sel%/}
      dir=${dir:A}
    else
      command mcat --kitty "$dir/$sel"
      return
    fi
  done
}

# ----------- path (OS-specific)
case ${OSTYPE} in
  darwin*)
    export PATH="$HOME/.cargo/bin:/usr/local/opt/llvm/bin:${HOME}/bin:${HOME}/.local/bin:/usr/local/bin:${SETTINGS_ROOT}/bin:${PATH}"
    ;;
  *)
    export PATH="$HOME/.cargo/bin:${HOME}/bin:${HOME}/.local/bin:${SETTINGS_ROOT}/bin:${PATH}"
    ;;
esac

# ------------------------- zinit

zinit ice wait"0" lucid; zinit light mollifier/anyframe

zinit ice wait"0" lucid as"program" from"gh-r"; zinit light junegunn/fzf
zinit ice wait"0" lucid as"program" from"gh-r" pick"*/ghq"; zinit light x-motemen/ghq

zinit ice wait"0" lucid atload"_zsh_autosuggest_start"
zinit light zsh-users/zsh-autosuggestions

zinit ice pick'git-escape-magic'
zinit light knu/zsh-git-escape-magic

# compinit を走らせてから、それまでに積まれた compdef を再生する
zinit ice wait"0" lucid atinit"zpcompinit; zpcdreplay"
zinit light zsh-users/zsh-syntax-highlighting

# ------------------------- basic options
HISTFILE=~/.zsh_history
HISTSIZE=10000
SAVEHIST=10000
setopt share_history
setopt inc_append_history
setopt hist_ignore_all_dups
setopt hist_ignore_dups
setopt hist_verify
setopt hist_reduce_blanks
setopt extended_glob

# ------------------------- functions (OS-specific)
case ${OSTYPE} in
  darwin*)
    google() { open -a "Google Chrome" "https://www.google.com/search?q=$*"; }
    ;;
esac

# ------------------------- events

# ------------------------- alias
alias dkc=docker-compose
alias vtuber="task list --label=VTuber"
alias doing="task doing"
alias closed="task closed"
alias xa="eza -lha --git --sort type"
alias za="zellij attach"

# ------------------------- key binding

# ----------- viins
bindkey -v
bindkey -v '^?' backward-delete-char

# ----------- history
autoload history-search-end
zle -N history-beginning-search-backward-end history-search-end
zle -N history-beginning-search-forward-end history-search-end

bindkey "^p" history-beginning-search-backward-end
bindkey "^n" history-beginning-search-forward-end

# ----------- anyframe
bindkey '^r' anyframe-widget-cd-ghq-repository

# ----------- zellij
# attach to (or create) the "main" zellij session on a remote host
function smux() {
  ssh -t "$@" "zellij attach --create main"
}

# ------------------------- load mise (OS-specific)
case ${OSTYPE} in
  darwin*|linux*)
    if [ -f $HOME/.local/bin/mise ]; then
      eval "$($HOME/.local/bin/mise activate zsh)"
      # `mise activate --shims` の出力はこの 2 行だけなので、起動のたびに mise を呼ばずに直接書く(約 0.15 秒の節約)
      export PATH="$HOME/.local/bin:$PATH"
      export PATH="${MISE_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/mise}/shims:$PATH"
    fi
    ;;
esac

# ----------- prompt setting (OS-specific)
POSH_CONFIG="${SETTINGS_ROOT}/oh-my-posh.json"
case ${OSTYPE} in
  darwin*)
    eval "$(oh-my-posh init zsh --config $POSH_CONFIG)"
    ;;
  *)
    if command -v oh-my-posh &> /dev/null; then
      eval "$(oh-my-posh init zsh --config $POSH_CONFIG)"
    fi
    ;;
esac

# ------------------------- load local config
# Host-specific settings can be placed in ~/.zshrc_local
if [ -f ~/.zshrc_local ]; then
  source ~/.zshrc_local
fi
