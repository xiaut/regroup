#!/usr/bin/env bash
# AGENTS.md §4: create the worktree inside .worktrees/, create/reuse the
# branch, and push it so it is backed by a remote branch from the start.
# The draft PR is opened on the first commit — see scripts/first-commit.sh.
# Usage: scripts/new-work.sh <remote> <worktree-name> <branch> [base-ref=main]
set -euo pipefail
remote=${1:?usage: new-work.sh <remote> <worktree-name> <branch> [base-ref=main]}
name=${2:?missing <worktree-name>}
branch=${3:?missing <branch>}
base=${4:-main}
root=$(cd "$(git rev-parse --git-common-dir)/.." && pwd)
cd "$root"
git fetch "$remote" --prune
if git ls-remote --exit-code --heads "$remote" "$branch" >/dev/null; then
  # §4: one (worktree, branch, PR) per session — reuse the existing remote branch.
  git worktree add ".worktrees/$name" -b "$branch" "$remote/$branch"
else
  git worktree add ".worktrees/$name" -b "$branch" "$remote/$base"
fi
git -C ".worktrees/$name" push -u "$remote" "$branch"
