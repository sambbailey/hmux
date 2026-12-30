#!/bin/bash
# Remove worktrees, and their branches, once they are merged into master.
#
#   scripts/clean-worktrees.sh             every merged worktree
#   scripts/clean-worktrees.sh --dry-run   only say what would happen
#   scripts/clean-worktrees.sh --install   run it for the merged branch after each `git merge`
#
# Kept, with the reason: anything with uncommitted, untracked or unusual ignored
# files, and anything a process works in or was started from (hmux Dev runs from
# the worktree it was built in). An agent's shell can work in a folder
# without its process being there, so the full run also keeps what was touched
# in the last hour. Notes in .superpowers move to the main checkout. HMUX_KEEP_WORKTREE=1 git merge … keeps the branch's worktree.
set -uo pipefail

# Ignored files that are only build output, and the notes that are saved below.
built='(^|/)(target|node_modules|dist|\.angular|\.build|\.DS_Store|__pycache__|hook\.cache\.json|\.superpowers)/?$'
built+='|^src-tauri/(binaries|gen)/$|^phone/gen/(schemas|apple/(\.tauri|Externals|build))/$'

mode=all
case "${1:-}" in
  '') ;;
  --dry-run) mode=dry ;;
  --install) mode=install ;;
  --just-merged) mode=hook ;; # from the post-merge hook
  *) sed -n '2,6p' "$0"; exit 2 ;;
esac

git_dir=$(cd "$(git rev-parse --git-common-dir)" && pwd -P) || exit 1
main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')

if [ $mode = install ]; then
  hook="$git_dir/hooks/post-merge"
  if [ -e "$hook" ] && ! grep -q clean-worktrees "$hook"; then
    echo "There is another post-merge hook already: $hook" >&2
    exit 1
  fi
  mkdir -p "$git_dir/hooks"
  cat > "$hook" <<'HOOK'
#!/bin/sh
# Installed by scripts/clean-worktrees.sh --install
script="$(git rev-parse --show-toplevel)/scripts/clean-worktrees.sh"
[ -x "$script" ] && "$script" --just-merged
exit 0
HOOK
  chmod +x "$hook"
  echo "Installed $hook"
  exit 0
fi

merged=
if [ $mode = hook ]; then
  [ -z "${HMUX_KEEP_WORKTREE:-}" ] || exit 0
  [ "$(git symbolic-ref --short -q HEAD)" = master ] || exit 0
  # A squash or fast-forward has no second parent: nothing to go by.
  merged=$(git rev-parse -q --verify 'HEAD^2') || exit 0
fi

# Commits master has been at. A branch at one of them may be new, with no work in
# it yet. The reflog has those that a fast-forward put on a second parent.
mainline=$(git rev-list --first-parent master && git reflog show --format=%H master) || exit 1
# The test suite leaves tmux servers behind (hmux-test-<name>-<pid of the run>-<n>)
# until its next run: those of a run that has ended do not count.
leftovers=' '
while read -r pid run; do
  kill -0 "$run" 2>/dev/null || leftovers+="$pid "
done < <(ps -axo pid=,command= | sed -nE 's/^ *([0-9]+) [^ ]*tmux -L hmux-test-[a-z0-9-]*-([0-9]+)-[0-9]+ .*/\1 \2/p')
in_use=$(lsof -w -a -u "$(id -u)" -d cwd,txt -Fpn 2>/dev/null |
  awk -v skip="$leftovers" '/^p/ { on = !index(skip, " " substr($0, 2) " ") } /^n/ && on { print substr($0, 2) }')

# Copies what the main checkout does not have; fails when a file differs there.
save_notes() {
  local file to
  while IFS= read -r -d '' file; do
    to="$main/.superpowers/${file#"$1"/}"
    if [ -e "$to" ]; then
      cmp -s "$file" "$to" || return 1
    else
      mkdir -p "$(dirname "$to")" && cp -p "$file" "$to" || return 1
    fi
  done < <(find "$1" -type f -print0)
}

consider() { # path branch
  local path=$1 branch=$2 name tip why='' state odd dir
  name=$(basename "$path")
  tip=$(git rev-parse -q --verify "refs/heads/$branch") || return
  if [ $mode = hook ]; then
    [ "$tip" = "$merged" ] || return
  elif ! git merge-base --is-ancestor "$tip" master; then
    return
  fi
  dir=$(git -C "$path" rev-parse --absolute-git-dir 2>/dev/null)
  if grep -qx "$tip" <<< "$mainline"; then
    why='no commits of its own (new, or fast-forwarded)'
  elif [ -z "$dir" ] || [ -e "$dir/locked" ]; then
    why='locked or missing'
  elif ! state=$(git --no-optional-locks -C "$path" status --porcelain --ignored); then
    why='git status failed'
  elif grep -qv '^!!' <<< "${state:-!!}"; then
    why='uncommitted or untracked files'
  elif odd=$(sed -n 's/^!! //p' <<< "$state" | grep -vE "$built" | head -3 | tr '\n' ' ') && [ -n "$odd" ]; then
    why="ignored files: $odd"
  elif [ -z "$in_use" ]; then
    why='could not see what is in use'
  elif awk -v p="$path" '$0 == p || index($0, p "/") == 1 { hit = 1 } END { exit !hit }' <<< "$in_use"; then
    why='a process works in it or runs from it'
  elif [ $mode != hook ] && [ -n "$(find "$dir/HEAD" "$dir/logs/HEAD" -mmin -60 2>/dev/null)" ]; then
    why='used in the last hour'
  fi
  if [ -n "$why" ]; then
    echo "kept     $name ($branch): $why"
  elif [ $mode = dry ]; then
    echo "would go $name ($branch)"
  elif [ -d "$path/.superpowers" ] && ! save_notes "$path/.superpowers"; then
    echo "kept     $name ($branch): could not save its notes"
  elif git worktree remove "$path" && git update-ref -d "refs/heads/$branch" "$tip"; then
    git config --remove-section "branch.$branch" 2>/dev/null
    echo "removed  $name ($branch, was ${tip:0:8})"
  fi
}

path=
while IFS= read -r line; do
  case "$line" in
    'worktree '*) path=${line#worktree } ;;
    'branch refs/heads/'*) [ "$path" = "$main" ] || consider "$path" "${line#branch refs/heads/}" ;;
  esac
done < <(git worktree list --porcelain)
