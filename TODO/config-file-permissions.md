Sensitive config files under `~/.regroup-config/` are written without restrictive permissions. Signing keys and `~/.ssh` files already get `0600`/`0700` (src/signing.rs:98, src/ssh/public_key.rs:415, src/cli/key_management.rs), but not the rest:

- `save_device_file` in src/config/device.rs:142 (`fs::write` with no `set_permissions`)
- `settings.json` write in src/config/settings.rs:67
- The `~/.regroup-config/git/` directory and the device files inside it (src/config/loading.rs, src/config/proxy.rs)

Apply `fs::set_permissions(path, fs::Permissions::from_mode(0o600))` after every write of a device/settings file and `0o700` on directories, following the existing pattern in src/signing.rs:98. Add a test that checks the mode after saving.

AGENTS.md §3–§4.
