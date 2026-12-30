#!/usr/bin/env bash
# Spin up work on a bunch of TODOs at once (TODO/README.md → "Spinning up
# work on TODOs"): attach to the repo's TODO tmux session if it already
# exists, otherwise create it with one window per TODO entry — one window
# per TODO/<name>.md (excluding TODO/README.md), named <name>, running the
# single-TODO vibe command from the repo root. A window closes when its
# vibe session ends (tmux default: remain-on-exit is off).
# Not in the AGENTS.md §8 table on purpose: those rows cover the recurring
# §1–§6 processes (S1–S5); this one is a TODO-workflow utility referenced
# from TODO/README.md only.
# Usage: scripts/todo-tmux.sh   (run from anywhere inside the repo)
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
# Session is named after the repo, not the checkout: in a .worktrees/<name>
# worktree the toplevel basename is the worktree name, so derive the repo
# name from the common git dir instead.
common=$(git rev-parse --git-common-dir)
case $common in /*) ;; *) common=$root/$common ;; esac
session="$(basename "$(dirname "$common")")-todos"

if tmux has-session -t "=$session" 2>/dev/null; then
  exec tmux attach-session -t "=$session"
fi

shopt -s nullglob
files=(TODO/*.md)
shopt -u nullglob

names=()
for f in "${files[@]}"; do
  name=$(basename "$f" .md)
  if [ "$name" != "README" ]; then
    names+=("$name")
  fi
done

if [ "${#names[@]}" -eq 0 ]; then
  echo "no TODO entries in TODO/ — nothing to spin up" >&2
  exit 0
fi

for i in "${!names[@]}"; do
  name=${names[$i]}
  cmd="vibe \"Work on the TODO '$name' in TODO/$name.md\""
  if [ "$i" -eq 0 ]; then
    tmux new-session -d -s "$session" -n "$name" -c "$root" "$cmd"
  else
    tmux new-window -t "=$session" -n "$name" -c "$root" "$cmd"
  fi
done

exec tmux attach-session -t "=$session"
