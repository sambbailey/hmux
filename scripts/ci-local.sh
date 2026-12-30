#!/usr/bin/env bash
# Run CI's jobs (.github/workflows/ci.yml: `rust` and `ui`) on Linux, locally,
# in a Docker or Podman container, against the last COMMIT (git archive HEAD). What you
# have uncommitted is not tested, which is exactly what a push would send.
#
# Usage: scripts/ci-local.sh [rust|ui|all] [--rebuild]   (HMUX_CI_ENGINE=docker|podman to force one)
#   rust       fmt, clippy -D warnings, cargo test --workspace, cargo audit
#   ui         npm ci, tsc, npm audit --omit=dev, npm test
#   all        both (default)
#   --rebuild  rebuild the image first (new Rust/Node, changed Containerfile)
#
# First run builds the image (several minutes: system libraries, Rust,
# cargo-audit). Build output and registry downloads are kept in named volumes
# (hmux-ci-target, hmux-ci-cargo-registry, hmux-ci-cargo-git), so later runs
# (a second full run at the same time gets its own target volume, -2 and so on)
# are incremental. 
#
# Cargo runs HMUX_CI_JOBS (default 3) jobs at once: a default Docker Desktop VM
# (~4 GiB) is OOM-killed by rustc at full parallelism, and debug info is off
# so the linker fits too.
#
# Note: the container is the host's architecture (arm64 on Apple Silicon), CI
# is x86_64. It catches Linux-vs-macOS differences, not arm-vs-x86 ones.
# Volumes are Docker/Podman named volumes; reset with `<engine> volume rm hmux-ci-target ...`.
set -euo pipefail
# Full runs queue on the machine (--help does not queue).
if [ -z "${HMUX_CI_QUEUED:-}" ] && [[ " $* " != *" --help "* && " $* " != *" -h "* ]]; then
  export HMUX_CI_QUEUED=1
  exec "$(dirname "$0")/full-run.sh" "$0" "$@"
fi
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

job=all
rebuild=0
for a in "$@"; do
  case "$a" in
    rust | ui | all) job="$a" ;;
    --rebuild) rebuild=1 ;;
    -h | --help) sed -n '2,19p' "$0"; exit 0 ;;
    *) echo "ci-local: unknown argument '$a' (see --help)" >&2; exit 2 ;;
  esac
done

# Docker or Podman, whichever has a running engine (HMUX_CI_ENGINE overrides).
engine="${HMUX_CI_ENGINE:-}"
if [ -z "$engine" ]; then
  for e in docker podman; do
    if command -v "$e" >/dev/null 2>&1 && "$e" info >/dev/null 2>&1; then engine="$e"; break; fi
  done
fi
[ -n "$engine" ] || { echo "ci-local: no running Docker or Podman engine (open Docker Desktop, or: podman machine start)" >&2; exit 1; }

image=hmux-ci
if [ "$rebuild" = 1 ] || ! "$engine" image inspect "$image" >/dev/null 2>&1; then
  echo "== building $image with $engine (first run is slow)"
  "$engine" build -t "$image" -f scripts/ci-local.Containerfile scripts
fi

rust_steps='
step() { echo; echo "== $*"; "$@"; }
step cargo fmt --all -- --check
step cargo clippy --workspace --all-targets -- -D warnings
step cargo test --workspace
step cargo test -p hmux-daemon --features dev
step cargo test -p hmux-daemon --features qa
step cargo audit
'
ui_steps='
step() { echo; echo "== $*"; "$@"; }
cd ui
step npm ci
step npx tsc --noEmit -p tsconfig.app.json
step npm audit --omit=dev
step npm test -- --watch=false
'
case "$job" in
  rust) steps="$rust_steps" ;;
  ui) steps="$ui_steps" ;;
  all) steps="$rust_steps
cd /home/ci/work
$ui_steps" ;;
esac

if [ -n "$(git status --porcelain)" ]; then
  echo "ci-local: note: the working tree has uncommitted changes; only HEAD ($(git rev-parse --short HEAD)) is tested" >&2
fi
echo "== testing commit $(git rev-parse --short HEAD) on Linux via $engine"

# tar -m: files are stamped now, not with the commit's time, or cargo could
# take a newer build of another branch in the cached target dir for this one.
# The archive goes in on stdin and is unpacked inside the container, so no
# host folder is mounted and nothing is written back to your checkout.
git archive HEAD | "$engine" run --rm -i \
  -v "hmux-ci-target$(scripts/slot-suffix.sh)":/cache/target \
  -v hmux-ci-cargo-registry:/home/ci/.cargo/registry \
  -v hmux-ci-cargo-git:/home/ci/.cargo/git \
  -e CARGO_BUILD_JOBS="${HMUX_CI_JOBS:-3}" \
  -e CARGO_PROFILE_DEV_DEBUG=0 \
  "$image" bash -c "set -euo pipefail; mkdir /home/ci/work && tar -x -m -C /home/ci/work && cd /home/ci/work && $steps"
echo
echo "ci-local: all green ($job) on $(git rev-parse --short HEAD)"
