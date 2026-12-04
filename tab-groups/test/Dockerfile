# tab-groups をコンテナの中の zellij で試すための環境。
# コンテナの中の zellij はホストのソケットと別なので、ホストで動いている zellij セッションには触れない。
FROM debian:trixie-slim
ARG ZELLIJ_VERSION=0.46.1
ARG TARGETARCH
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 ca-certificates curl procps fzf \
 && rm -rf /var/lib/apt/lists/*
RUN arch="$(case "${TARGETARCH:-amd64}" in arm64) echo aarch64 ;; *) echo x86_64 ;; esac)" \
 && curl -fsSL "https://github.com/zellij-org/zellij/releases/download/v${ZELLIJ_VERSION}/zellij-${arch}-unknown-linux-musl.tar.gz" \
    | tar -xz -C /usr/local/bin zellij \
 && zellij --version
ENV SHELL=/bin/bash TERM=xterm-256color LANG=C.UTF-8
