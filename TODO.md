# TODO

- rename-local-device: only the local device may be renamed (ownership rule: a device only writes inside its own directory, so renaming another device's `devices/<name>/` would violate it) — wire a key (e.g. 'n') on the localhost row in src/ui/types.rs to the existing `Action::Rename` / `RENAME_QUESTION` (today no KeyBinding emits `Action::Rename`); renaming moves `devices/<name>/` in the git layer, commits, and updates the `~/.ssh/config` Host alias. Implement under AGENTS.md §1–§4 (worktree under `.worktrees/`, branch, draft PR on first commit) and remove this entry in the same PR
