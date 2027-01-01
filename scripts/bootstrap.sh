#!/usr/bin/env bash
# AGENTS.md §1 + §2: fetch a remote's branches, then load project context.
# Usage: scripts/bootstrap.sh <remote>   (run from anywhere inside the repo)
set -euo pipefail
remote=${1:?usage: bootstrap.sh <remote>}
cd "$(git rev-parse --show-toplevel)"
git fetch "$remote" --prune
tree -I ".git|target" --dirsfirst
cat Cargo.toml
