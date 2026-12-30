# TODO

- [ ] flaky-user-in-git-test: `user_in_git_detects_git_layer_vs_tmp_only` (src/cli/mod.rs:1421-1422) carries a duplicated `#[test]` attribute, so the test is registered twice in the same binary and its two parallel executions race on the one pid-keyed temp dir (`regroup-user-in-git-<pid>`) — intermittent `assertion failed: !user_in_git(...)` at src/cli/mod.rs:1433. Remove one `#[test]`, and give the temp dir a per-test tag (like the other tests do) so no two tests can ever share it. AGENTS.md §3–§4.
