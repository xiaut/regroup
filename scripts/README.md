# scripts/

Automation for this repo. All scripts fail fast (`set -euo pipefail`) and stay inside the workdir. AGENTS.md §8 points here whenever a section mentions a script or anything under `scripts/` is about to be run.

## Recurring process scripts (AGENTS.md §1–§6)

Run the script instead of re-deriving the commands:

| Script | Covers | Usage |
|---|---|---|
| `scripts/bootstrap.sh` | §1 + §2 | `scripts/bootstrap.sh <remote>` (anywhere in the repo) |
| `scripts/new-work.sh` | §4 worktree + branch + push | `scripts/new-work.sh <remote> <worktree-name> <branch> [base-ref=main]` |
| `scripts/first-commit.sh` | §4 commit + push + draft PR | `scripts/first-commit.sh <remote> "<commit message>"` (inside the worktree) |
| `scripts/finish-pr.sh` | §4 ready-for-review + test reminders (only if accurate) | `scripts/finish-pr.sh <remote>` (inside `.worktrees/<name>`) |
| `scripts/merged-cleanup.sh` | §6 post-merge cleanup | `scripts/merged-cleanup.sh <remote> <worktree-name> <branch>` (anywhere in the repo) |

The remote name is required and must be the first argument. Fetching is limited to that remote, and remote-tracking refs and pushes use it. The PR scripts (`new-work.sh`, `first-commit.sh`, `finish-pr.sh`) automate the PR steps with `gh` (`gh pr create --draft`, `gh pr ready`, `gh pr view`); `gh` must be authenticated on the machine running them. The `remote` argument configures Git operations only; `gh` resolves the repository itself. `merged-cleanup.sh` deletes the branch — local (`git branch -D`) and remote — only when `git diff <remote>/main <branch>` is empty.

PR naming rule: the draft PR opened by `first-commit.sh` is named after the commit — the first line of the commit message becomes the PR title, the remaining lines the PR body. So write the commit message as a one-line subject followed by the description.

## One-off utilities

Not part of the recurring §1–§6 processes, so not in the table above:

- `todo-tmux.sh` — spin up work on a bunch of TODOs: attach to the repo's tmux session (`<repo>-todos`, e.g. `regroup-todos`) if it already exists, otherwise create it with one window per `TODO/<name>.md` (excluding `TODO/README.md`) — each window named `<name>` and running `vibe "Work on the TODO '<name>' in TODO/<name>.md"` from the repo root; a window closes when its vibe session ends. Usage: `scripts/todo-tmux.sh` (run from anywhere inside the repo). Workflow context: `TODO/README.md` → "Spinning up work on TODOs".
