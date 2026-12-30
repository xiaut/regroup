Add a tmux-based way to spin up work on a bunch of TODOs, alongside the existing single-TODO handoff command in `TODO/README.md`:

- New script `scripts/todo-tmux.sh`: if a tmux session named after the repo (e.g. `regroup-todos`) already exists, attach to it; otherwise create it with one window per TODO entry — one window per `TODO/<name>.md` (excluding `TODO/README.md`), each window named `<name>` and running `vibe "Work on the TODO '<name>' in TODO/<name>.md"` from the repo root. A window closes when its vibe session ends.
- Update the "Spinning up work on TODOs" section of `TODO/README.md` to document both paths: a single TODO via the `vibe` command directly; a bunch of TODOs via the one script command (`scripts/todo-tmux.sh`). Decide whether the script also gets a row in the AGENTS.md §8 scripts table or stays referenced from the README only.
- Delete this file (`TODO/tmux-todo-windows.md`) in the same PR.

AGENTS.md §3–§4.
