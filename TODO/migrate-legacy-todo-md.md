Migrate the last remaining legacy entry out of the root `TODO.md` into the TODO folder, then delete the legacy file:

1. Create `TODO/flaky-user-in-git-test.md` with the plain description below (the `<name>` is the file name, so drop the `- [ ] flaky-user-in-git-test:` prefix).
2. Delete `TODO.md`.
3. Remove the now-obsolete legacy-`TODO.md` references: the last sentence of the TODO-handoff bullet in `AGENTS.md` §4 ("Entries that predate the folder and are still listed in the legacy `TODO.md` ...") and the last paragraph of `TODO/README.md`.
4. Delete this file (`TODO/migrate-legacy-todo-md.md`) in the same PR.

Original entry text from `TODO.md` (copy the description verbatim, without the `- [ ] flaky-user-in-git-test:` prefix):

> `user_in_git_detects_git_layer_vs_tmp_only` (src/cli/mod.rs:1421-1422) carries a duplicated `#[test]` attribute, so the test is registered twice in the same binary and its two parallel executions race on the one pid-keyed temp dir (`regroup-user-in-git-<pid>`) — intermittent `assertion failed: !user_in_git(...)` at src/cli/mod.rs:1433. Remove one `#[test]`, and give the temp dir a per-test tag (like the other tests do) so no two tests can ever share it. AGENTS.md §3–§4.

AGENTS.md §3–§4.
