//! Configuration module for regroup
//!
//! This module handles all configuration-related functionality.
//!
//! IMPORTANT: Configuration files are a backup/persistence mechanism, NOT the primary
//! source of truth. The actual source of truth is live device discovery via UDP beacons.
//! Each device self-identifies with its public key, and devices are automatically added
//! to configuration when their beacon (containing name, public_key, ip) is received.
//! The configuration persists what was previously discovered so devices can be
//! reconnected even after restarts.

use std::fs;
use std::io;
use std::path::Path;

// ============================================================
// Data types
// ============================================================

pub mod name;
pub use name::{valid_device_name, DeviceName};

/// Represents a device in the network
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Device {
    pub name: DeviceName,
    /// Unique identifier of the device: its SSH *server* host public key.
    /// Typed to prevent confusion with fingerprints or signing keys.
    pub ssh_public_key: crate::ssh::keys::SshPublicKey,
    /// Ed25519 signing public key (base64) this device used in its beacon
    /// when it was accepted: future beacons must be signed with this same
    /// key (spoofing detection, reinstall confirmation). Written by regroup
    /// when the device file is created or the key is re-trusted.
    pub signing_public_key: crate::ssh::keys::SigningPublicKeyB64,
    pub port: u16,
    /// True when `port` is stored in device.json (hence synced and written as
    /// a `Port` line in peers' ~/.ssh/config): set manually via the TUI 'p'
    /// editor, or auto-detected as non-default (e.g. 8022 on Termux) when the
    /// local device file is created. False means the ssh default 22 and no
    /// `Port` line.
    pub port_explicit: bool,
    /// The device's default user (its main/preferred user), declared by the
    /// device itself in its own `device.json` and synced to every peer like
    /// the rest of the file. `None` when the device has not declared one —
    /// a device with exactly one known user has that user as its default
    /// implicitly (computed at display time, not stored).
    pub default_user: Option<String>,
}

/// Global discovery settings (udp_port, wait_secs)
#[derive(Clone, Debug)]
pub struct GlobalSettings {
    pub udp_port: u16,
    pub wait_secs: u64,
}

/// Global configuration containing all settings and devices
#[derive(Clone, Debug)]
pub struct Conf {
    pub udp_port: u16,
    pub wait_secs: u64,
    pub devices: Vec<Device>,
}

// ============================================================
// Configuration constants
// ============================================================

pub const CONFIG_DIR: &str = ".regroup-config";
pub const GIT_DIR: &str = "git";
/// Temporary overlay: `$HOME/.regroup-config/tmp/` — a plain directory and a
/// sibling of `git/`, never inside the repository, so it can never be
/// committed, pushed or pulled. Holds not-yet-authoritative data. See
/// `proxy`.
pub const TMP_DIR: &str = "tmp";
/// Root of the per-device layout: each device owns one directory
/// `devices/<name>/` and is the only writer inside it (except its device
/// file, see below).
pub const DEVICES_DIR: &str = "devices";
/// Per-device snapshot of the latest known state (inside a device dir).
pub const DEVICE_FILE: &str = "device.json";
/// Known users of a device: one file per user (inside a device dir).
pub const USERS_DIR: &str = "users";
/// Local-only settings file: `$HOME/.regroup-config/settings.json` — outside
/// the git repository, never synced.
pub const GLOBAL_CONFIG_FILE: &str = "settings.json";

// ============================================================
// Filesystem permissions
// ============================================================

/// Tighten a configuration file to owner read/write on Unix.
pub(crate) fn set_file_permissions(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Write a configuration file and restrict it to owner read/write on Unix.
/// Applying the mode after every write also tightens existing files.
pub(crate) fn write_private_file(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    fs::write(path, contents)?;
    set_file_permissions(path)
}

#[cfg(unix)]
fn ensure_dir_unix(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if path.as_os_str().is_empty() {
        return Ok(());
    }
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // As with create_dir_all, recreate a missing parent and retry
            // once. Each parent is chmodded before the next creation step,
            // so even a restrictive umask cannot leave it inaccessible.
            let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            else {
                return Err(e);
            };
            ensure_dir_unix(parent)?;
            match fs::create_dir(path) {
                Ok(()) => {}
                Err(retry) if retry.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
                Err(retry) => return Err(retry),
            }
        }
        Err(e) => return Err(e),
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// Create a configuration directory and any missing parents with mode 0700
/// on Unix. The explicit chmod also tightens an existing target directory.
pub(crate) fn ensure_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        ensure_dir_unix(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
    }
}

// ============================================================
// Storage layout helpers
// ============================================================

/// Root configuration directory: `<home>/.regroup-config/`.
pub fn root_config_dir(home: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(home).join(CONFIG_DIR)
}

/// The git layer: `<root>/git/` — the repository, source of truth.
pub fn git_layer(root: &std::path::Path) -> std::path::PathBuf {
    root.join(GIT_DIR)
}

/// The tmp layer: `<root>/tmp/` — the temporary overlay, never synced.
pub fn tmp_layer(root: &std::path::Path) -> std::path::PathBuf {
    root.join(TMP_DIR)
}

/// Directory of a device's own data in the git layer: `<git>/devices/<name>/`.
pub fn device_dir(config_dir: &std::path::Path, device: &(impl AsRef<str> + ?Sized)) -> std::path::PathBuf {
    config_dir.join(DEVICES_DIR).join(device.as_ref())
}

/// Path of a device's snapshot file in the git layer:
/// `<git>/devices/<name>/device.json`.
pub fn device_file_path(config_dir: &std::path::Path, device: &(impl AsRef<str> + ?Sized)) -> std::path::PathBuf {
    device_dir(config_dir, device).join(DEVICE_FILE)
}

// ============================================================
// Submodules
// ============================================================

pub mod connection;
pub mod device;
pub mod json_helpers;
pub mod loading;
pub mod proxy;
pub mod settings;
pub mod users;
pub mod validation;

// Re-export commonly used items
pub use loading::load_config;
