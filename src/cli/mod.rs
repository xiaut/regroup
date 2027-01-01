//! CLI module for regroup
//!
//! This module handles command-line interface functionality.

use std::env;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{root_config_dir, CONFIG_DIR, GIT_DIR, DEVICES_DIR, DEVICE_FILE, Device, load_config, TMP_DIR};
use crate::discovery::beacon::BeaconDevice;
use crate::discovery::{host_name, local_user, resolve_local_name};
use crate::git::{self, sync::git_add_and_commit_file};
use crate::ssh::config::{remove_block, update_block};
use crate::ssh::public_key::{self};

pub mod key_management;
pub mod receive_install_key;
pub mod receive_remove_key;

// ============================================================
// Error handling
// ============================================================

/// Terminate with an error message
pub fn die(msg: &str) -> ! {
    // Restore the terminal first: process::exit runs no destructors.
    crate::ui::restore();
    eprintln!("ERROR: {}", msg);
    std::process::exit(2);
}

/// Print a warning message
pub fn warn(msg: &str) {
    crate::ui::log(&format!("WARNING: {}", msg));
}

// ============================================================
// User interaction
// ============================================================

// ============================================================
// Selftest
// ============================================================

/// Run the built-in selftest: checks that only make sense against the real
/// environment (external tools, ssh-keygen fingerprint agreement).
/// Pure logic (config parsing, beacon signing) is covered by `cargo test`.
pub fn run_selftest() -> ! {
    let mut ok = true;

    // 1. external tools
    let mut tools_ok = true;
    for tool in ["ssh-keyscan", "ssh-keygen"] {
        if Command::new(tool).output().is_err() {
            tools_ok = false;
        }
    }
    // Check for git
    if Command::new("git").output().is_err() {
        tools_ok = false;
    }

    println!(
        "ssh-keyscan/ssh-keygen/git present — {}",
        if tools_ok { "OK" } else { "FAIL" }
    );
    ok &= tools_ok;

    // 2. host key fingerprint verification helper
    // Generate a throwaway key, then check that the fingerprint computed by
    // compute_fingerprint_from_public_key matches ssh-keygen -lf's output.
    // (Config parsing and beacon signing are covered by `cargo test`.)
    {
        println!("Generating test SSH key for fingerprint verification...");
        let key_path = PathBuf::from("/tmp/regroup-selftest-key");
        let pub_path = PathBuf::from("/tmp/regroup-selftest-key.pub");
        let _ = fs::remove_file(&key_path);
        let _ = fs::remove_file(&pub_path);

        let generated = Command::new("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-q", "-f"])
            .arg(key_path.to_string_lossy().as_ref())
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

        let fingerprint_ok = if !generated {
            false
        } else if let Ok(pub_content) = fs::read_to_string(&pub_path) {
            // Announced-style key: "key_type key_base64" without comment
            let announced = pub_content
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ");
            let computed = crate::ssh::public_key::compute_fingerprint_from_public_key(&announced);
            let reference = Command::new("ssh-keygen")
                .arg("-lf")
                .arg(pub_path.to_string_lossy().as_ref())
                .output()
                .ok()
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .split_whitespace()
                        .find(|f| f.starts_with("SHA256:"))
                        .map(|f| f.to_string())
                });
            match (computed, reference) {
                (Some(c), Some(r)) => c.0 == r,
                _ => false,
            }
        } else {
            false
        };
        println!(
            "host key fingerprint — {}",
            if fingerprint_ok { "OK" } else { "FAIL" }
        );
        ok &= fingerprint_ok;

        let _ = fs::remove_file(&key_path);
        let _ = fs::remove_file(&pub_path);
    }

    println!("selftest: {}", if ok { "OK" } else { "FAIL" });
    std::process::exit(if ok { 0 } else { 1 });
}

// ============================================================
// Usage
// ============================================================

/// The full help text, shared by `regroup -h` and the interactive help
/// panel (key '?' in the full-screen ui, 'h' in plain mode).
pub fn usage_text() -> &'static str {
"Up / Right / Down - from the overview, focus a pane: Devices (Up/Right, one list:\n                    localhost, added, detected rows) or Logs (Down)\n  Up/Down         - in the focused Devices/Users pane: select a row\n  Right/Enter     - in the Devices pane with the local or an added device\n                    selected, open its Users panel (device+user actions\n                    need a selected user); not offered when the device\n                    has no users — the Users panel is not reachable then\n  Left / Esc      - back (Users -> Devices -> overview)\n  Down/Enter      - in the focused Logs pane: fullscreen logs (Esc leaves)\n  a / n           - (detected row selected) add / ignore the device\n                    (ignored beacons are skipped for this run). Adding chains:\n                    the add-user prompt opens, then the 'install key?'\n                    question (one SSH call on the device), then a sync\n  a / r           - (localhost row) add / remove the local device to/from\n                    the shared configuration (recoverable, unlike delete)\n  n               - (localhost row, when added) rename this device — the\n                    SHARED name changes: devices/<name>/ is moved and\n                    committed in the git layer (peers follow on the next\n                    sync, beacons announce it); only the ~/.ssh/config Host\n                    alias and the tmp/ overlay stay local to this machine —\n                    only the local device may be renamed\n  d               - (added row selected) delete the selected device\n  a               - (added row selected) add a user for the device (device-\n                    specific: no user needs to be selected). The user is\n                    temporary (tmp/) until confirmed — by a git sync, or by\n                    a successful key install. After the name is entered,\n                    regroup asks 'install key?': y installs a key on the\n                    device over SSH, n skips the key — either way the\n                    device is then synced\n  d               - (Users) set the selected user as the device's default user\n  i / r           - (Users, added device) install / remove an SSH key to\n                    user@device — works on a temporary user too, and a\n                    successful install confirms it (the outgoing connection\n                    is recorded as a connection file in your connections/)\n  r               - (localhost Users, 'external' row) revoke an incoming key:\n                    remove it from your authorized_keys and delete the\n                    connection file, locally (the '── external ──' group lists\n                    the incoming connections targeting the current user)\n  x               - (Users, added device) remove the selected user (tmp/ entry,\n                    or declared user file — committed so it propagates)\n  s               - sync git (pull then push), scoped where you press it:\n                    main menu: every device, every user; on a selected\n                    device row: every user of that device; on a selected\n                    user of an added device: every device, but that user\n                    on the selected device (a password may be asked for\n                    each user@device) — not offered on the local device\n  w               - (main menu) wipe the whole configuration and quit (y confirms, n cancels)\n  c               - (main menu) install the 'regroup-cd' shell function (y confirms, n cancels)\n  Enter/y         - confirm (delete, wipe, rename); in plain mode, add the device\n                    at the front of the queue\n  n               - cancel a confirmation\n  PgUp/PgDn       - scroll the activity log\n  ?               - show this help panel (Esc closes it)\n  q               - quit (from the main menu)\n\nConfiguration layout (~/.regroup-config/):\n  settings.json                     (local only: udp_port, wait_secs — never synced)\n  git/                              (source of truth, synced with peers)\n    devices/\n      <hostname>/                   (one directory per device)\n        device.json                 (latest known state: name, ssh_public_key, port)\n        users/<user>.json           (known users of the device, written by the device itself)\n        connections/<conn>.json     (connections of the device, owner-scoped)\n  tmp/                              (temporary overlay — never committed or synced)\n\nExit codes:\n  0  normal exit\n  1  selftest failure\n  2  configuration or environment error"}

/// Print usage information
pub fn usage() {
    println!("{}", usage_text());
}

// ============================================================
// Setup CD command
// ============================================================

/// The shell config file the 'regroup-cd' function is installed into:
/// ~/.zshrc for zsh, ~/.bashrc otherwise.
pub fn shell_rc_file(home: &str) -> PathBuf {
    // Detect shell from SHELL environment variable
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
    if shell.contains("zsh") {
        PathBuf::from(home).join(".zshrc")
    } else {
        PathBuf::from(home).join(".bashrc")
    }
}

/// Install (or refresh) the regroup-cd shell function in the user's shell
/// config. An existing definition is replaced. Returns the shell config
/// file that was written.
pub fn setup_cd(home: &str) -> Result<PathBuf, String> {
    let config_dir = PathBuf::from(home).join(CONFIG_DIR);
    let function_def = format!("regroup-cd() {{ cd {}; }}", config_dir.to_string_lossy());

    let config_file = shell_rc_file(home);

    // Read current content
    let current_content = fs::read_to_string(&config_file).unwrap_or_default();

    // Prepare new content - remove any existing definition
    let new_content: String = current_content
        .lines()
        .filter(|line| !line.trim().starts_with("regroup-cd()"))
        .collect::<Vec<_>>()
        .join("\n");

    // Find the line with "case $- in" (non-interactive shell check)
    // We want to insert BEFORE this block so the function is available even when
    // the shell returns early for non-interactive sessions
    let case_line_index = new_content
        .lines()
        .position(|line| line.contains("case $- in"));

    // Add the function definition before the case block, or at the end
    let final_content = if let Some(idx) = case_line_index {
        let mut lines: Vec<&str> = new_content.lines().collect();
        // Insert before the case block, but after any leading comments/blank lines
        // Actually, just insert right before the case line
        lines.insert(idx, &function_def);
        lines.join("\n")
    } else if !new_content.is_empty() && !new_content.ends_with('\n') {
        format!("{}\n\n{}", new_content, function_def)
    } else if new_content.is_empty() {
        function_def
    } else {
        format!("{}{}", new_content, function_def)
    };

    // Write to config file
    fs::write(&config_file, final_content)
        .map(|_| config_file.clone())
        .map_err(|e| {
            format!(
                "cannot write to ~/{}: {}",
                config_file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                e
            )
        })
}

// ============================================================
// Device management
// ============================================================

/// Check whether ~/.ssh/config content contains a "Host <name>" block.
/// Mirrors the block detection used by update_block, so that a name which
/// would overwrite an existing block is considered taken.
fn ssh_config_has_host(ssh_content: &str, name: &str) -> bool {
    for line in ssh_content.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if !words.is_empty() && words[0] == "Host" && words[1..].contains(&name) {
            return true;
        }
    }
    false
}

/// Path of the config git repository for the given home:
/// `<home>/.regroup-config/git/`.
fn config_dir_of(home: &str) -> PathBuf {
    root_config_dir(home).join(GIT_DIR)
}

/// The local device's name in the shared configuration under `home`,
/// resolved by SSH public key (the unique device identifier) so a local
/// device that renamed itself (key 'n' on the localhost row) is still
/// found under its new name; falls back to the hostname when the local
/// device is not in the configuration. Devices are loaded from `home`
/// through the proxy, not from the process HOME.
fn local_name_of(home: &str) -> String {
    let root = root_config_dir(home);
    let devices: Vec<Device> = crate::config::proxy::merged_device_names(&root)
        .iter()
        .filter_map(|name| crate::config::proxy::device_file(&root, name))
        .filter_map(|path| crate::config::device::load_device_file(&path).ok())
        .collect();
    resolve_local_name(&devices)
}

/// Check whether a device name is already used by another device.
///
/// A name is taken when it is already used by:
/// - a device in the regroup config (loaded from `devices/<name>/`),
/// - an existing `devices/<name>/device.json` file (even one that failed
///   to load), or
/// - an existing "Host <name>" block in ~/.ssh/config, whether regroup-managed
///   or configured by the user for an unrelated host.
pub fn device_name_taken(name: &str, home: &str, ssh_config: &Path) -> bool {
    let ssh_content = fs::read_to_string(ssh_config).unwrap_or_default();
    let root = root_config_dir(home);
    name_taken(
        name,
        &ssh_content,
        &root,
        &crate::config::loading::load_devices_at(&root),
    )
}

/// Get detailed information about where a device name is already taken.
///
/// Returns a vector of conflicts, each indicating where the name is used:
/// - RegroupDevice: the name is used by a device in regroup config
/// - DeviceFileOnDisk: a device file exists on disk for this name
/// - SshConfigBlock: the name is in an SSH config Host block
pub fn find_name_conflicts(name: &str, home: &str, ssh_config: &Path) -> Vec<NameConflict> {
    let ssh_content = fs::read_to_string(ssh_config).unwrap_or_default();
    let root = root_config_dir(home);
    find_name_conflict(
        name,
        &ssh_content,
        &root,
        &crate::config::loading::load_devices_at(&root),
    )
}

/// Information about where a device name is already taken
#[derive(Debug, Clone)]
pub enum NameConflict {
    /// The name is used by a device in the regroup configuration
    RegroupDevice { device_name: String },
    /// The name has a device file on disk (even if it failed to load)
    DeviceFileOnDisk,
    /// The name is in an existing SSH config Host block
    SshConfigBlock,
}

/// Check where a device name is already taken
fn find_name_conflict(
    name: &str,
    ssh_content: &str,
    root: &Path,
    known_devices: &[Device],
) -> Vec<NameConflict> {
    let mut conflicts = Vec::new();

    // Check if name is used by a known device in regroup config
    if let Some(device) = known_devices.iter().find(|d| d.name.as_str() == name) {
        conflicts.push(NameConflict::RegroupDevice {
            device_name: device.name.as_str().to_string(),
        });
    }

    // Check if a device file exists on disk, in either proxy layer (a
    // tmp/ placeholder counts too)
    if crate::config::proxy::device_file(root, name).is_some() {
        conflicts.push(NameConflict::DeviceFileOnDisk);
    }

    // Check if name is in SSH config
    if ssh_config_has_host(ssh_content, name) {
        conflicts.push(NameConflict::SshConfigBlock);
    }

    conflicts
}

fn name_taken(
    name: &str,
    ssh_content: &str,
    root: &Path,
    known_devices: &[Device],
) -> bool {
    !find_name_conflict(name, ssh_content, root, known_devices).is_empty()
}

/// Suggest the first free name for a device: `desired` if free, otherwise
/// "name-2", "name-3", ... Used as the default answer when asking the user
/// to pick a new name for a device whose name is already taken.
pub fn unique_device_name(desired: &str, home: &str, ssh_config: &Path) -> String {
    let ssh_content = fs::read_to_string(ssh_config).unwrap_or_default();
    let root = root_config_dir(home);
    let known_devices = crate::config::loading::load_devices_at(&root);
    if !name_taken(desired, &ssh_content, &root, &known_devices) {
        return desired.to_string();
    }
    let mut n = 2;
    while n < 1000
        && name_taken(
            &format!("{}-{}", desired, n),
            &ssh_content,
            &root,
            &known_devices,
        )
    {
        n += 1;
    }
    format!("{}-{}", desired, n)
}

/// Add an accepted device to the configuration by adding its git remote
/// and pulling its authoritative device.json, then updating ~/.ssh/config
/// and known_hosts.
///
/// NEW FLOW (no cross-writing):
/// - Add git remote for the device
/// - Pull from the remote to get the device's self-written device.json
/// - Verify host key (security)
/// - Update SSH config
/// - The device file must be written by the device itself
///
/// This ensures write ownership isolation and eliminates race conditions
/// when two devices discover each other simultaneously.
///
/// The caller is responsible for the name: interactive mode asks the user to
/// pick a collision-free name first (see `device_name_taken`).
///
/// Returns the device from the pulled device.json (or from beacon data as fallback),
/// or None if the device could not be added.
pub fn add_device_to_config(
    home: &str,
    ssh_config: &Path,
    device: &BeaconDevice,
    name: &str,
    new_count: &mut usize,
) -> Option<Device> {
    let root = root_config_dir(home);

    // Defense in depth: `name` becomes devices/<name>/ on disk and a Host
    // pattern in ~/.ssh/config below. Beacon names are already checked in
    // verify_beacon; re-check here so no caller can use a path-hostile name
    // as a directory or file name.
    if !crate::config::valid_device_name(name) {
        warn(&format!(
            "refusing to add a device under the invalid name '{name}'"
        ));
        return None;
    }

    // The beacon carries no user (users are configuration, not discovery):
    // nothing is known about the users of this device yet. The git remote
    // and the first pull therefore happen later, once a user is known —
    // either a temporary one added from the Users panel, or a confirmed one
    // pulled by a sync (see sync_git_remotes).

    // SECURITY: verify host key BEFORE adding anything
    let host_key_ok = match public_key::compute_fingerprint_from_public_key(device.ssh_public_key.as_str()) {
        Some(expected) => {
            match public_key::verify_and_add_to_known_hosts(&device.ip, device.port, &expected) {
                public_key::HostKeyVerification::Success => {
                    crate::ui::log(&format!("  - Added {} to ~/.ssh/known_hosts (host key verified)", name));
                    true
                }
                public_key::HostKeyVerification::HostUnreachable => {
                    warn(&format!("{} unreachable at {} — host key not verified, ssh will ask on first connection", name, device.ip));
                    true
                }
                public_key::HostKeyVerification::WriteError => {
                    warn(&format!("could not write {} to ~/.ssh/known_hosts", name));
                    true
                }
                public_key::HostKeyVerification::FingerprintMismatch { expected, actual } => {
                    crate::ui::log(&format!(
                        "[!] SECURITY: {} announces key {} at {}\n    but the server there serves a DIFFERENT host key — possible spoofing or MITM.\n    expected fingerprint: {}\n    actual fingerprint:   {}\n    Device NOT added.",
                        name,
                        &device.ssh_public_key.as_str()[..16.min(device.ssh_public_key.as_str().len())],
                        device.ip,
                        expected,
                        actual
                    ));
                    false
                }
            }
        }
        None => {
            crate::ui::log(&format!("[!] SECURITY: {} announces a host key that is not a valid OpenSSH public key — device NOT added.", name));
            false
        }
    };

    if !host_key_ok {
        return None;
    }

    // Try to load an existing device.json through the proxy (from a previous
    // pull in git/, or a tmp/ placeholder from a previous run)
    if let Some(device_path) = crate::config::proxy::device_file(&root, name)
        && let Ok(existing_device) = crate::config::device::load_device_file(&device_path)
    {
        if existing_device.ssh_public_key == device.ssh_public_key {
            if update_ssh_config(home, ssh_config, name, &device.ip, &existing_device) {
                *new_count += 1;
                return Some(existing_device);
            }
        } else {
            warn(&format!("existing device.json for {} has different SSH key than beacon", name));
        }
    }

    // Fallback: use beacon data
    // Note: We couldn't pull the device's authoritative device.json, so we create
    // a placeholder from the beacon data. This will be replaced when the device
    // pushes its own device.json and we pull it.
    let placeholder_device = Device {
        name: crate::config::DeviceName::from_str(name)
            .expect("name must be non-empty as checked by device_name_taken"),
        ssh_public_key: device.ssh_public_key.clone(),
        signing_public_key: device.signing_public_key.clone(),
        port: device.port,
        port_explicit: true,
        default_user: None,
    };

    // Save the placeholder into the tmp/ overlay so the device persists
    // across restarts. It is never committed and never synced: it stays out
    // of git/ and is purged automatically once the device's authoritative
    // device.json arrives in git/ through a sync.
    if let Err(e) = crate::config::proxy::write_tmp_device_file(&root, name, &placeholder_device) {
        die(&format!(
            "cannot save the placeholder device config for {name} in {}: {e}",
            root.join(crate::config::TMP_DIR).display()
        ));
    }

    if update_ssh_config(home, ssh_config, name, &device.ip, &placeholder_device) {
        crate::ui::log(&format!(
            "  - Added {} with placeholder data — will update from device on next sync",
            name
        ));
        crate::ui::log(&format!(
            "  - No user known on {name} yet — the add-user prompt opens next in the interactive flow (one remote call, then a sync)",
        ));
        *new_count += 1;
        Some(placeholder_device)
    } else {
        None
    }
}

/// The credentials a device's `Host` block in ~/.ssh/config should carry,
/// derived from the local device's outgoing connections to it: the `User`
/// line is the target user of the first such connection (sorted, so the
/// result is deterministic; ssh uses the first `User` value it finds), and
/// one `IdentityFile` line per connection (ssh offers ALL IdentityFile
/// keys, so every user@device pair gets its dedicated key tried — this is
/// what keeps git sync over `user@device` from prompting for a password
/// once a key was installed).
///
/// Only connections of the CURRENT local user are considered: their private
/// keys live in this user's ~/.ssh, which is whose config file is written.
/// Incoming connections point at the peer's key path and are never local
/// credentials.
pub fn ssh_block_credentials(
    config_dir: &Path,
    local_device: &str,
    local_user: &str,
    device_name: &str,
) -> (Option<String>, Vec<String>) {
    let Ok(connections) =
        crate::config::connection::load_device_connections(config_dir, local_device)
    else {
        return (None, Vec::new());
    };
    let mut outgoing: Vec<&crate::config::connection::Connection> = connections
        .outgoing
        .iter()
        .filter(|c| c.to_device == device_name && c.from_user == local_user)
        .collect();
    outgoing.sort_by(|a, b| {
        a.to_user
            .cmp(&b.to_user)
            .then_with(|| a.private_key_path.cmp(&b.private_key_path))
    });
    let user = outgoing.first().map(|c| c.to_user.clone());
    let mut identity_files: Vec<String> = outgoing
        .iter()
        .map(|c| c.private_key_path.clone())
        .collect();
    identity_files.sort();
    identity_files.dedup();
    (user, identity_files)
}

/// Rewrite the `Host <name>` block in ~/.ssh/config for a device: the given
/// address/port plus the `User`/`IdentityFile` lines derived from the local
/// user's outgoing connections to the device (see [`ssh_block_credentials`]).
/// Returns false (with a warning) when the write fails.
pub fn update_device_ssh_block(
    home: &str,
    ssh_config: &Path,
    name: &str,
    ip: &str,
    device: &Device,
) -> bool {
    let config_dir = config_dir_of(home);
    // The local device's own connections live in devices/<local name>/ —
    // resolved by SSH key, since the local device may have renamed itself.
    let local_name = local_name_of(home);
    let (user, identity_files) =
        ssh_block_credentials(&config_dir, &local_name, &local_user(), name);
    match update_block(
        ssh_config,
        name,
        ip,
        device.port,
        device.port_explicit,
        user.as_deref(),
        &identity_files,
    ) {
        Ok(_) => {
            crate::ui::log(&format!("  - ~/.ssh/config: Host {} -> {} updated", name, ip));
            true
        }
        Err(e) => {
            warn(&format!("could not update SSH config for {}: {}", name, e));
            false
        }
    }
}

/// Helper to update SSH config and log success/failure
fn update_ssh_config(home: &str, ssh_config: &Path, name: &str, ip: &str, device: &Device) -> bool {
    if update_device_ssh_block(home, ssh_config, name, ip, device) {
        crate::ui::log(&format!("  - Added {} -> {} (~/.ssh/config updated)", name, ip));
        true
    } else {
        false
    }
}

/// Update a device's signing public key by pulling from the device
/// to get its latest authoritative device.json.
///
/// Used when the user accepts a new signing key (device reinstall).
/// Instead of directly writing the device file, we pull from the device's
/// remote to get its latest self-written device.json which should contain
/// the new signing key.
///
/// If pull fails (device unreachable), we fall back to writing the signing
/// key locally - this is the ONLY case where we write another device's file.
pub fn trust_new_signing_key(home: &str, device: &BeaconDevice) {
    let conf = load_config();
    let existing_device = conf
        .devices
        .iter()
        .find(|m| m.ssh_public_key == device.ssh_public_key)
        .cloned();
    let existing_device = match existing_device {
        Some(m) => m,
        None => {
            warn(&format!("cannot update signing key: device with SSH key {} not found", device.ssh_public_key.as_str()));
            return;
        }
    };

    let root = root_config_dir(home);
    let config_dir = config_dir_of(home);

    // Try to pull from the device's remote first
    match git::sync::git_pull_remote(&config_dir, existing_device.name.as_str()) {
        Ok(_) => {
            if let Some(device_path) = crate::config::proxy::device_file(&root, existing_device.name.as_str()) {
                match crate::config::device::load_device_file(&device_path) {
                    Ok(updated_device) => {
                        if updated_device.signing_public_key == device.signing_public_key {
                            crate::ui::log(&format!("  - Updated signing key for {} (pulled from device)", existing_device.name));
                            return;
                        }
                    }
                    Err(e) => {
                        warn(&format!("could not load device config for {}: {}", existing_device.name, e));
                    }
                }
            }
            // Pull succeeded but device.json doesn't have the expected signing key yet
            warn(&format!("pulled device.json for {} does not have the expected signing key", existing_device.name));
        }
        Err(e) => {
            // Pull failed - device might not be reachable
            warn(&format!("could not pull from {} to update signing key: {}", device.name, e));
        }
    }

    // Fallback: We couldn't pull the updated device.json with the new signing key.
    // The signing key will be updated naturally when the device's own device.json
    // (with the new key) is pulled in a future sync. No local write needed.
    //
    // If this is a reinstall scenario, the user should ensure the device has
    // committed its new device.json with the updated signing key, then sync.
    warn(&format!(
        "Could not verify new signing key for {} — device.json may not have been updated yet. \
         The signing key will be updated when the device pushes its new config.",
        device.name
    ))
}

// ============================================================
// Git operations
// ============================================================

/// The scope of a git sync, set by where in the TUI the sync action was
/// triggered: the main menu syncs everything, a selected device row only
/// that device, a selected user pins that user on the selected device.
/// Syncing per user@device matters because each one may prompt for its own
/// password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncScope {
    /// Every known device, every known user of each device.
    All,
    /// One device, every known user of it.
    Device(String),
    /// Every known device and every user, except `device`, synced as `user`
    /// only.
    User { device: String, user: String },
}

impl SyncScope {
    /// Human-readable scope, shown in the sync log line.
    pub fn describe(&self) -> String {
        match self {
            SyncScope::All => "every device, every user".to_string(),
            SyncScope::Device(name) => format!("device {name}, every user of it"),
            SyncScope::User { device, user } => {
                format!("every device and user, except {device} as {user} only")
            }
        }
    }
}

/// Sync the git configuration repository, scoped (see [`SyncScope`]):
/// configure remotes for all known devices (except self), then pull from
/// and push to each in-scope user@device — every user of every device in
/// scope, each reached through its own URL so it can prompt for its own
/// password. The per-target pull/push results are always logged.
pub fn sync_git(home: &str, temp_users: &HashMap<String, String>, scope: &SyncScope) {
    // The root holds the git repository in git/ and the tmp/ overlay
    let root = root_config_dir(home);
    // The git repository lives in ~/.regroup-config/git (not the root directory)
    let config_dir = root.join(GIT_DIR);

    if !git::is_git_repo(&config_dir) {
        warn(&format!("{} is not a git repository", config_dir.display()));
        return;
    }

    crate::ui::log(&format!("Syncing git ({})...", scope.describe()));
    crate::ui::log(
        "Note: If any remote repository requires authentication, you may be prompted for credentials."
    );

    // Configure remotes for all known devices before syncing: pull/push can
    // only reach devices that already have a remote.
    let remote_errors = configure_remotes(&root, temp_users);
    for error in &remote_errors {
        warn(&format!("[sync] {}", error));
    }
    let remotes = git::remote::git_list_remotes(&config_dir);
    if remotes.is_empty() {
        crate::ui::log("  - sync: no git remotes configured");
    } else {
        crate::ui::log(&format!("  - sync: remotes: {}", remotes.join(", ")));
    }

    // The (device, user) pairs to sync, per the scope. Each pair is synced
    // through its own URL (git accepts a URL where a remote name is
    // expected), so every user@device is reached independently of the named
    // remotes — which stay configured for the primary user of each device.
    let devices = syncable_devices();
    let (pairs, target_errors) = sync_targets(&root, &devices, temp_users, scope);
    let targets: Vec<git::sync::SyncTarget> = pairs
        .iter()
        .map(|(device, user)| git::sync::SyncTarget {
            label: format!("{user}@{device}"),
            target: git::remote::remote_url(user, device),
        })
        .collect();
    if targets.is_empty() {
        crate::ui::log("  - sync: no user@device to sync with");
    }

    // Sync with the targets (pull then push)
    let outcomes = git::sync_with_targets(&config_dir, &targets);
    for error in target_errors.iter().chain(
        outcomes
            .iter()
            .flat_map(|o| [&o.pull, &o.push])
            .filter_map(|r| r.as_ref().err()),
    ) {
        warn(&format!("[sync] {}", error));
    }

    // Confirm temporary users over a successful sync: when pull and push to
    // user@device both succeeded but the user file is not in git/ yet, ask
    // the device to record itself — `receive-add-local` writes its device
    // file and its current user's file — then pull again to bring the user
    // file here. This is the password-only counterpart of the key-install
    // path (receive-install-key runs receive-add-local on the target too).
    for (outcome, (device, user)) in outcomes.iter().zip(pairs.iter()) {
        if !outcome.is_ok() || user_in_git(&root, device, user) {
            continue;
        }
        crate::ui::log(&format!(
            "  - {user}@{device}: sync succeeded but {user} is not confirmed yet — asking {device} to record itself (receive-add-local; may prompt for a password)..."
        ));
        match run_receive_add_local(&format!("{user}@{device}"), 22) {
            Ok(true) => {
                crate::ui::log(&format!(
                    "  - {device} recorded itself — pulling {user}'s user file..."
                ));
                if let Err(e) =
                    git::sync::git_pull_remote(&config_dir, &git::remote::remote_url(user, device))
                {
                    warn(&format!(
                        "[sync] could not pull the confirmed user file from {user}@{device}: {e}"
                    ));
                }
            }
            Ok(false) => warn(&format!(
                "[sync] receive-add-local on {device} failed — {user} stays temporary until the next successful sync"
            )),
            Err(e) => warn(&format!(
                "[sync] receive-add-local on {device} failed: {e} — {user} stays temporary until the next successful sync"
            )),
        }
    }

    // Eager purge: a successful sync (or the confirmation above) may have
    // brought the authoritative counterpart of tmp/ overlay files — drop
    // the now-stale tmp/ copies. Each purged file is logged by the proxy
    // itself (per-file `tmp/ overlay:` lines).
    crate::config::proxy::purge_tmp_overlaps(&root);

    // A pull may have brought device files for devices we did not know yet:
    // configure their remotes so the next sync reaches them too.
    let remote_errors = configure_remotes(&root, temp_users);
    for error in &remote_errors {
        warn(&format!("[sync] {}", error));
    }

    crate::ui::log("Git sync complete.");
}

/// Is the user's file already in the git layer (confirmed), as opposed to
/// only in the tmp/ overlay (temporary)?
fn user_in_git(root: &Path, device: &str, user: &str) -> bool {
    let rel = format!(
        "{}/{}/{}/{}.json",
        DEVICES_DIR,
        device,
        crate::config::USERS_DIR,
        crate::config::users::sanitize_user(user)
    );
    crate::config::proxy::in_git(root, &rel)
}

/// Run `regroup receive-add-local` on a remote device over SSH, through the
/// logged runner (during a temporary CLI pass the password prompt works
/// live). `ssh_target` is `user@host` — the beacon-advertised IP or the
/// device-name alias from ~/.ssh/config. Returns Ok(true) when the remote
/// call exited successfully.
pub fn run_receive_add_local(ssh_target: &str, port: u16) -> io::Result<bool> {
    // Options must come BEFORE the destination: everything after
    // `user@host` is sent to the remote as the command.
    let mut ssh_cmd = Command::new("ssh");
    if port != 22 {
        ssh_cmd.arg("-p").arg(port.to_string());
    }
    ssh_cmd.arg(ssh_target).arg("regroup").arg("receive-add-local");
    let output = crate::ui::run_logged(ssh_cmd)?;
    Ok(output.status.success())
}

/// The (device, user) pairs a scoped sync must reach, plus an error line
/// for each in-scope device with no known user. "Every user" of a device is
/// its merged user list (declared in `users/` plus the `tmp/` overlay),
/// with the session's temporary user (`temp_users`) added when missing. A
/// `User` scope pins its device to the selected user only.
fn sync_targets(
    root: &Path,
    devices: &[Device],
    temp_users: &HashMap<String, String>,
    scope: &SyncScope,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut pairs = Vec::new();
    let mut errors = Vec::new();
    for device in devices {
        let name = device.name.as_str();
        if let SyncScope::Device(scoped) = scope
            && scoped != name
        {
            continue;
        }
        let users: Vec<String> = match scope {
            SyncScope::User { device, user } if device == name => vec![user.clone()],
            _ => {
                let mut users: Vec<String> =
                    crate::config::users::load_device_users_merged(root, name)
                        .map(|known| known.iter().map(|u| u.user.name.clone()).collect())
                        .unwrap_or_default();
                if let Some(temp) = temp_users.get(name)
                    && !users.contains(temp)
                {
                    users.push(temp.clone());
                }
                users.sort();
                users.dedup();
                users
            }
        };
        if users.is_empty() {
            errors.push(format!(
                "no user known on {name} — add a temporary user (Users panel) to sync with it"
            ));
            continue;
        }
        pairs.extend(users.into_iter().map(|user| (name.to_string(), user)));
    }
    (pairs, errors)
}

// ============================================================
// Device removal
// ============================================================

/// Ask a yes/no question on the terminal. Used by the CLI subcommands only;
/// interactive mode asks through the TUI.
pub fn confirm(question: &str) -> bool {
    print!("{question} [y/N]: ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer).is_err() {
        return false;
    }
    let answer = answer.trim().to_lowercase();
    answer == "y" || answer == "yes"
}

/// Remove the local traces of a device outside the config repository:
/// ~/.ssh/config block, known_hosts entries (best effort: last known IP
/// only) and its git remote. Does not touch the device file.
///
/// Used both when the user removes the device here, and when a git sync
/// reveals it was removed on another device.
pub fn remove_local_traces(
    home: &str,
    ssh_config: &Path,
    device: &Device,
    last_ip: Option<&str>,
) {
    match remove_block(ssh_config, device.name.as_str()) {
        Ok(true) => {
            crate::ui::log(&format!(
                "  - Removed {} block from ~/.ssh/config",
                device.name.as_str()
            ));
        }
        Ok(false) => {}
        Err(e) => warn(&format!(
            "could not remove {} block from ~/.ssh/config: {}",
            device.name, e
        )),
    }
    if let Some(ip) = last_ip {
        public_key::remove_known_host(ip);
    }
    let config_dir = PathBuf::from(home).join(CONFIG_DIR).join(GIT_DIR);
    // A missing remote is normal (never configured, or removal propagated
    // from another device): only a failing removal is reported.
    if git::remote::git_list_remotes(&config_dir)
        .iter()
        .any(|r| r == device.name.as_str())
        && let Err(e) = git::remote::git_remove_remote(&config_dir, device.name.as_str())
    {
        warn(&format!(
            "could not remove git remote {}: {}",
            device.name.as_str(), e
        ));
    }
}

/// Remove a device entirely: delete its device directory (device file,
/// users and connections; the committed deletion propagates to other
/// devices on git sync), then remove its local traces. Returns true when
/// the device directory was deleted.
pub fn remove_device(
    home: &str,
    ssh_config: &Path,
    device: &Device,
    last_ip: Option<&str>,
) -> bool {
    let root = root_config_dir(home);
    let config_dir = config_dir_of(home);
    let dir = crate::config::device_dir(&config_dir, &device.name);
    let mut ok = true;
    // Delete in BOTH proxy layers: a stale tmp/ placeholder must not
    // resurrect the device on the next read.
    match crate::config::proxy::delete_device(&root, device.name.as_str()) {
        Ok(existed_in_git) => {
            // `git add` on the directory stages every deletion inside it;
            // the committed deletion propagates to peers on sync.
            if existed_in_git
                && let Err(e) =
                    git_add_and_commit_file(&config_dir, &dir, &format!("Remove device {}", device.name))
            {
                warn(&format!(
                    "could not commit removal of {}: {}",
                    device.name, e
                ));
            }
        }
        Err(e) => {
            warn(&format!(
                "could not delete device directory for {}: {}",
                device.name, e
            ));
            ok = false;
        }
    }
    remove_local_traces(home, ssh_config, device, last_ip);
    ok
}

/// Add the local device to the shared configuration: (re)create its device
/// file and the current user's file in the git layer and commit them, so a
/// git sync shares them with the other devices. This is one of the only
/// two ways the local device joins the shared configuration — the other is
/// key 'a' on the localhost row in the TUI; the load path never adds it
/// implicitly. The `regroup receive-add-local` remote call (run by the
/// user from the shell, or on a target device over SSH; every remote API
/// command starts with 'receive-') goes through here.
/// No ~/.ssh/config block and no known_hosts entry: the local device has
/// no such traces.
/// Returns true when the device file is present in the git layer
/// afterwards.
pub fn add_local_device_to_config(home: &str) -> bool {
    let root = root_config_dir(home);
    let config_dir = config_dir_of(home);
    // The local device may have renamed itself (key 'n' on the localhost
    // row): resolve its directory by SSH key, never assume the hostname.
    let local_name = local_name_of(home);
    // Device file (also the repository's initial commit when the add
    // happens on a fresh, commit-less repository).
    if let Err(e) = crate::config::loading::create_device_config(&config_dir, &local_name) {
        warn(&format!("could not create the local device config: {e}"));
        return false;
    }
    // Current user file, recorded once and committed (same as at config
    // load, see load_config).
    let current_user = local_user();
    if !current_user.is_empty() && current_user != "unknown" {
        match crate::config::users::ensure_local_user_file(&config_dir, &local_name, &current_user) {
            Ok(true) => {
                let user_path =
                    crate::config::users::user_file_path(&config_dir, &local_name, &current_user);
                if let Err(e) = git_add_and_commit_file(
                    &config_dir,
                    &user_path,
                    &format!("Add user {current_user} on {local_name}"),
                ) {
                    warn(&format!("could not commit user file: {e}"));
                }
            }
            Ok(false) => {}
            Err(e) => warn(&format!(
                "could not record user {current_user} on {local_name}: {e}"
            )),
        }
    }
    crate::config::proxy::in_git(&root, &format!("{DEVICES_DIR}/{local_name}/{DEVICE_FILE}"))
}

/// Remove the local device from the shared configuration (key 'd' on the
/// localhost row when it is added): delete its directory from the git
/// layer and commit the deletion, so it propagates to the other devices
/// on git sync. The tmp/ overlay (local-only data) and ~/.ssh/config /
/// known_hosts are untouched — the local device has no such traces.
/// Returns true when the device file is gone from the git layer
/// afterwards.
pub fn remove_local_device_from_config(home: &str) -> bool {
    let root = root_config_dir(home);
    let config_dir = config_dir_of(home);
    // Resolved by SSH key: the local device may have renamed itself (key
    // 'n' on the localhost row), so its directory is not necessarily the
    // hostname.
    let local_name = local_name_of(home);
    let rel = format!("{DEVICES_DIR}/{local_name}");
    let dir = config_dir.join(&rel);
    if dir.exists() {
        if let Err(e) = fs::remove_dir_all(&dir) {
            warn(&format!("could not delete {}: {e}", dir.display()));
            return false;
        }
        // `git add` on the directory stages every deletion inside it.
        if let Err(e) =
            git_add_and_commit_file(&config_dir, &dir, &format!("Remove device {local_name}"))
        {
            warn(&format!("could not commit removal of {local_name}: {e}"));
        }
    }
    !crate::config::proxy::in_git(&root, &format!("{rel}/{DEVICE_FILE}"))
}

/// Name of the staged `device.json` written next to the real one before a
/// device-directory rename and swapped in after the move (see
/// `move_dir_and_swap_device_file`).
const STAGED_DEVICE_FILE: &str = "device.json.new";

/// Move `old_dir` to `new_dir`, then swap the staged `device.json.new` in as
/// `device.json`. When the swap fails, the directory move is rolled back, so
/// a moved directory never keeps the old name in its device.json —
/// `load_device_file` reads the name from the JSON, so the device would
/// otherwise load under the old name from the new directory.
fn move_dir_and_swap_device_file(old_dir: &Path, new_dir: &Path) -> Result<(), String> {
    fs::rename(old_dir, new_dir)
        .map_err(|e| format!("cannot move {}: {e}", old_dir.display()))?;
    let staged = new_dir.join(STAGED_DEVICE_FILE);
    let target = new_dir.join(DEVICE_FILE);
    if let Err(e) = fs::rename(&staged, &target) {
        // Roll the move back and drop the staged file, so the device still
        // loads under the old name from the old directory.
        let _ = fs::remove_file(&staged);
        let _ = fs::rename(new_dir, old_dir);
        return Err(format!("cannot write {}: {e}", target.display()));
    }
    Ok(())
}

/// Rename this device from `old_name` to `new_name` — the SHARED name, not
/// a machine-local change. Only the local device may be renamed — a
/// device only writes inside its own `devices/<name>/` directory, so
/// renaming another device's directory would violate that ownership rule;
/// the caller (the TUI localhost row, key 'n') guarantees the target is
/// the local device.
///
/// The rename moves `devices/<old_name>/` to `devices/<new_name>/` in the
/// git layer, updates the `name` in the device's own device.json, rewrites
/// `from_device`/`to_device` in the moved `connections/*.json` files, and
/// commits the move so it propagates to peers on the next git sync and is
/// announced in beacons. The updated device.json is staged next to the old
/// one before the move and swapped in after it; if the swap fails, the
/// directory move is rolled back, so a moved directory never keeps the old
/// name in its device.json. Only two effects stay local to this machine:
/// the `tmp/` overlay directory is moved along when present, and the
/// `Host <old_name>` alias in ~/.ssh/config is renamed to `Host <new_name>`
/// (the block body is preserved; when no such block exists — the local
/// device normally has none — nothing is written there).
///
/// Returns Err when the rename cannot be applied (device not in the
/// shared configuration, invalid target name, target directory already
/// exists, I/O failure).
pub fn rename_local_device(
    home: &str,
    ssh_config: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<(), String> {
    if old_name == new_name {
        return Err(format!("the device is already named {old_name}"));
    }
    if !crate::config::valid_device_name(new_name) {
        return Err(format!(
            "'{new_name}' is not a valid device name (no whitespace, '/', '\\', '*', '?', '!' and not '.' or '..')"
        ));
    }
    let root = root_config_dir(home);
    let config_dir = config_dir_of(home);
    let old_rel = format!("{DEVICES_DIR}/{old_name}");
    let new_rel = format!("{DEVICES_DIR}/{new_name}");
    // The device must be in the shared configuration (its directory exists
    // in the git layer) — otherwise there is nothing to rename.
    if !crate::config::proxy::in_git(&root, &format!("{old_rel}/{DEVICE_FILE}")) {
        return Err(format!(
            "{old_name} is not in the shared configuration — add it first ('a' on the localhost row)"
        ));
    }
    let old_dir = config_dir.join(&old_rel);
    let new_dir = config_dir.join(&new_rel);
    if new_dir.exists() || root.join(TMP_DIR).join(&new_rel).exists() {
        return Err(format!("devices/{new_name}/ already exists"));
    }
    // Load the device's own device.json and set the new name before the
    // move, so a load failure leaves the directory untouched.
    let old_device_path = old_dir.join(DEVICE_FILE);
    let mut device = crate::config::device::load_device_file(&old_device_path)
        .map_err(|e| format!("cannot load {}: {e}", old_device_path.display()))?;
    device.name = crate::config::DeviceName::new(new_name.to_string())
        .ok_or_else(|| format!("'{new_name}' is empty or whitespace"))?;
    // Stage the updated device.json inside the old directory BEFORE the
    // move (same filesystem, so the swap after the move is a single
    // rename), then move the git-layer directory and swap the staged file
    // in as device.json. A staging failure leaves the directory untouched;
    // a swap failure rolls the move back (see move_dir_and_swap_device_file).
    let staged_path = old_dir.join(STAGED_DEVICE_FILE);
    if let Err(e) = crate::config::device::save_device_file(&staged_path, &device) {
        let _ = fs::remove_file(&staged_path);
        return Err(format!("cannot write {}: {e}", staged_path.display()));
    }
    if let Err(e) = move_dir_and_swap_device_file(&old_dir, &new_dir) {
        let _ = fs::remove_file(&staged_path);
        let _ = fs::remove_file(new_dir.join(STAGED_DEVICE_FILE));
        return Err(e);
    }
    // Rewrite the connection files moved along with the directory: they
    // still carry the old name in from_device/to_device, so
    // load_device_connections would reject them under the new name and
    // ssh_block_credentials would find no credentials for the peers' Host
    // blocks. Done before the commit so the rename commit includes them.
    match crate::config::connection::rename_device_in_connections(
        &new_dir.join(crate::config::connection::CONNECTIONS_DIR),
        old_name,
        new_name,
    ) {
        Ok(warnings) => {
            for w in warnings {
                warn(&format!("could not rewrite connection file {w}"));
            }
        }
        Err(e) => warn(&format!(
            "could not rewrite the connections of {old_name} to {new_name}: {e}"
        )),
    }
    // Commit the rename: `git add` on devices/ stages both sides of the
    // move (the deletion of the old directory and the addition of the new
    // one), so the rename propagates to peers on the next git sync.
    if git::is_git_repo(&config_dir)
        && let Err(e) = git_add_and_commit_file(
            &config_dir,
            &config_dir.join(DEVICES_DIR),
            &format!("Rename device {old_name} to {new_name}"),
        )
    {
        warn(&format!(
            "could not commit the rename of {old_name} to {new_name}: {e}"
        ));
    }
    // Move the tmp/ overlay directory along when present (local-only data
    // of the local device).
    let tmp_old = root.join(TMP_DIR).join(&old_rel);
    let tmp_new = root.join(TMP_DIR).join(&new_rel);
    if tmp_old.exists()
        && let Err(e) = fs::rename(&tmp_old, &tmp_new)
    {
        warn(&format!("could not move the tmp/ overlay of {old_name}: {e}"));
    }
    // Rename the ~/.ssh/config Host alias, preserving the block body.
    match crate::ssh::config::rename_block(ssh_config, old_name, new_name) {
        Ok(true) => {
            crate::ui::log(&format!(
                "  - ~/.ssh/config: Host {old_name} renamed to {new_name} (block body preserved)"
            ));
        }
        Ok(false) => {}
        Err(e) => warn(&format!(
            "could not rename the Host {old_name} block in ~/.ssh/config: {e}"
        )),
    }
    Ok(())
}

/// Rename a peer device's `Host <old>` block in ~/.ssh/config to
/// `Host <new>` after the peer renamed itself — detected by the same SSH
/// public key announcing (beacon) or syncing (devices/<new>/device.json) a
/// different name. The block body (HostName, Port, User, IdentityFile, ...)
/// is preserved, so `ssh <new>` works and no orphan `Host <old>` block
/// lingers. Returns true when a block was renamed.
///
/// Unlike [`rename_local_device`] this only touches ~/.ssh/config: the
/// git-layer move was done by the peer itself and arrives through the git
/// sync. The rename is refused when another `Host` block already uses
/// `new_name` — merging two blocks would redirect one of them — and the
/// old block is left unchanged with a warning for the user to resolve.
pub fn rename_peer_ssh_block(ssh_config: &Path, old_name: &str, new_name: &str) -> bool {
    if old_name == new_name {
        return false;
    }
    let content = fs::read_to_string(ssh_config).unwrap_or_default();
    if crate::ssh::config::has_foreign_host(&content, new_name, old_name) {
        warn(&format!(
            "cannot rename the Host {old_name} block to {new_name}: another Host block already uses '{new_name}' — left unchanged"
        ));
        return false;
    }
    match crate::ssh::config::rename_block(ssh_config, old_name, new_name) {
        Ok(true) => {
            crate::ui::log(&format!(
                "  - ~/.ssh/config: Host {old_name} renamed to {new_name} (peer renamed itself, block body preserved)"
            ));
            true
        }
        Ok(false) => false,
        Err(e) => {
            warn(&format!(
                "could not rename the Host {old_name} block in ~/.ssh/config: {e}"
            ));
            false
        }
    }
}

/// Delete the whole regroup configuration: the ~/.ssh/config blocks of all
/// known devices, then ~/.regroup-config itself.
///
/// known_hosts entries are left alone: past IPs are not recorded anywhere
/// (only the last known IP is, in memory, during interactive sessions) —
/// `regroup remove` and the interactive deletion clean them up while the
/// IP is still known.
pub fn wipe(home: &str, ssh_config: &Path, devices: &[Device]) {
    for device in devices {
        if let Err(e) = remove_block(ssh_config, device.name.as_str()) {
            warn(&format!(
                "could not remove {} block from ~/.ssh/config: {}",
                device.name.as_str(), e
            ));
        }
    }
    let root = PathBuf::from(home).join(CONFIG_DIR);
    if !root.exists() {
        crate::ui::log(&format!("Nothing to wipe: {} does not exist.", root.display()));
        return;
    }
    if let Err(e) = fs::remove_dir_all(&root) {
        die(&format!("cannot remove {}: {}", root.display(), e));
    }
    crate::ui::log(&format!(
        "Deleted {} ({} device block(s) removed from ~/.ssh/config).",
        root.display(),
        devices.len()
    ));
}

/// The SSH user used for a device's git remote URL (one per device, the
/// remote's "primary" user), resolved through the config proxy: a temporary
/// user added this run (Users panel, persisted at
/// `tmp/devices/<name>/users/<user>.json`) wins; otherwise the first user
/// the device declared in its configuration (`users/` in `git/`, arrived
/// through git sync); otherwise a leftover temporary user from a previous
/// run. Devices with no known user are skipped: their remote is created
/// once a user is known.
fn resolve_ssh_users(root: &Path, devices: &[Device], temp_users: &HashMap<String, String>) -> HashMap<String, String> {
    let mut users = HashMap::new();
    for device in devices {
        if let Some(temp) = temp_users.get(device.name.as_str()) {
            users.insert(device.name.as_str().to_string(), temp.clone());
        } else if let Ok(known) = crate::config::users::load_device_users_merged(root, device.name.as_str())
            && let Some(chosen) = known.iter().find(|u| !u.temporary).or(known.first())
        {
            users.insert(device.name.as_str().to_string(), chosen.user.name.clone());
        }
    }
    users
}

/// All known devices except the local one — the devices a sync can reach.
///
/// Self-detection uses both the hostname and the SSH public key: a stale
/// device file written under an old hostname (hostnames can change, e.g.
/// Termux) must not come back as a remote pointing at ourselves.
fn syncable_devices() -> Vec<Device> {
    let conf = load_config();
    let local_name = host_name();
    let local_ssh_public_key = public_key::get_ssh_server_public_key();
    conf.devices
        .into_iter()
        .filter(|m| {
            m.name.as_str() != local_name && local_ssh_public_key.as_ref() != Some(&m.ssh_public_key)
        })
        .collect()
}

fn configure_remotes(root: &Path, temp_users: &HashMap<String, String>) -> Vec<String> {
    let local_name = host_name();
    let devices = syncable_devices();
    let config_dir = root.join(GIT_DIR);
    let ssh_users = resolve_ssh_users(root, &devices, temp_users);
    git::sync_git_remotes(&config_dir, &devices, &local_name, &ssh_users)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_block_credentials_come_from_the_local_users_outgoing_connections() {
        let dir = std::env::temp_dir().join(format!("regroup-creds-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let git = dir.join(GIT_DIR); // the config dir (git layer) the helper reads
        use crate::config::connection::{Connection, save_connection};

        let conn = |from_user: &str, from_dev: &str, to_user: &str, to_dev: &str, key: &str| {
            Connection::new(
                from_user,
                from_dev,
                to_user,
                to_dev,
                "ssh-ed25519 AAAA",
                key,
                "2026-01-01T00:00:00Z",
            )
        };
        // Outgoing from the local device, current user alice, to laptop.
        save_connection(&git, "testhost", &conn("alice", "testhost", "bob", "laptop", "/home/alice/.ssh/id_regroup_alice@laptop"), "alice").unwrap();
        // Outgoing to another device — not for laptop's block.
        save_connection(&git, "testhost", &conn("alice", "testhost", "carol", "phone", "/home/alice/.ssh/id_regroup_alice@phone"), "alice").unwrap();
        // Outgoing to laptop but from ANOTHER local user — her key is not in alice's ~/.ssh.
        save_connection(&git, "testhost", &conn("root", "testhost", "dave", "laptop", "/root/.ssh/id_regroup_root@laptop"), "root").unwrap();
        // Incoming on the local device — the key path is the PEER's, never a local credential.
        save_connection(&git, "testhost", &conn("eve", "ordi", "alice", "testhost", "/home/eve/.ssh/id_regroup_eve@testhost"), "alice").unwrap();

        let (user, keys) = ssh_block_credentials(&git, "testhost", "alice", "laptop");
        assert_eq!(user.as_deref(), Some("bob"));
        assert_eq!(keys, vec!["/home/alice/.ssh/id_regroup_alice@laptop".to_string()]);

        let (user, keys) = ssh_block_credentials(&git, "testhost", "alice", "phone");
        assert_eq!(user.as_deref(), Some("carol"));
        assert_eq!(keys, vec!["/home/alice/.ssh/id_regroup_alice@phone".to_string()]);

        // A device with only an incoming connection gets no credentials.
        let (user, keys) = ssh_block_credentials(&git, "testhost", "alice", "ordi");
        assert_eq!(user, None);
        assert!(keys.is_empty());

        // Another local user sees only its own connections.
        let (user, keys) = ssh_block_credentials(&git, "testhost", "root", "laptop");
        assert_eq!(user.as_deref(), Some("dave"));
        assert_eq!(keys, vec!["/root/.ssh/id_regroup_root@laptop".to_string()]);

        // Unknown device: no credentials.
        let (user, keys) = ssh_block_credentials(&git, "testhost", "alice", "unknown");
        assert_eq!(user, None);
        assert!(keys.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_device_ssh_block_writes_the_connections_user_and_identity_file() {
        let dir = std::env::temp_dir().join(format!("regroup-sshblock-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let home = dir.join("home");
        let git = home.join(CONFIG_DIR).join(GIT_DIR);
        fs::create_dir_all(&git).unwrap();
        let ssh_config = home.join(".ssh").join("config");
        fs::create_dir_all(ssh_config.parent().unwrap()).unwrap();
        fs::write(&ssh_config, "Host keep\n    HostName 1.1.1.1\n").unwrap();

        // One outgoing connection of the REAL local user on the REAL local
        // device (update_device_ssh_block resolves both from the machine),
        // targeting device "laptop".
        let local = host_name();
        let user = local_user();
        use crate::config::connection::{Connection, save_connection};
        let conn = Connection::new(
            &user,
            &local,
            "bob",
            "laptop",
            "ssh-ed25519 AAAA",
            &format!("/home/{user}/.ssh/id_regroup_{user}@laptop"),
            "2026-01-01T00:00:00Z",
        );
        save_connection(&git, &local, &conn, &user).unwrap();

        let device = Device {
            name: crate::config::DeviceName::new("laptop".to_string()).unwrap(),
            ssh_public_key: crate::ssh::keys::SshPublicKey::from(crate::ssh::keys::test_keys::ed25519(1)),
            signing_public_key: crate::ssh::keys::SigningPublicKeyB64::from("MCowBQYDK2VwAyEA=="),
            port: 22,
            port_explicit: false,
            default_user: None,
        };
        assert!(update_device_ssh_block(
            home.to_str().unwrap(),
            &ssh_config,
            "laptop",
            "10.0.0.2",
            &device,
        ));
        assert_eq!(
            fs::read_to_string(&ssh_config).unwrap(),
            format!(
                "Host keep\n    HostName 1.1.1.1\n\nHost laptop\n    HostName 10.0.0.2\n    User bob\n    IdentityFile /home/{user}/.ssh/id_regroup_{user}@laptop\n    IdentitiesOnly yes\n"
            )
        );

        // A second run (e.g. after a beacon IP change) is idempotent.
        assert!(update_device_ssh_block(
            home.to_str().unwrap(),
            &ssh_config,
            "laptop",
            "10.0.0.2",
            &device,
        ));
        assert!(fs::read_to_string(&ssh_config)
            .unwrap()
            .contains("IdentityFile"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_in_git_detects_git_layer_vs_tmp_only() {
        let dir = std::env::temp_dir().join(format!("regroup-user-in-git-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("root");
        let git_users = root.join(GIT_DIR).join(DEVICES_DIR).join("laptop").join(crate::config::USERS_DIR);
        let tmp_users = root.join(crate::config::TMP_DIR).join(DEVICES_DIR).join("laptop").join(crate::config::USERS_DIR);
        fs::create_dir_all(&git_users).unwrap();
        fs::create_dir_all(&tmp_users).unwrap();

        // Only in tmp/ -> temporary, not confirmed.
        fs::write(tmp_users.join("bob.json"), "{\"name\":\"bob\"}").unwrap();
        assert!(!user_in_git(&root, "laptop", "bob"));

        // Present in git/ -> confirmed.
        fs::write(git_users.join("bob.json"), "{\"name\":\"bob\"}").unwrap();
        assert!(user_in_git(&root, "laptop", "bob"));

        // Sanitized names match the file-name convention.
        assert!(!user_in_git(&root, "laptop", "we ird@user/x"));

        let _ = fs::remove_dir_all(&dir);
    }

    fn ssh_config_has_host_matches_exact_blocks() {
        let content = "Host laptop\n  HostName 1.2.3.4\n\nHost a b laptop2\n  User x\n\n# commented\nHostname decoy\n";
        assert!(ssh_config_has_host(content, "laptop"));
        // Multi-pattern Host lines count too
        assert!(ssh_config_has_host(content, "laptop2"));
        assert!(!ssh_config_has_host(content, "laptop3"));
        // HostName (lowercase, no space) must not be treated as a Host block
        assert!(!ssh_config_has_host(content, "decoy"));
    }

    #[test]
    fn name_taken_detects_all_three_sources() {
        let dir = std::env::temp_dir().join(format!("regroup-cli-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");

        let device = Device {
            name: crate::config::DeviceName::new("known".to_string()).unwrap(),
            ssh_public_key: crate::ssh::keys::SshPublicKey::from(crate::ssh::keys::test_keys::ed25519(1)),
            signing_public_key: crate::ssh::keys::SigningPublicKeyB64::from("MCowBQYDK2VwAyEA=="),
            port: 22,
            port_explicit: false,
            default_user: None,
        };
        let devices = vec![device];
        // `dir` plays the role of the root config dir: the device file lives
        // in the git/ layer, a placeholder in the tmp/ overlay.
        let on_disk = crate::config::device_file_path(&dir.join(GIT_DIR), "on-disk");
        fs::create_dir_all(on_disk.parent().unwrap()).unwrap();
        fs::write(&on_disk, "{}").unwrap();
        let placeholder = crate::config::proxy::tmp_device_file(&dir, "tmp-only");
        fs::create_dir_all(placeholder.parent().unwrap()).unwrap();
        fs::write(&placeholder, "{}").unwrap();
        let ssh = "Host in-ssh\n  User x\n";

        assert!(name_taken("known", "", &dir, &devices), "device list");
        assert!(name_taken("on-disk", "", &dir, &devices), "device file in git/ layer");
        assert!(name_taken("tmp-only", "", &dir, &devices), "placeholder in tmp/ layer");
        assert!(name_taken("in-ssh", ssh, &dir, &devices), "ssh config block");
        assert!(!name_taken("free", ssh, &dir, &devices), "free name");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_local_device_moves_the_git_dir_the_tmp_overlay_and_the_ssh_alias() {
        let dir = std::env::temp_dir().join(format!("regroup-rename-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let home = dir.join("home");
        let root = home.join(CONFIG_DIR);
        let git = root.join(GIT_DIR);
        // The local device in the shared configuration (git layer), with a
        // user file, plus a tmp/ overlay directory.
        let dev_dir = git.join(DEVICES_DIR).join("testhost");
        fs::create_dir_all(dev_dir.join(crate::config::USERS_DIR)).unwrap();
        let device = Device {
            name: crate::config::DeviceName::new("testhost".to_string()).unwrap(),
            ssh_public_key: crate::ssh::keys::SshPublicKey::from(crate::ssh::keys::test_keys::ed25519(2)),
            signing_public_key: crate::ssh::keys::SigningPublicKeyB64::from("MCowBQYDK2VwAyEA=="),
            port: 22,
            port_explicit: false,
            default_user: None,
        };
        crate::config::device::save_device_file(&dev_dir.join(DEVICE_FILE), &device).unwrap();
        fs::write(
            dev_dir.join(crate::config::USERS_DIR).join("alice.json"),
            "{}",
        )
        .unwrap();
        // Connection files of the local device (outgoing and incoming),
        // still carrying the old name in from_device/to_device.
        let out_conn = crate::config::connection::Connection::new(
            "alice",
            "testhost",
            "bob",
            "laptop",
            "ssh-ed25519 AAAAout",
            "/home/alice/.ssh/id_regroup_out",
            "2026-11-05T10:00:00Z",
        );
        crate::config::connection::save_connection(&git, "testhost", &out_conn, "alice").unwrap();
        let in_conn = crate::config::connection::Connection::new(
            "bob",
            "laptop",
            "alice",
            "testhost",
            "ssh-ed25519 AAAAin",
            "/home/bob/.ssh/id_regroup_in",
            "2026-11-05T10:00:00Z",
        );
        crate::config::connection::save_connection(&git, "testhost", &in_conn, "alice").unwrap();
        let tmp_dir = root.join(TMP_DIR).join(DEVICES_DIR).join("testhost");
        fs::create_dir_all(&tmp_dir).unwrap();
        fs::write(tmp_dir.join("note.txt"), "local-only").unwrap();
        // A user-managed ~/.ssh/config alias for the old name.
        let ssh_config = dir.join("ssh_config");
        fs::write(
            &ssh_config,
            "Host keep\n    HostName 1.1.1.1\n\nHost testhost\n    HostName 127.0.0.1\n    Port 8022\n",
        )
        .unwrap();

        rename_local_device(home.to_str().unwrap(), &ssh_config, "testhost", "thinkpad")
            .expect("rename must succeed");

        // The git-layer directory moved with its contents, and device.json
        // carries the new name.
        assert!(!dev_dir.exists());
        let new_dir = git.join(DEVICES_DIR).join("thinkpad");
        assert!(new_dir.join(DEVICE_FILE).exists());
        assert!(new_dir.join(crate::config::USERS_DIR).join("alice.json").exists());
        let loaded = crate::config::device::load_device_file(&new_dir.join(DEVICE_FILE)).unwrap();
        assert_eq!(loaded.name.as_str(), "thinkpad");
        // The connection files moved along and were rewritten to the new
        // name: they load cleanly under "thinkpad" and still provide the
        // credentials for the peers' Host blocks.
        let conn_dir = new_dir.join(crate::config::connection::CONNECTIONS_DIR);
        assert!(conn_dir.join("alice->bob@laptop.json").exists());
        assert!(conn_dir.join("bob@laptop->alice.json").exists());
        let conns =
            crate::config::connection::load_device_connections(&git, "thinkpad").unwrap();
        assert!(conns.warnings.is_empty());
        assert_eq!(conns.outgoing.len(), 1);
        assert_eq!(conns.outgoing[0].from_device, "thinkpad");
        assert_eq!(conns.outgoing[0].to_device, "laptop");
        assert_eq!(conns.incoming.len(), 1);
        assert_eq!(conns.incoming[0].from_device, "laptop");
        assert_eq!(conns.incoming[0].to_device, "thinkpad");
        let (user, keys) = ssh_block_credentials(&git, "thinkpad", "alice", "laptop");
        assert_eq!(user.as_deref(), Some("bob"));
        assert_eq!(keys, vec!["/home/alice/.ssh/id_regroup_out".to_string()]);
        // The tmp/ overlay moved along.
        assert!(!tmp_dir.exists());
        assert!(
            root.join(TMP_DIR)
                .join(DEVICES_DIR)
                .join("thinkpad")
                .join("note.txt")
                .exists()
        );
        // The ~/.ssh/config alias was renamed, the block body preserved.
        let content = fs::read_to_string(&ssh_config).unwrap();
        assert!(content.contains("Host thinkpad\n    HostName 127.0.0.1\n    Port 8022\n"));
        assert!(!content.contains("Host testhost"));
        assert!(content.contains("Host keep\n    HostName 1.1.1.1\n"));

        // Refusals: not in the shared configuration, invalid names, an
        // existing target directory, and a no-op rename.
        assert!(rename_local_device(home.to_str().unwrap(), &ssh_config, "ghost", "x").is_err());
        for bad in ["", "a/b", "a b", ".", "..", "a*b", "thinkpad"] {
            assert!(
                rename_local_device(home.to_str().unwrap(), &ssh_config, "thinkpad", bad).is_err(),
                "{bad:?} must be refused"
            );
        }
        fs::create_dir_all(git.join(DEVICES_DIR).join("taken")).unwrap();
        assert!(rename_local_device(home.to_str().unwrap(), &ssh_config, "thinkpad", "taken").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_dir_and_swap_device_file_swaps_in_and_rolls_back_on_failure() {
        let dir = std::env::temp_dir().join(format!("regroup-move-swap-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");

        // Success: the staged file replaces device.json after the move.
        let old_dir = dir.join("old-ok");
        let new_dir = dir.join("new-ok");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(old_dir.join(DEVICE_FILE), r#"{"name":"old"}"#).unwrap();
        fs::write(old_dir.join(STAGED_DEVICE_FILE), r#"{"name":"new"}"#).unwrap();
        move_dir_and_swap_device_file(&old_dir, &new_dir).expect("move+swap must succeed");
        assert!(!old_dir.exists());
        assert_eq!(
            fs::read_to_string(new_dir.join(DEVICE_FILE)).unwrap(),
            r#"{"name":"new"}"#
        );
        assert!(!new_dir.join(STAGED_DEVICE_FILE).exists());

        // Failure: device.json is a directory, so renaming the staged file
        // onto it fails — the directory move must be rolled back.
        let old_dir = dir.join("old-fail");
        let new_dir = dir.join("new-fail");
        fs::create_dir_all(old_dir.join(DEVICE_FILE)).unwrap();
        fs::write(old_dir.join(STAGED_DEVICE_FILE), r#"{"name":"new"}"#).unwrap();
        let err = move_dir_and_swap_device_file(&old_dir, &new_dir).unwrap_err();
        assert!(err.contains("cannot write"), "{err}");
        assert!(old_dir.join(DEVICE_FILE).is_dir(), "the move must be rolled back");
        assert!(!new_dir.exists(), "the new directory must not remain");
        assert!(!old_dir.join(STAGED_DEVICE_FILE).exists(), "staged file dropped");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_local_device_leaves_the_old_directory_untouched_when_staging_fails() {
        let dir = std::env::temp_dir().join(format!(
            "regroup-rename-stage-fail-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let home = dir.join("home");
        let root = home.join(CONFIG_DIR);
        let git = root.join(GIT_DIR);
        let dev_dir = git.join(DEVICES_DIR).join("testhost");
        fs::create_dir_all(&dev_dir).unwrap();
        let device = Device {
            name: crate::config::DeviceName::new("testhost".to_string()).unwrap(),
            ssh_public_key: crate::ssh::keys::SshPublicKey::from(crate::ssh::keys::test_keys::ed25519(2)),
            signing_public_key: crate::ssh::keys::SigningPublicKeyB64::from("MCowBQYDK2VwAyEA=="),
            port: 22,
            port_explicit: false,
            default_user: None,
        };
        crate::config::device::save_device_file(&dev_dir.join(DEVICE_FILE), &device).unwrap();
        // A directory at the staging path makes the staged write fail.
        fs::create_dir_all(dev_dir.join(STAGED_DEVICE_FILE)).unwrap();
        let ssh_config = dir.join("ssh_config");
        fs::write(&ssh_config, "Host testhost\n    HostName 127.0.0.1\n").unwrap();

        let err = rename_local_device(home.to_str().unwrap(), &ssh_config, "testhost", "thinkpad")
            .unwrap_err();
        assert!(err.contains("cannot write"), "{err}");

        // Nothing moved: the device still loads under the old name from the
        // old directory, and neither the new directory nor the ssh alias
        // was touched.
        let loaded = crate::config::device::load_device_file(&dev_dir.join(DEVICE_FILE)).unwrap();
        assert_eq!(loaded.name.as_str(), "testhost");
        assert!(!git.join(DEVICES_DIR).join("thinkpad").exists());
        assert_eq!(
            fs::read_to_string(&ssh_config).unwrap(),
            "Host testhost\n    HostName 127.0.0.1\n"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_peer_ssh_block_renames_only_the_orphaned_alias() {
        let dir = std::env::temp_dir().join(format!("regroup-peer-rename-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let ssh_config = dir.join("ssh_config");
        fs::write(
            &ssh_config,
            "Host keep\n    HostName 1.1.1.1\n\nHost laptop\n    HostName 10.0.0.2\n    Port 8022\n    User bob\n    IdentitiesOnly yes\n",
        )
        .unwrap();

        // The peer renamed laptop -> thinkpad: the alias follows, the block
        // body (HostName/Port/User/IdentitiesOnly) is preserved.
        assert!(rename_peer_ssh_block(&ssh_config, "laptop", "thinkpad"));
        let content = fs::read_to_string(&ssh_config).unwrap();
        assert!(content.contains(
            "Host thinkpad\n    HostName 10.0.0.2\n    Port 8022\n    User bob\n    IdentitiesOnly yes\n"
        ));
        assert!(!content.contains("Host laptop"), "no orphan block lingers");
        assert!(content.contains("Host keep\n    HostName 1.1.1.1\n"), "unrelated block kept");

        // Idempotent: the old alias is gone, a second call finds nothing.
        assert!(!rename_peer_ssh_block(&ssh_config, "laptop", "thinkpad"));
        // No-op rename.
        assert!(!rename_peer_ssh_block(&ssh_config, "thinkpad", "thinkpad"));
        // Unknown old name: nothing to rename.
        assert!(!rename_peer_ssh_block(&ssh_config, "ghost", "new"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_peer_ssh_block_refuses_to_merge_into_a_foreign_block() {
        let dir = std::env::temp_dir().join(format!("regroup-peer-rename-clash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let ssh_config = dir.join("ssh_config");
        // A user-managed block already using the target name.
        fs::write(
            &ssh_config,
            "Host laptop\n    HostName 10.0.0.2\n\nHost thinkpad\n    HostName 5.5.5.5\n",
        )
        .unwrap();

        assert!(!rename_peer_ssh_block(&ssh_config, "laptop", "thinkpad"));
        let content = fs::read_to_string(&ssh_config).unwrap();
        assert_eq!(
            content,
            "Host laptop\n    HostName 10.0.0.2\n\nHost thinkpad\n    HostName 5.5.5.5\n",
            "the rename must be refused, not merged: both blocks stay as they were"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_targets_are_scoped_and_cover_every_user_of_a_device() {
        let dir = std::env::temp_dir().join(format!("regroup-sync-targets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let root = dir; // plays the role of ~/.regroup-config
        let git = root.join(GIT_DIR);
        // laptop: alice declared in the git layer, bob temporary in tmp/.
        crate::config::users::ensure_local_user_file(&git, "laptop", "alice").unwrap();
        crate::config::proxy::write_tmp_user_file(&root, "laptop", "bob").unwrap();
        // phone: no user known at all.

        let mk = |name: &str| Device {
            name: crate::config::DeviceName::new(name.to_string()).unwrap(),
            ssh_public_key: crate::ssh::keys::SshPublicKey::from(crate::ssh::keys::test_keys::ed25519(1)),
            signing_public_key: crate::ssh::keys::SigningPublicKeyB64::from("MCowBQYDK2VwAyEA=="),
            port: 22,
            port_explicit: false,
            default_user: None,
        };
        let devices = vec![mk("laptop"), mk("phone")];
        let temp_users: HashMap<String, String> =
            HashMap::from([("laptop".to_string(), "carol".to_string())]);

        // All: every device, every user (declared + temporary + session temp user).
        let (pairs, errors) = sync_targets(&root, &devices, &temp_users, &SyncScope::All);
        assert_eq!(
            pairs,
            vec![
                ("laptop".to_string(), "alice".to_string()),
                ("laptop".to_string(), "bob".to_string()),
                ("laptop".to_string(), "carol".to_string()),
            ]
        );
        assert_eq!(errors.len(), 1, "phone has no user: one error line");
        assert!(errors[0].contains("phone"));

        // Device scope: only that device, still every user of it.
        let (pairs, errors) =
            sync_targets(&root, &devices, &temp_users, &SyncScope::Device("laptop".to_string()));
        assert_eq!(pairs.len(), 3);
        assert!(pairs.iter().all(|(d, _)| d == "laptop"));
        assert!(errors.is_empty());

        // Device scope on a device with no known user: no pair, one error.
        let (pairs, errors) =
            sync_targets(&root, &devices, &temp_users, &SyncScope::Device("phone".to_string()));
        assert!(pairs.is_empty());
        assert_eq!(errors.len(), 1);

        // User scope: every device, but the pinned device as that user only.
        let (pairs, errors) = sync_targets(
            &root,
            &devices,
            &temp_users,
            &SyncScope::User {
                device: "laptop".to_string(),
                user: "bob".to_string(),
            },
        );
        assert_eq!(pairs, vec![("laptop".to_string(), "bob".to_string())]);
        assert_eq!(errors.len(), 1, "phone still reported");

        let _ = fs::remove_dir_all(&root);
    }
}
