#!/bin/sh
# Run a narrow test command with the check command's build cache, for Proof's
# broken copies: scripts/proof/test.sh cargo test -p <crate> <name>
set -eu
export CARGO_BUILD_JOBS=3
export CARGO_TARGET_DIR="${HMUX_CHECKS_TARGET:-$HOME/Library/Caches/hmux-checks/target}$(sh "$(dirname "$0")/../slot-suffix.sh")"
scripts/touch-sources.sh
exec "$@"
