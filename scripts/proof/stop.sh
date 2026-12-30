#!/bin/sh
# hmux's own Proof stop command: what outlives the app's process group.
# Only ever the tmux server on the run's own socket, ended by its process id.
: "${HMUX_PROOF_DIR:?}"
unset TMUX
tmux_dir=$(cat "$HMUX_PROOF_DIR/tmux-dir" 2>/dev/null)
if [ -n "$tmux_dir" ]; then
  pid=$(TMUX_TMPDIR="$tmux_dir" tmux -L hmux-proof display-message -p '#{pid}' 2>/dev/null)
  [ -n "$pid" ] && kill -TERM "$pid"
  case "$tmux_dir" in
    /tmp/hmux-proof-*) sleep 1 && rm -rf "$tmux_dir" ;;
  esac
fi
# Chat tabs' hosts stay behind a stopped daemon; their arguments name the run.
pkill -TERM -f -- "$HMUX_PROOF_DIR" 2>/dev/null
exit 0
