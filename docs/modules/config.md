# config Module

The `config` module handles configuration loading, validation, and storage.
It is a **library module** (`regroup::config`) in the target crate layout —
shared by the binary's front-ends and any program embedding the library.

## Overview

This module manages the device configuration stored under `~/.regroup-config/`. All access goes through a **proxy** that merges two layers:

- `~/.regroup-config/git/` — the git repository, source of truth, synced with peers
- `~/.regroup-config/tmp/` — temporary overlay for not-yet-authoritative data (beacon-derived placeholders, temporary users); never committed or synced

Reads merge the layers as `git/ ∪ (tmp/ − git/)`: on overlap `git/` wins and the stale `tmp/` copy is purged (lazily on read, eagerly after each sync). Deletes apply to both layers. All state therefore lives on disk in `git/` + `tmp/`; in-memory structures are only a cache of this merged view. See [Storage Rules](../../storage.md#configuration-proxy-the-tmp-overlay).

## Module Structure

```
config/
├── mod.rs          # Device/Conf types, storage constants, path helpers
├── proxy.rs        # git/ + tmp/ merged reads, lazy purge, deletes in both layers
├── loading.rs      # load_config(): ensure repo, scan devices/ through the proxy; the
│                   #   local device is NEVER added implicitly — it joins the shared
│                   #   config only via an explicit add (TUI 'a' on the localhost row,
│                   #   or the `regroup receive-add-local` remote call)
├── device.rs       # device file (device.json) load/save, incl. the optional default_user field + validation tests
├── connection.rs   # connection files: naming rule, ownership enforcement, loader
├── users.rs        # users/<user>.json: one file per known user
├── name.rs         # validated device-name newtype
├── settings.rs     # local settings.json at ~/.regroup-config/ (udp_port, wait_secs; not synced)
├── validation.rs   # Device sanity checks (localhost, empty keys, ...)
└── json_helpers.rs # Internal JSON parsing helpers
```

## Key Types

### Device

Represents a device in the configuration:

```rust
pub struct Device {
    pub name: String,
    pub ssh_public_key: SshPublicKey,
    pub signing_public_key: SigningPublicKeyB64,
    pub port: u16,
    pub port_explicit: bool,  // True if port is stored in device.json (manual 'p' override or auto-detected non-default, e.g. Termux's 8022)
}
```

### Conf

The root configuration loaded from the repository:

```rust
pub struct Conf {
    pub devices: Vec<Device>,
    pub settings: Settings,
}
```

## Storage Constants

- `CONFIG_DIR`: `".regroup-config"`
- `GIT_DIR`: `"git"` — source-of-truth repository: `$HOME/.regroup-config/git/`
- `TMP_DIR`: `"tmp"` — temporary overlay: `$HOME/.regroup-config/tmp/` (never synced)
- `settings.json`: local-only, at `$HOME/.regroup-config/settings.json` (outside `git/`, never synced)

## Loading Process

`load_config()` performs the following:

1. Ensures the repository exists (creates it if not)
2. Scans `devices/` **through the proxy**: merges `git/devices/` with `tmp/devices/`, where `git/` wins on overlap and overlapping `tmp/` files are purged
3. Does **not** add the local device implicitly: the localhost joins the
   shared configuration only through an explicit add — key `a` on the
   localhost row in the TUI, or the `regroup receive-add-local` remote
   call (both go through `cli::add_local_device_to_config`, which uses
   `create_device_config` and commits the device file, so the file is the
   repository's initial commit on first add)
4. Records the current user in the local device's own `users/` (in `git/`)
   when the local device is in the shared configuration;
   a temporary user of another device is recorded under `tmp/` instead
5. Loads local settings from `~/.regroup-config/settings.json` (outside the repo; defaults if absent)
6. Purges `tmp/` entries that are now present in `git/` (lazy purge) (in `git/`)

## Validation

The `validation` module enforces the following rules:

- Device names must not be empty
- SSH public keys must not be empty
- IPs must not be localhost (127.0.0.1, ::1, localhost)
- Ports must be valid (1-65535)

## Connection Rules

### Naming

Connection files use a directional naming scheme: `<local_user>-><remote_user>@<remote_device>.json`

The arrow indicates the direction of the connection from the perspective of the local device.

### Ownership

- A user may only modify connections where their name appears as the local member (before the arrow)
- This is enforced programmatically by `config::connection::{save,delete}_connection`
- Not just a convention — the functions check and reject invalid modifications

## Example Usage

```rust
use regroup::config::{load_config, Device};

let conf = load_config();
for device in &conf.devices {
    println!("Device: {} ({})", device.name, device.ssh_public_key);
}
```

## Tests

Each behavior rule in the storage/git layer has a corresponding unit test in the same file under `#[cfg(test)]`.

Run tests with:
```bash
cargo test
```
