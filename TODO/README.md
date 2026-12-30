# TODO folder

One file per entry: `TODO/<name>.md`, where `<name>` is a short, stable name for the task. Per-entry files prevent the merge conflicts that a single shared `TODO.md` caused when concurrent sessions handed off work.

## When to add a TODO

Context-free work — a fix or improvement that would need a new PR but does not need the current session's context, including anything unrelated or only slightly related to the current task — must not be started in the current session (AGENTS.md §4, one-tuple rule). Hand it off as a TODO entry instead.

## How to write a TODO

- In the **main checkout**, on `main`, create a new file `TODO/<name>.md` with a short stable `<name>` as the file name.
- The file holds the plain description of the work: what to change, where, and which AGENTS.md sections apply.
- Commit (with the required trailer) and push directly to `origin main`.
- Never edit another entry's file — that is what keeps concurrent entries from conflicting.

## Spinning up work on TODOs

Two paths, both referencing a TODO **by name only** — `<name>` is the file name, so never reference an entry by list position:

- **A single TODO** — end the handing-off reply with a ready-to-use command that opens a **new session**:

  ```bash
  vibe "Work on the TODO '<name>' in TODO/<name>.md"   # run from the repo root
  ```

- **A bunch of TODOs** — one script command attaches to the repo's TODO tmux session if it already exists (`<repo>-todos`, e.g. `regroup-todos`), otherwise creates it with one window per TODO entry — one window per `TODO/<name>.md` (excluding `TODO/README.md`), named `<name>`, each running the command above from the repo root; a window closes when its vibe session ends:

  ```bash
  scripts/todo-tmux.sh   # run from anywhere inside the repo (documented in scripts/README.md)
  ```

The new session follows AGENTS.md §1–§4 on its own and reads the full instructions from the entry file. The PR that implements a TODO must also **delete `TODO/<name>.md`** in the same branch — the TODO removal is part of the PR, not a separate change.
