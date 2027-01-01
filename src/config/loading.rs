//! Configuration loading module
//!
//! This module handles the main configuration loading logic.

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::device::{load_device_file, save_device_file};
use super::settings::{load_global_settings, save_default_global_settings};
use super::users::ensure_local_user_file;
use super::{
    CONFIG_DIR, Conf, DeviceName, DEVICES_DIR, GLOBAL_CONFIG_FILE, GlobalSettings,
    Device, device_dir, device_file_path,
};
use crate::discovery::local::{local_user, resolve_local_name};
use crate::git::{check_repo, git_init};
use crate::ssh::keys::SigningPublicKeyB64;
use crate::ssh::public_key::get_ssh_server_public_key;

/// Track warnings that have already been displayed to avoid duplicates
static WARNING_TRACKER: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Terminate with an error message
fn die(msg: &str) -> ! {
    // Restore the terminal first: process::exit runs no destructors.
    crate::ui::restore();
    eprintln!("ERROR: {}", msg);
    std::process::exit(2);
}

/// Print a warning message only once per execution
fn warn(msg: &str) {
    let tracker = WARNING_TRACKER.get_or_init(|| Mutex::new(HashSet::new()));
    let mut tracker = tracker
        .lock()
        .expect("WARNING_TRACKER mutex should not be poisoned");
    if tracker.insert(msg.to_string()) {
        crate::ui::log(&format!("WARNING: {}", msg));
    }
}

// ============================================================
// Local device file creation (explicit add only)
// ============================================================

/// Create this device's own device file with self-detected information,
/// under the directory `devices/<name>/`. Never called implicitly at load
/// time: the local device joins the shared configuration only through an
/// explicit add — the TUI localhost row (key 'a') or the `regroup
/// receive-add-local` remote call, both going through
/// `cli::add_local_device_to_config`, which resolves `name` by SSH key (the
/// local device may have renamed itself, key 'n' on the localhost row) and
/// falls back to the hostname.
pub fn create_device_config(config_dir: &Path, name: &str) -> Result<Device, String> {
    // Validate the name
    let name_lower = name.to_lowercase();
    if name_lower == "localhost" || name_lower == "127.0.0.1" || name_lower == "local" {
        return Err(format!(
            "Name '{}' is not valid for device discovery. Please ensure the system has a proper hostname.",
            name
        ));
    }
    if !super::valid_device_name(name) {
        return Err(format!("Name '{name}' is not a valid device name"));
    }

    let ssh_public_key = get_ssh_server_public_key().ok_or_else(|| {
        "Could not detect SSH public key. Ensure SSH server is running on this device.".to_string()
    })?;

    // Pin our own signing key in the device file: the devices that accept
    // this device verify our beacons against it.
    let signing_public_key = match crate::signing::initialize_signing_keys() {
        Ok((_signing_key, verifying_key)) => {
            use base64::Engine;
            SigningPublicKeyB64::from(
                base64::engine::general_purpose::STANDARD.encode(verifying_key.to_bytes()),
            )
        }
        Err(e) => return Err(format!("cannot initialize signing keys: {}", e)),
    };

    // Detect the port our own sshd listens on instead of assuming 22
    // (Termux sshd listens on 8022 by default). A non-default port is
    // stored in the device file (port_explicit), so it syncs to peers and
    // lands in their ~/.ssh/config `Port` lines; the TUI 'p' editor on the
    // localhost row remains the manual override.
    let port = crate::ssh::port::detect_local_sshd_port();

    let device = Device {
        name: DeviceName::new(name.to_string())
            .ok_or_else(|| format!("name '{}' is empty or whitespace", name))?,
        ssh_public_key,
        signing_public_key,
        port,
        port_explicit: port != 22,
        default_user: None,
    };

    // Validate the device configuration
    super::validation::validate_device(&device)?;

    // Save to the device's own directory
    let dir = device_dir(config_dir, name);
    if let Err(e) = super::ensure_dir(&dir) {
        return Err(format!("cannot create device directory: {}", e));
    }

    let device_path = device_file_path(config_dir, name);
    if let Err(e) = save_device_file(&device_path, &device) {
        return Err(format!("cannot save device config: {}", e));
    }

    // On the first explicit add, the device file is the repository's
    // initial commit, so the local branch exists before any sync with
    // another device (a removal on a commit-less repository cannot be
    // committed).
    if let Err(e) = crate::git::sync::git_add_and_commit_file(
        config_dir,
        &device_path,
        &format!("Add device {name}"),
    ) {
        warn(&format!("could not commit device config: {}", e));
    }

    Ok(device)
}

/// Load every readable device through the proxy rooted at `root`.
///
/// Unlike [`load_config`], this does not read the process `HOME` or
/// initialize repositories and settings: callers that already have an
/// explicit configuration root can use it in isolation.
pub fn load_devices_at(root: &Path) -> Vec<Device> {
    let mut devices = Vec::new();
    for name in super::proxy::merged_device_names(root) {
        if let Some(device_path) = super::proxy::device_file(root, &name) {
            match load_device_file(&device_path) {
                Ok(device) => devices.push(device),
                Err(e) => warn(&format!("skipping {}: {}", device_path.display(), e)),
            }
        }
    }
    devices.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));
    devices
}

// ============================================================
// Main configuration loading
// ============================================================

/// Load the complete configuration
///
/// Configuration structure:
/// ~/.regroup-config/              - Root config directory (NOT a git repo)
///   ├── settings.json             - Local-only settings (udp_port, wait_secs),
///   │                               never synced
///   ├── git/                      - Git repository: source of truth, synced
///   │   └── devices/<name>/       - One directory per device, written
///   │       ├── device.json       -   only by that device (see below)
///   │       ├── users/            -   known users of the device
///   │       └── connections/      -   connections to/from the device
///   └── tmp/                      - Temporary overlay (mode 0700), never
///                                   committed or synced: placeholder
///                                   device.json files and temporary users
///
/// All reads go through the configuration proxy: the effective view is
/// `git/ ∪ (tmp/ − git/)`, `git/` wins on overlap and stale `tmp/` copies
/// are purged (lazily on read, eagerly after each sync). Each device only
/// ever writes inside its own directory in `git/`; other devices discover
/// its files through git sync.
pub fn load_config() -> Conf {
    // Root config directory
    let home = match env::var("HOME") {
        Ok(h) if !h.is_empty() => h,
        _ => die("HOME variable not set"),
    };
    let root_config_dir = PathBuf::from(&home).join(CONFIG_DIR);

    // Git config directory (this IS the git repo)
    let config_dir = root_config_dir.join(super::GIT_DIR);

    // Ensure root config directory exists
    if let Err(e) = super::ensure_dir(&root_config_dir) {
        die(&format!(
            "cannot initialize config directory {}: {}",
            root_config_dir.display(),
            e
        ));
    }

    // Ensure git config directory exists and is a git repository
    if let Err(e) = super::ensure_dir(&config_dir) {
        die(&format!(
            "cannot initialize git config directory {}: {}",
            config_dir.display(),
            e
        ));
    }

    // Initialize git repository in the git/ subdirectory
    if let Err(e) = git_init(&config_dir) {
        die(&format!(
            "cannot initialize git repository in {}: {}",
            config_dir.display(),
            e
        ));
    }

    // Create the tmp/ overlay (mode 0700): temporary, never-synced data
    if let Err(e) = super::proxy::ensure_tmp_dir(&root_config_dir) {
        die(&format!(
            "cannot initialize tmp overlay in {}: {}",
            root_config_dir.join(super::TMP_DIR).display(),
            e
        ));
    }

    // Repository checks: exists, required settings configured, clean tree.
    // A failing check must not prevent reading the configuration, so it
    // only warns here.
    if let Err(e) = check_repo(&config_dir) {
        warn(&format!("git repository check: {}", e));
    }

    // Create default settings (outside the repo) if they don't exist
    if !root_config_dir.join(GLOBAL_CONFIG_FILE).exists()
        && let Err(e) = save_default_global_settings(&root_config_dir)
    {
        die(&format!("cannot create default settings: {}", e));
    }

    // Create devices directory in the git layer
    let devices_dir = config_dir.join(DEVICES_DIR);
    if let Err(e) = super::ensure_dir(&devices_dir) {
        die(&format!("cannot create devices directory: {}", e));
    }

    // Load global settings (local-only, outside the repo)
    let GlobalSettings {
        udp_port,
        wait_secs,
    } = load_global_settings(&root_config_dir);

    // Load all device configurations through the proxy: one effective
    // device.json per device, merging git/devices/ with tmp/devices/
    // (git/ wins on overlap, overlapping tmp/ files purged lazily).
    let devices = load_devices_at(&root_config_dir);

    // The local device is NOT implicitly added to the shared
    // configuration: it joins only when the user explicitly asks for it —
    // 'a' on the localhost row in the TUI, or the `regroup receive-add-local`
    // remote call (both go through cli::add_local_device_to_config).
    // A removal of the local device is therefore respected as-is.
    // The local device may have renamed itself (key 'n' on the localhost
    // row), so its directory is resolved by SSH key, never assumed to be
    // the hostname.
    let local_name = resolve_local_name(&devices);

    // Record the current user on the local device when it is in the
    // shared configuration: `devices/<self>/users/<user>.json` is written
    // once and committed, so other devices learn who this device's users
    // are through git.
    if devices.iter().any(|d| d.name.as_str() == local_name) {
        let current_user = local_user();
        if !current_user.is_empty() && current_user != "unknown" {
            match ensure_local_user_file(&config_dir, &local_name, &current_user) {
                Ok(true) => {
                    let user_path = super::users::user_file_path(
                        &config_dir,
                        &local_name,
                        &current_user,
                    );
                    if let Err(e) = crate::git::sync::git_add_and_commit_file(
                        &config_dir,
                        &user_path,
                        &format!("Add user {current_user} on {local_name}"),
                    ) {
                        warn(&format!("could not commit user file: {}", e));
                    }
                }
                Ok(false) => {}
                Err(e) => warn(&format!(
                    "could not record user {current_user} on {local_name}: {}",
                    e
                )),
            }
        }
    }

    if devices.is_empty() {
        warn(&format!(
            "no devices in the shared configuration ({}) — the local device is not added implicitly; add it with 'a' on the localhost row (TUI)",
            config_dir.display()
        ));
    }

    Conf {
        udp_port,
        wait_secs,
        devices,
    }
}


