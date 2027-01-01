#!/usr/bin/env bash
# AGENTS.md §6: post-merge cleanup, in the mandated order.
# Usage: scripts/merged-cleanup.sh <remote> <worktree-name> <branch>   (run from anywhere in the repo)
set -euo pipefail
remote=${1:?usage: merged-cleanup.sh <remote> <worktree-name> <branch>}
name=${2:?missing <worktree-name>}
branch=${3:?missing <branch>}
root=$(cd "$(git rev-parse --git-common-dir)/.." && pwd)
main_wt=$(git -C "$root" worktree list --porcelain | awk '/^worktree /{wt=$2} /^branch refs\/heads\/main$/{print wt}')

# 1. Fetch so the local refs reflect the merge.
git -C "$root" fetch "$remote" --prune
# 2. Fast-forward the main checkout only; never reset, never force.
if git -C "$main_wt" merge --ff-only "$remote/main"; then
  echo "main fast-forwarded to $remote/main"
else
  echo "main is not fast-forwardable; left as is (§6)" >&2
fi
# 3. Remove the worktree.
git -C "$root" worktree remove "$root/.worktrees/$name"
git -C "$root" worktree prune
# 4. Delete the branch — local and remote — only if its content is fully in <remote>/main.
#    git cherry can show '+' after a squash merge, so gate on an empty diff instead (§6).
if [ -n "$(git -C "$root" diff "$remote/main" "$branch")" ]; then
  echo "branch $branch still differs from $remote/main; keeping it (§6)" >&2
  exit 1
fi
# Local first: deletable only now that the worktree (step 3) is gone, and -D because
# a squash merge leaves the branch a non-ancestor of main even when the diff is empty.
git -C "$root" branch -D "$branch"
git -C "$root" push "$remote" --delete "$branch"
