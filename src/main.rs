// regroup — find devices by their SSH host key fingerprint and update ~/.ssh/config.
//
// Configuration is stored in ~/.regroup-config/git/ (a git repository) where each
// device owns a directory devices/<name>/ (device.json, its known users, its
// connections). Local settings live in ~/.regroup-config/settings.json, outside
// the repo (never synced); temporary, not-yet-authoritative data lives in the
// ~/.regroup-config/tmp/ overlay and is never committed or synced. Git remotes
// are automatically configured for all other devices to enable decentralized sync.
// NOTE: Configuration files are backups of discovered information, not the primary
// source of truth. Devices identify themselves via their public key (SSH fingerprint).
//
// Continuous interactive mode: listens for UDP beacons in background, prompts user
// for each new device. User can press 's' to sync with git (scoped: main menu =
// every device × every user, selected device = every user of it, selected user of
// an added device = every device but that user on the selected device; not offered
// on the local device), 'q' to quit.
// Each device only writes inside its own directory (connection and user
// files); device.json holds the latest known state of the device.
//
// Build (Termux):  pkg install rust openssh && cargo build --release
// Build (Ubuntu): sudo apt install cargo && cargo build --release
//
// Run:            ./regroup                (continuous interactive mode)
//                 ./regroup test           (dry run: nothing is modified)
//                 ./regroup receive-add-local (add the local device to the shared
//                                           configuration — the localhost is never
//                                           added implicitly; also reachable from
//                                           the TUI with 'a' on the localhost row;
//                                           remote API command, hence 'receive-')
//                 ./regroup remove <name>  (remove a device)
//                 ./regroup wipe [--yes]   (delete the whole configuration)
//                 ./regroup selftest       (external tools + ssh-keygen fingerprint checks)
//                 ./regroup receive-install-key (internal: install SSH key on target device)
//                 ./regroup receive-remove-key  (internal: remove SSH key from target device)
//                 ./regroup -h             (this help)
//
// Interactive commands:
//   y/N             - add or skip current device
//   s               - sync git, scoped by where it is pressed (main menu: every
//                     device × every user; selected device: every user of it;
//                     selected user: every device, but that user on the
//                     selected device)
//   d               - delete a known device (panel selection, Enter confirms)
//   w               - wipe the whole configuration and quit (Enter confirms)
//   i               - install SSH key to a device (first known device)
//   r               - remove SSH key from a device (first outgoing connection)
//   ?               - show/hide the help panel (full-screen mode)
//   q               - quit the program
//
// Exit codes: 0 = normal exit; 1 = selftest failure; 2 = configuration or environment error.

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

mod cli;
mod config;
mod discovery;
mod git;
mod interactive;
mod signing;
mod ssh;
mod tui;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use cli::{
    add_local_device_to_config, confirm, die, remove_device, run_selftest, setup_cd, usage,
    wipe as wipe_config,
};
use config::load_config;
use discovery::beacon::{BeaconDevice, BeaconIdentity, announce_beacon, listen_beacons_continuous};
use discovery::{get_local_interfaces, local_public_key, my_ip, resolve_local_name};
use ssh::keys::SshPublicKey;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    let mut dry_run = false;
    let mut help = false;
    let mut selftest = false;
    let mut add_local = false;
    let mut remove_name: Option<String> = None;
    let mut wipe = false;
    let mut assume_yes = false;
    let mut cli_mode = false;
    
    // Handle subcommands that don't need the full initialization
    if !args.is_empty() {
        match args[0].as_str() {
            "receive-install-key" => {
                cli::receive_install_key::run();
            }
            "receive-remove-key" => {
                cli::receive_remove_key::run();
            }
            _ => {}
        }
    }
    
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "test" {
            dry_run = true;
        } else if a == "-h" || a == "--help" {
            help = true;
        } else if a == "selftest" {
            selftest = true;
        } else if a == "setup-cd" {
            let home = match env::var("HOME") {
                Ok(h) => h,
                Err(_) => die("HOME variable not set"),
            };
            match setup_cd(&home) {
                Ok(rc) => {
                    let file = rc.file_name().unwrap_or_default().to_string_lossy();
                    println!("✓ 'regroup-cd' function installed in ~/{file}");
                    println!("Run 'source ~/{file}' or open a new terminal to start using it.");
                    println!("Use: regroup-cd");
                    std::process::exit(0);
                }
                Err(e) => die(&e),
            }
        } else if a == "receive-add-local" {
            add_local = true;
        } else if a == "remove" {
            remove_name = match args.get(i + 1) {
                Some(name) => {
                    i += 1;
                    Some(name.clone())
                }
                None => {
                    eprintln!("ERROR: remove needs a device name");
                    usage();
                    std::process::exit(2);
                }
            };
        } else if a == "wipe" {
            wipe = true;
        } else if a == "--yes" || a == "-y" {
            assume_yes = true;
        } else if a == "--cli" {
            cli_mode = true;
        } else {
            eprintln!("ERROR: unknown option: {}", a);
            usage();
            std::process::exit(2);
        }
        i += 1;
    }
    if help {
        usage();
        return;
    }
    if selftest {
        run_selftest();
    }

    // --- external tools ---
    for tool in ["ssh-keyscan", "ssh-keygen"] {
        if Command::new(tool).output().is_err() {
            die(&format!(
                "command \"{}\" not found — Termux: pkg install openssh; Ubuntu: sudo apt install openssh-client",
                tool
            ));
        }
    }

    // --- configuration ---
    let conf = load_config();

    // --- ~/.ssh preparation (only when we may write) ---
    let home = match env::var("HOME") {
        Ok(h) => h,
        Err(_) => die("HOME variable not set"),
    };
    let ssh_dir = PathBuf::from(&home).join(".ssh");
    let ssh_config = ssh_dir.join("config");
    if !dry_run {
        if !ssh_dir.exists() && fs::create_dir(&ssh_dir).is_err() {
            die("cannot create ~/.ssh");
        }
        let _ = fs::set_permissions(&ssh_dir, fs::Permissions::from_mode(0o700));
        if !ssh_config.exists() && fs::write(&ssh_config, "").is_err() {
            die("cannot create ~/.ssh/config");
        }
        let _ = fs::set_permissions(&ssh_config, fs::Permissions::from_mode(0o600));
        if fs::OpenOptions::new()
            .append(true)
            .open(&ssh_config)
            .is_err()
        {
            die("~/.ssh/config is not writable");
        }
    }

    // --- add the local device to the shared configuration (non-interactive) ---
    // The localhost is never added implicitly at load time; this external
    // call is one of the two explicit ways to add it (the other is 'a' on
    // the localhost row in the TUI). Remote API command: the name starts
    // with 'receive-' like every subcommand run on a target device over
    // SSH. No ~/.ssh traces: the local device has none.
    if add_local {
        if dry_run {
            println!("Dry run: the local device would be added to the shared configuration.");
        } else if add_local_device_to_config(&home) {
            // Resolved by SSH key: the local device may have renamed itself.
            let added_name = resolve_local_name(&load_config().devices);
            println!(
                "Added {} to the shared configuration (device file and current user committed).",
                added_name
            );
        } else {
            eprintln!("ERROR: could not add the local device to the shared configuration — see warnings above");
            std::process::exit(2);
        }
        return;
    }

    // --- device removal / full wipe (non-interactive) ---
    if let Some(name) = &remove_name {
        let device = conf
            .devices
            .iter()
            .find(|m| m.name.as_str() == name)
            .cloned()
            .unwrap_or_else(|| die(&format!("no device named \"{name}\" in the configuration")));
        if !assume_yes
            && !confirm(&format!(
                "Remove {}? (device file, ~/.ssh/config block, git remote)",
                device.name
            ))
        {
            println!("Aborted.");
            return;
        }
        if remove_device(&home, &ssh_config, &device, None) {
            println!("Removed {}.", device.name);
        } else {
            std::process::exit(2);
        }
        return;
    }
    if wipe {
        if !assume_yes
            && !confirm(
                "Delete the entire regroup configuration and all device blocks in ~/.ssh/config?",
            )
        {
            println!("Aborted.");
            return;
        }
        wipe_config(&home, &ssh_config, &conf.devices);
        return;
    }

    // --- local identity ---
    // IMPORTANT: We need the SSH *server* public key to uniquely identify this device.
    // This is CRITICAL for self-detection filtering.
    // - Hostname CANNOT be used (Termux randomizes it on each launch)
    // - IP address CANNOT be used (changes with network)
    // - SSH public key IS PERSISTENT and uniquely identifies a device
    // Without a valid SSH server public key, the device cannot be uniquely identified
    // and should NOT announce itself (as it cannot accept SSH connections anyway).
    // Get SSH server PUBLIC KEY (full key, not fingerprint) - this is the UNIQUE identifier for this device
    // Returns None if no SSH server is installed/configured (cached after the first detection)
    // NOTE: We use get_ssh_server_public_key() NOT get_ssh_server_fingerprint()
    // because the beacon format expects the full public key, not the fingerprint.
    let local_public_key = match local_public_key() {
        Some(key) => key,
        None => {
            // No SSH server public key found - device cannot accept SSH connections
            // and cannot be uniquely identified - do NOT announce
            eprintln!(
                "WARNING: No SSH server host key found. This device will NOT announce itself."
            );
            eprintln!(
                "         Other devices can still discover and connect to this device if they have its IP."
            );
            eprintln!(
                "         To fix: Install and configure an SSH server (e.g., 'pkg install openssh' in Termux)."
            );
            SshPublicKey::from("") // Empty key signals "do not announce"
        }
    };

    let local_ip = my_ip();
    // The local device may have renamed itself (key 'n' on the localhost
    // row): its name in the shared configuration is resolved by SSH key,
    // never assumed to be the hostname. The beacon announces this name, so
    // the rename is what peers see too.
    let local_name = resolve_local_name(&conf.devices);

    // --- Continuous interactive mode ---

    // Create channel for beacon notifications
    let (tx, rx) = mpsc::channel::<BeaconDevice>();

    // Flag to signal threads to stop
    let running = Arc::new(AtomicBool::new(true));
    let running_listener = running.clone();
    let running_announcer = running.clone();

    // SSH port this device's server listens on: an explicit port in our own
    // device config (set with the TUI 'p' editor on the localhost row) is the
    // manual override and wins; otherwise detect the sshd listen port
    // (Termux sshd listens on 8022 by default, not 22).
    let local_device = conf.devices.iter().find(|m| m.name.as_str() == local_name);
    let local_ssh_port = match local_device {
        Some(m) if m.port_explicit => m.port,
        _ => crate::ssh::port::detect_local_sshd_port(),
    };

    // Start beacon listener in background (always listen for other devices)
    // Signature verification, beacon age check and IP consistency check are
    // performed inside listen_beacons_continuous; only valid beacons reach the queue.
    let listen_thread = start_beacon_listener(
        conf.udp_port,
        running_listener,
        tx.clone(),
        local_public_key.clone(),
    );

    // Start beacon announcer in background - only if we have a valid SSH server key
    // Without a server key, announcing is pointless as we cannot be contacted via SSH
    let announce_thread = if !local_public_key.is_empty() {
        // Load or generate signing key
        match crate::signing::initialize_signing_keys() {
            Ok((signing_key, _)) => {
                let ip_for_announcer = local_ip.clone().unwrap_or_else(|| "0.0.0.0".to_string());
                let identity = BeaconIdentity {
                    name: local_name.clone(),
                    ssh_public_key: local_public_key.clone(),
                    ip: ip_for_announcer,
                    ssh_port: local_ssh_port,
                    signing_key,
                };
                Some(start_beacon_announcer(
                    identity,
                    conf.udp_port,
                    conf.wait_secs,
                    running_announcer,
                ))
            }
            Err(e) => {
                eprintln!("WARNING: Cannot initialize signing keys: {}", e);
                None
            }
        }
    } else {
        // No announcement thread - device has no SSH server
        eprintln!("INFO: Not announcing - no SSH server host key detected.");
        None
    };

    // Run the interactive loop until the user quits (or the listener dies).
    let new_count = interactive::run(
        &interactive::Context {
            home: &home,
            ssh_config: &ssh_config,
            dry_run,
            local_public_key: &local_public_key,
            cli_mode,
            local_name: &local_name,
            local_ip: local_ip.as_deref(),
            local_port: local_ssh_port,
        },
        conf.udp_port,
        &rx,
    );

    // Clean up threads
    println!("Waiting for beacon threads to stop...");
    drop(tx);
    running.store(false, Ordering::Relaxed);

    // Wait for threads with timeout
    let timeout = Duration::from_secs(2);
    join_with_timeout(listen_thread, "Listener", timeout);

    // Only join announce thread if it exists (it won't exist if we have no SSH server key)
    if let Some(thread) = announce_thread {
        join_with_timeout(thread, "Announcer", timeout);
    }

    println!("Done.");

    // Only devices added this run are tracked; detecting updates or missing
    // devices would require periodic scans the continuous mode does not do.
    println!("\n== {} new device(s) added ==", new_count);
}

/// Start beacon listener thread - continuous mode with short timeout.
/// Delegates to listen_beacons_continuous, which verifies each beacon's
/// signature, age and IP consistency before forwarding it.
fn start_beacon_listener(
    port: u16,
    running: Arc<AtomicBool>,
    sender: mpsc::Sender<BeaconDevice>,
    local_ssh_public_key: SshPublicKey,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        listen_beacons_continuous(port, sender, local_ssh_public_key, running);
    })
}

/// Start beacon announcer thread
fn start_beacon_announcer(
    identity: BeaconIdentity,
    port: u16,
    secs: u64,
    running: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    let interfaces = get_local_interfaces();
    thread::spawn(move || {
        while running.load(Ordering::Relaxed) {
            announce_beacon(&identity, port, secs, &interfaces, Some(&running));
            std::thread::sleep(Duration::from_secs(2));
        }
    })
}

/// Wait for a thread to finish, at most `timeout`.
/// Warns if the thread is still running when the timeout expires; the thread
/// is then left to finish on its own (the process exits when main returns).
fn join_with_timeout(handle: thread::JoinHandle<()>, name: &str, timeout: Duration) {
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let _waiter = thread::spawn(move || {
        let _ = handle.join();
        let _ = done_tx.send(());
    });
    if done_rx.recv_timeout(timeout).is_err() {
        eprintln!(
            "  {} thread did not stop within {}s",
            name,
            timeout.as_secs()
        );
    }
}
