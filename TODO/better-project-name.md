The project is currently named "regroup" — Cargo.toml package name and binary, GitHub repo `xiaut/regroup`, and the config root `~/.regroup-config/` (`CONFIG_DIR` in src/config/mod.rs:65). Find a better name and apply the rename everywhere:

- Choose the name with the developer first — the name itself is a specification decision (AGENTS.md §3), not an implementation detail.
- Crate/binary: Cargo.toml `name` + `homepage`; ripple effects — the binary is installed on peers' PATH and `receive-*` subcommands run as `regroup receive-...` over ssh (AGENTS.md §9), and `scripts/todo-tmux.sh` derives the tmux session name from the repo directory name.
- Config root: rename `~/.regroup-config` (`CONFIG_DIR`, src/config/mod.rs:65) and decide a migration/compat path for existing installs so users keep their shared git config and signing keys.
- Docs and repo: README.md, docs/, AGENTS.md, scripts/, and the GitHub repo name/remote.

AGENTS.md §3–§4.
