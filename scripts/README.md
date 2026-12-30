# scripts/

Automation for this repo. All scripts fail fast (`set -euo pipefail`) and stay inside the workdir.

- The recurring process scripts S1–S5 (AGENTS.md §1–§6) are documented in the AGENTS.md §8 table — run them instead of re-deriving the commands.
- One-off utilities that are not part of those recurring processes are documented below — the AGENTS.md §8 table deliberately lists only S1–S5.

## One-off utilities

- `todo-tmux.sh` — spin up work on a bunch of TODOs: attach to the repo's tmux session (`<repo>-todos`, e.g. `regroup-todos`) if it already exists, otherwise create it with one window per `TODO/<name>.md` (excluding `TODO/README.md`) — each window named `<name>` and running `vibe "Work on the TODO '<name>' in TODO/<name>.md"` from the repo root; a window closes when its vibe session ends. Usage: `scripts/todo-tmux.sh` (run from anywhere inside the repo). Workflow context: `TODO/README.md` → "Spinning up work on TODOs".
