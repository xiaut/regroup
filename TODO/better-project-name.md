## Status — paused (2027-01-01)

**Do not start the rename yet.** The developer has not chosen a replacement name and explicitly paused this subject. A future session must choose the name with the developer and obtain explicit approval of the full specification (AGENTS.md §3) before implementation.

Preferences recorded during that discussion, **not an approved implementation specification**:

- Config migration: **clean cutover** — rename `~/.regroup-config` to the chosen new root without a legacy symlink or fallback; all peers must be upgraded and reconfigured together.
- GitHub: once the name and specification are approved, the developer authorized renaming `xiaut/regroup` and updating the local repository remotes after the code PR is ready.

## Task

The project is currently named "regroup" — Cargo.toml package name and binary, GitHub repo `xiaut/regroup`, and the config root `~/.regroup-config/` (`CONFIG_DIR` in src/config/mod.rs:65). Find a better name and apply the rename everywhere:

- Choose the name with the developer first — the name itself is a specification decision (AGENTS.md §3), not an implementation detail.
- Crate/binary: Cargo.toml `name` + `homepage`; ripple effects — the binary is installed on peers' PATH and `receive-*` subcommands run as `regroup receive-...` over ssh (AGENTS.md §9), and `scripts/todo-tmux.sh` derives the tmux session name from the repo directory name.
- Config root: rename `~/.regroup-config` (`CONFIG_DIR`, src/config/mod.rs:65) and decide a migration/compat path for existing installs so users keep their shared git config and signing keys.
- Docs and repo: README.md, docs/, AGENTS.md, scripts/, and the GitHub repo name/remote.

AGENTS.md §3–§4.

## Name research (web search, 2026-12-30)

**Why "regroup" is bad:**

- GitHub search for `regroup` lands on **regex projects** — `oriser/regroup` (Go, 151 stars, "match regex group into go struct") and `rflynn/regroup` (Python, 31 stars, "generate a regular expression that describes a set of strings") — plus REGroup ML papers, a robotics group-tracking system, etc. Confusing for a LAN device-discovery tool.
- Dictionary meaning is military: "to reorganize forces after a defeat" — wrong connotation.
- crates.io name `regroup` is **taken** (unrelated crate "A crate for regrouping arrays", ~10k downloads, not yanked) — so `cargo publish` under this name is impossible anyway.

**Candidate "anynet" (any network) — checked:**

- GitHub: ~50 repos named anynet — `mileyan/AnyNet` (523 stars, deep-learning stereo), `unixpickle/anynet` (neural nets), `kinnay/anynet` (networking library), `AirGVN/anynet` (network diagnostic CLI), `ssiloti/Anynet` (P2P). High search confusion, though `xiaut/anynet` itself would be free.
- crates.io: `anynet` exists but **fully yanked** — yanked names stay reserved, so publishing is not possible.
- Domains: anynet.com registered since 1995 (AnyNet Global Services Corp), anynet.info / anynet.us taken; Eseye runs an "AnyNet" DNS product.

**Free on crates.io (API 404 on 2026-12-30):** `everynet`, `anynetwork`, `localnet`.

**Constraint to record:** if the project is ever published to crates.io, the crate name must be free there — yanked names remain reserved. For a git-installed binary the crates.io name doesn't matter, but GitHub search confusion does.
