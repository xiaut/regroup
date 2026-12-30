Move TODO *management* out of `AGENTS.md` §4 into `TODO/README.md`. AGENTS.md §4 should keep only the rule — context-free work that would need a new PR must not be started in the current session; hand it off as a TODO entry in the `TODO/` folder — plus a pointer: "see `TODO/README.md` for TODO management". `TODO/README.md` becomes the home of TODO management:

- **when to add a TODO** (context-free fix/improvement that needs a new PR but not the current session's context — AGENTS.md §4),
- **how to write a TODO** (one `TODO/<name>.md` per entry, short stable `<name>` as the file name, plain description inside: what to change, where, which AGENTS.md sections apply; never edit another entry's file; add by pushing the new file directly to `origin main`),
- **how to spin up work on a bunch of TODOs** (handoff command `vibe "Work on the TODO '<name>' in TODO/<name>.md"` from the repo root; the implementing PR deletes `TODO/<name>.md` in the same branch).

The conflict rationale (per-entry files prevent merge conflicts on a shared `TODO.md`) lives in `TODO/README.md`, not in AGENTS.md. The exact structure/wording of the README is still to be settled with the developer before implementing (AGENTS.md §3). Coordinate with the `migrate-legacy-todo-md` TODO — both touch `AGENTS.md` §4 and `TODO/README.md`, so do not run them in parallel.

AGENTS.md §3–§4.
