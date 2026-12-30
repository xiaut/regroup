Only unit tests exist; there is no `tests/` directory (audit.md "Nice 8"). Add integration tests covering:

- Full workflow: beacon received → device added → git sync round-trip between two local "devices"
- Name-conflict detection when two devices claim the same name
- Permission management on written config files (ties into TODO/config-file-permissions.md)

If any test drives `receive-*` subcommands over ssh, apply AGENTS.md §9 (install the branch-under-test binary on the target's PATH first).

AGENTS.md §3–§4, §9.
