# ops Module — the feature layer

`ops` is regroup's feature layer: every user-facing capability lives here,
behind functions that know nothing about terminals. The TUI front-end
(`interactive`, `tui`), a future CLI, or any Rust program embedding the
`regroup` library all call the same functions.

> **Target of the upcoming refactor:** today these functions live in
> `src/cli/` inside the binary; the refactor moves them into the library as
> `regroup::ops`, with the log sink in `regroup::logging` and
> `process::exit` replaced by returned `Result`s.

## Module Structure

```
ops/
├── mod.rs
├── devices.rs   # add / remove / wipe devices, name-conflict helpers
├── sync.rs      # git sync of the config repo, signing-key trust
├── keys.rs      # connection key pairs, authorized_keys, connection IDs
├── shell.rs     # setup_cd: install the 'regroup-cd' shell function
├── selftest.rs  # environment checks as a library feature
└── help.rs      # help text shared with the TUI '?' panel
```

One file per capability: adding a feature means adding a file here (and a
section below), not growing an existing one. The same one-file-per-topic
rule applies to the data layers (`config/`, `discovery/`, `git/`, `ssh/`) —
see [Architecture](../architecture.md#file-layout-one-file-per-responsibility).

## Rules

- **No front-end dependencies.** `ops` may use `logging`, `config`,
  `discovery`, `git`, `ssh`, `signing` — never `ui` / `tui` / `interactive`.
- **No `process::exit`.** Return `Result<_, String>`; the caller decides how
  to report failures and which exit code to use.
- **Report through `regroup::logging`** (`log`, `log_device`, `warn`): the
  sink is stdout until a front-end installs its own (see
  [Logging policy](../logging.md)).

## devices.rs

| Function | Purpose |
|----------|---------|
| `add_device_to_config(home, ssh_config, beacon, name, new_count) -> Option<Device>` | Verify the announced host key, write the placeholder device file to the `tmp/` overlay (never committed), update `~/.ssh/config` |
| `add_local_device_to_config(home) -> bool` | Add the **local** device to the shared configuration (device file + current user file, committed). The localhost is never added implicitly — this and the TUI localhost row (`a`) are the only two local add paths; the remote `regroup receive-add-local` call (and the first step of `receive-install-key`) go through this |
| `remove_local_device_from_config(home) -> bool` | Remove the local device from the shared configuration (git-layer directory deleted and the deletion committed; `tmp/` overlay kept) |
| `remove_device(home, ssh_config, device, last_ip) -> bool` | Delete the device directory in both proxy layers (`git/` deletion committed, propagates via sync; `tmp/` copy removed) + local traces |
| `remove_local_traces(home, ssh_config, device, last_ip)` | `~/.ssh/config` block, known_hosts entries (last known IP), git remote |
| `wipe(home, ssh_config, devices) -> Result<(), String>` | Remove all regroup `Host` blocks, then delete `~/.regroup-config` entirely |
| `device_name_taken` / `find_name_conflicts` / `unique_device_name` | Name-collision checks; `NameConflict` = `RegroupDevice` / `DeviceFileOnDisk` / `SshConfigBlock` |

## sync.rs

| Function | Purpose |
|----------|---------|
| `sync_git(home, temp_users, scope)` | Configure a git remote for every known device (except self), then pull from and push to each in-scope `user@device` target; per-target results are always logged. `scope` is a `SyncScope`: `All` (every device, every user), `Device(name)` (one device, every user of it), `User { device, user }` (every device and user, except `device` as `user` only) — set by where in the TUI the sync was triggered |
| `trust_new_signing_key(home, beacon)` | After a signing-key rotation is accepted, pull the device's authoritative `device.json` |

## keys.rs — connection key management

`generate_key_pair`, `get_public_key`, `install_authorized_key`,
`remove_authorized_key`, `is_reachable`, `get_config_dir`, `commit_changes`,
`parse_connection_id`, `build_connection_id`, `get_local_device_name`,
`get_current_user`.

Used on both sides of a key installation: by the internal `receive-*`
subcommands on the target device (see [internal.md](internal.md)), and by the
TUI key actions on the source device, which then run
`ssh user@device regroup receive-install-key ...` / `receive-remove-key ...`.

Two details matter for the key actions to work from the TUI's temporary
CLI mode on any network:

- The transport address is the **IP the device advertised in its beacon**
  (`known_ip` in the interactive state), never the device name: no DNS, no
  `~/.ssh/config` alias — regroup writes that alias itself, so resolving
  through it would be circular and would break wherever the name does not
  resolve. `is_reachable` is therefore a plain TCP connect to `ip:port`; it
  must not run an authenticated `ssh ... true` probe either, because
  installing a key is exactly the case where only password auth is
  available yet. The key actions dial `ssh -p <port> <user>@<ip>` directly
  (options before the destination).
- The key actions spawn `ssh` with **inherited** stdin/stdout/stderr, so the
  password prompt is shown and can be answered. Capturing the streams with
  `Command::output()` nulls the child's stdin and makes password auth
  impossible (`Permission denied (publickey,password)` with no prompt).

## shell.rs

`shell_rc_file(home)` and `setup_cd(home) -> Result<PathBuf, String>` —
install or refresh the `regroup-cd` shell function in `~/.zshrc` /
`~/.bashrc`. Reachable from the TUI (key `c` with an added row selected in
the Devices panel).

## selftest.rs

`run() -> SelftestReport` — checks that `ssh-keyscan`, `ssh-keygen` and `git`
are present, and that regroup's fingerprint computation agrees with
`ssh-keygen -lf`. The report exposes `tools_ok`, `fingerprint_ok` and
`ok()`; **there is no exit code** — the former `regroup selftest` subcommand
is dropped from the binary and this library feature replaces it.

## help.rs

`usage_text() -> &'static str` — the help text shown by the TUI `?` panel
(and printed by the plain fallback's help). It describes the interactive
commands only; the dropped CLI subcommands are not listed.
