# Linux image for scripts/ci-local.sh: the same system libraries and tools the
# `rust` and `ui` jobs in .github/workflows/ci.yml install on ubuntu-latest,
# so a Linux-only test failure shows up here before it shows up on CI.
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive

# Same packages as the CI step "Tauri's Linux system libraries, tmux and zsh",
# plus what a bare image lacks (compiler, git, curl).
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential pkg-config git curl ca-certificates xz-utils \
      libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
      librsvg2-dev libsoup-3.0-dev tmux rsync zsh \
    && rm -rf /var/lib/apt/lists/*

# Node 22 (CI: actions/setup-node node-version 22), from nodejs.org, checked
# against the published SHA-256 list.
RUN set -eux; \
    arch="$(uname -m)"; case "$arch" in aarch64) n=arm64 ;; x86_64) n=x64 ;; *) exit 1 ;; esac; \
    base=https://nodejs.org/dist/latest-v22.x; \
    curl -fsSL "$base/SHASUMS256.txt" -o /tmp/SHASUMS256.txt; \
    file="$(grep "linux-$n.tar.xz" /tmp/SHASUMS256.txt | awk '{print $2}')"; \
    curl -fsSL "$base/$file" -o "/tmp/$file"; \
    (cd /tmp && grep " $file\$" SHASUMS256.txt | sha256sum -c -); \
    tar -xJf "/tmp/$file" -C /usr/local --strip-components=1; \
    rm -f "/tmp/$file" /tmp/SHASUMS256.txt; \
    node --version

# CI runs as an unprivileged user, so permission-dependent tests behave the same.
# /cache/target and the cargo registry/git dirs are the folders ci-local.sh
# mounts named volumes on, so re-runs reuse downloads and builds.
RUN (userdel -r ubuntu 2>/dev/null || true) \
    && useradd -m -u 1000 ci \
    && mkdir -p /cache/target /home/ci/.cargo/registry /home/ci/.cargo/git \
    && chown -R ci:ci /cache /home/ci
USER ci
ENV HOME=/home/ci \
    CARGO_TARGET_DIR=/cache/target \
    CARGO_INCREMENTAL=0 \
    CARGO_TERM_COLOR=always \
    CI=true \
    PATH=/home/ci/.cargo/bin:/usr/local/bin:/usr/bin:/bin

# Stable Rust with clippy and rustfmt (CI: dtolnay/rust-toolchain@stable).
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal \
      --default-toolchain stable -c clippy -c rustfmt --no-modify-path

# cargo-audit, for the "Dependency advisories" step (installed once into the image).
RUN cargo install cargo-audit --locked
