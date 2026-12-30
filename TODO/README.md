# TODO folder

One file per entry: `TODO/<name>.md`, where `<name>` is a short, stable name for the task.

- Each entry file holds the plain description of the work: what to change, where, and which AGENTS.md sections apply.
- Add an entry by creating its file and pushing it to `main` (AGENTS.md §4). Never edit another entry's file — that is what keeps concurrent entries from merge conflicts.
- The session that implements an entry deletes its file in the same PR.
- Hand off to a new session with: `vibe "Work on the TODO '<name>' in TODO/<name>.md"` (run from the repo root).

Entries still listed in the legacy `TODO.md` at the repo root predate this folder; they are removed from `TODO.md` when implemented, and the legacy file goes away once it is empty.
