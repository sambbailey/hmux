#!/usr/bin/env bash
# Proof on Linux with no display: the four checks of
# docs/superpowers/specs/2026-12-29-proof-design.md, in a container.
#
# Usage: scripts/proof/run.sh [--rebuild]
#   HMUX_PROOF_ENGINE=docker|podman   force an engine
#   CONTAINER_CONNECTION=<name>       a Podman connection other than the default
#
# Tests the last COMMIT (git archive HEAD), like scripts/ci-local.sh. Builds
# hmux-daemon, hmux-hook and the UI in the container, then runs the checks
# twice. Output and screenshots are copied to target/proof-results/.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# Full runs queue on the machine.
if [ -z "${HMUX_PROOF_QUEUED:-}" ]; then
  export HMUX_PROOF_QUEUED=1
  exec "$here/../full-run.sh" "$0" "$@"
fi
cd "$here/../.."

rebuild=0
for a in "$@"; do
  case "$a" in
    --rebuild) rebuild=1 ;;
    -h | --help) sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "proof: unknown argument '$a' (see --help)" >&2; exit 2 ;;
  esac
done

# A hung engine never answers `info`, so give it 20 seconds.
answers() {
  "$1" info >/dev/null 2>&1 &
  local pid=$!
  for _ in $(seq 40); do
    kill -0 "$pid" 2>/dev/null || { wait "$pid"; return; }
    sleep 0.5
  done
  kill -9 "$pid" 2>/dev/null || true
  return 1
}
engine="${HMUX_PROOF_ENGINE:-}"
if [ -z "$engine" ]; then
  for e in podman docker; do
    if command -v "$e" >/dev/null 2>&1 && answers "$e"; then engine="$e"; break; fi
  done
fi
[ -n "$engine" ] || { echo "proof: no running Docker or Podman engine" >&2; exit 1; }

if [ "$rebuild" = 1 ] || ! "$engine" image inspect hmux-ci >/dev/null 2>&1; then
  echo "== building hmux-ci with $engine (first run is slow)"
  nice -n 19 "$engine" build -t hmux-ci -f scripts/ci-local.Containerfile scripts
fi
# The Containerfile starts FROM localhost/hmux-ci: Podman's name for that image,
# which Docker would take for a registry on localhost without this tag.
"$engine" tag hmux-ci localhost/hmux-ci
echo "== building hmux-proof"
nice -n 19 "$engine" build -t hmux-proof -f scripts/proof/Containerfile scripts/proof

echo "== testing commit $(git rev-parse --short HEAD) on Linux via $engine"
name="hmux-proof-$$"
out=target/proof-results
rm -rf "$out"
mkdir -p "$out"
trap '"$engine" rm -f "$name" >/dev/null 2>&1 || true' EXIT
status=0
# No host folder is mounted: the source goes in on stdin, results are copied out.
# --init reaps the processes the checks kill.
git archive HEAD | "$engine" run --init -i --name "$name" \
  -v "hmux-proof-target$("$here/../slot-suffix.sh")":/cache/target \
  -v hmux-ci-cargo-registry:/home/ci/.cargo/registry \
  -v hmux-ci-cargo-git:/home/ci/.cargo/git \
  -e CARGO_BUILD_JOBS="${HMUX_CI_JOBS:-3}" \
  -e CARGO_PROFILE_DEV_DEBUG=0 \
  hmux-proof bash -c 'set -euo pipefail; mkdir /home/ci/work && tar -x -m -C /home/ci/work && cd /home/ci/work && nice -n 19 bash scripts/proof/inside.sh' \
  2>&1 | tee "$out/output.log" || status=$?
"$engine" cp "$name:/tmp/proof-out/." "$out/" >/dev/null 2>&1 || echo "proof: no results to copy" >&2
exit "$status"
