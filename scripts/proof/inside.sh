#!/usr/bin/env bash
# Runs inside the container (see run.sh): build, then the four checks twice.
set -euo pipefail
mkdir -p /tmp/proof-out

echo "== build hmux-daemon and hmux-hook"
cargo build -p hmux-daemon -p hmux-hook
echo "== build UI"
(cd ui && npm ci --no-audit --no-fund && npx ng build)

echo "== system"
. /etc/os-release
echo "$PRETTY_NAME, $(uname -m), DISPLAY=${DISPLAY:-unset} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-unset}"
tmux -V
cp /opt/proof/libs-added.txt /tmp/proof-out/

# Playwright is installed in the image, outside the source tree.
ln -sfn /opt/proof/node_modules scripts/proof/node_modules
status=0
for run in 1 2; do
  echo
  echo "== run $run of 2"
  node --disable-warning=ExperimentalWarning scripts/proof/proof.mjs "/tmp/proof-out/run$run" || status=1
done
[ "$status" = 0 ] && echo "proof: all four checks passed twice" || echo "proof: FAILED"
exit "$status"
