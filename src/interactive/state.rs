//! Interactive mode: regroup's main loop.
//!
//! Listens for verified beacons (forwarded by the listener thread through a
//! channel) and for user input (read by the ui module), and manages the
//! pending-device queue, the new-signing-key super-state and the rename
//! prompt. All decisions that affect what is written to disk live here.
//!
//! General messages go through `ui::log` (activity pane of the full-screen
//! interface, stdout in plain mode); messages about one device go through
//! `ui::log_device`, which the full-screen ui shows as an animated status on
//! the device's row. The current question stays visible as the bottom block
//! at all times.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use crate::cli::{NameConflict,
    add_device_to_config, add_local_device_to_config, device_name_taken, die, find_name_conflicts,
    remove_device, remove_local_device_from_config, remove_local_traces, rename_local_device,
    rename_peer_ssh_block, setup_cd, shell_rc_file, sync_git, SyncScope, trust_new_signing_key,
    unique_device_name, update_device_ssh_block, usage,
    wipe as wipe_config,
};
use crate::config::{device_file_path, root_config_dir, DEVICES_DIR, DEVICE_FILE, GIT_DIR, Device, GlobalSettings, load_config};
use crate::config::settings::{load_global_settings, save_global_settings};
use crate::config::users::load_device_users_merged;
use crate::discovery::beacon::BeaconDevice;
use crate::ssh::keys::{SigningPublicKeyB64, SshPublicKey};
use crate::ssh::public_key;
use crate::ui::{self, Action, Level, Question};
use crate::ui::types::{ActivePane, DeviceSection, Navigation, SigningKeyState, UiDevice, UiUser, UserStatus};

/// How long each loop iteration waits for user input before checking the
/// beacon channel again.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Format name conflicts into a human-readable message
fn format_name_conflicts(conflicts: &[NameConflict]) -> String {
    if conflicts.is_empty() {
        return "already in use".to_string();
    }
    
    let messages: Vec<String> = conflicts
        .iter()
        .map(|conflict| {
            match conflict {
                NameConflict::RegroupDevice { device_name } => {
                    format!("a device named '{}' already exists in regroup", device_name)
                }
                NameConflict::DeviceFileOnDisk => {
                    "a device file already exists on disk".to_string()
                }
                NameConflict::SshConfigBlock => {
                    "the name is already in ~/.ssh/config".to_string()
                }
            }
        })
        .collect();
    
    if messages.len() == 1 {
        messages[0].clone()
    } else {
        format!("{}", messages.join(", "))
    }
}

/// Whether `d` is the local device (the one regroup runs on), identified
/// by SSH public key — the unique device identifier — or by name.
fn is_local_device(ctx: &Context, d: &Device) -> bool {
    &d.ssh_public_key == ctx.local_public_key || d.name.as_str() == ctx.local_name
}

/// Per-run context shared by every branch of the interactive loop.
pub struct Context<'a> {
    pub home: &'a str,
    pub ssh_config: &'a Path,
    pub dry_run: bool,
    /// This device's SSH server public key: its unique identifier.
    pub local_public_key: &'a SshPublicKey,
    /// Force CLI mode (--cli): disable TUI and show all subprocess output.
    pub cli_mode: bool,
    /// This device's hostname, for the identity line and its Devices row.
    pub local_name: &'a str,
    /// This device's IP, for the identity line and its Devices row.
    pub local_ip: Option<&'a str>,
    /// This device's SSH port, for its Devices row.
    pub local_port: u16,
}

/// Which config text-input question is pending: the settings editor's
/// two steps (key 'p' on the main menu) or the local port editor (key
/// 'p' on the localhost row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfigInput {
    UdpPort,
    WaitSecs,
    LocalPort,
}

/// A row of the Devices pane, identified for selection: the local
/// device, an added device by name, a detected device by SSH public key.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DeviceRow {
    Local,
    Added(String),
    Detected(SshPublicKey),
}

impl DeviceRow {
    /// Whether this row reference still points at `d` in the Devices pane.
    fn matches(&self, d: &UiDevice) -> bool {
        match self {
            DeviceRow::Local => d.section == DeviceSection::Local,
            DeviceRow::Added(name) => d.section == DeviceSection::Added && &d.name == name,
            DeviceRow::Detected(key) => d.section == DeviceSection::Detected && d.key == key.as_str(),
        }
    }
}

/// Run the interactive loop until the user quits or the listener thread dies.
///
/// `beacons` carries devices announced by other devices (already
/// signature-verified and age-checked by the listener). Returns the number
/// of devices accepted this run.
pub fn run(ctx: &Context, udp_port: u16, beacons: &Receiver<BeaconDevice>) -> usize {
    let mut tui = ui::Ui::start(ctx.cli_mode);
    let mut state = InteractiveState::new(ctx);
    ui::log(&format!("Listening for devices on UDP port {udp_port}..."));
    // Identity line: through ui::log so the full-screen ui shows it
    // in the activity pane instead of losing it to the alternate screen.
    let who = format!(
        "{} / {}",
        ctx.local_name,
        ctx.local_ip.unwrap_or("unknown IP")
    );
    if ctx.local_public_key.is_empty() {
        ui::log(&format!(
            "  - this device: {who} (NO SSH SERVER - not announcing)"
        ));
    } else {
        let key = ctx.local_public_key.as_str();
        ui::log(&format!(
            "  - this device: {who} (SSH key: {})",
            &key[..16.min(key.len())]
        ));
    }

    loop {
        // Check for new beacons from the listener. A beacon that was fully
        // handled (filtered out, known device, new-signing-key mark) skips
        // input processing for this iteration, like the `continue` it replaces.
        match beacons.try_recv() {
            Ok(device) => {
                if state.handle_beacon(ctx, device) {
                    continue;
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }

        if let Some(action) = tui.poll_action(POLL_INTERVAL)
            && state.handle_action(ctx, &mut tui, action)
        {
            break;
        }

        // Sync navigation state from TtyUi back to state (navigation keys
        // update the TtyUi directly and return no action)
        if let Some(nav) = tui.navigation() {
            if nav != state.navigation {
                state.navigation = nav;
                state.active_pane = nav.active_pane();
            }
        }

        // The display always reflects the state after processing.
        let plain = !matches!(tui, ui::Ui::Tty(_));
        tui.set_question(state.current_question(ctx, plain));
        let devices = state.devices_view(ctx);

        // Initialize the selection if not set: the local device row.
        if state.device_selected.is_none() && !devices.is_empty() {
            state.device_selected = Some(DeviceRow::Local);
        }

        // The Users panel follows the device selected in the Devices panel
        // (local or added). It only exists while the Devices (or Users)
        // pane is on screen.
        let users = if matches!(state.active_pane, ActivePane::Devices(_) | ActivePane::Users(_)) {
            state.users_view(ctx)
        } else {
            Vec::new()
        };
        // A user is selected only while the Users pane is active (the
        // selection is refined by navigating into the sub-panel); leaving
        // the sub-panel drops it. Entering it selects the first user
        // automatically — same behavior as the device panels. A selection
        // that no longer exists (device changed or deleted, temporary user
        // removed) is dropped the same way.
        if !matches!(state.active_pane, ActivePane::Users(_)) {
            state.users_selected = None;
        } else {
            if state
                .users_selected
                .as_deref()
                .is_some_and(|name| !users.iter().any(|u| u.name == name))
            {
                state.users_selected = None;
            }
            if state.users_selected.is_none() && !users.is_empty() {
                state.users_selected = Some(users[0].name.clone());
            }
            state.active_pane = ActivePane::users();
        }
        let users_selected = state
            .users_selected
            .as_ref()
            .and_then(|name| users.iter().position(|u| &u.name == name));
        
        let selected = state
            .device_selected
            .as_ref()
            .and_then(|row| devices.iter().position(|d| row.matches(d)));
        let delete_selected = state
            .delete_selection
            .as_ref()
            .and_then(|name| {
                devices
                    .iter()
                    .position(|d| d.section == DeviceSection::Added && &d.name == name)
            });

        // When the Devices pane is not active, its selection must be
        // empty. In the Users pane the parent device row stays selected
        // while the selection is refined on one of its users.
        let selected = match state.active_pane {
            ActivePane::Devices(_) | ActivePane::Users(_) => selected,
            _ => None,
        };

        tui.set_devices(devices);
        tui.set_devices_selected(selected);
        tui.set_delete_selected(delete_selected);
        tui.set_users(users, users_selected);
        tui.set_active_pane(state.active_pane);
        tui.set_navigation(state.navigation);
        tui.draw();
    }

    // Closing marker of the TUI session, so the CLI-visible stream shows
    // where the full-screen session ends (the opening `CLI -> TUI (start)`
    // marker is logged in `Ui::start`). Logged after the last draw, so the
    // event is still in the channel when `tui` drops: `TtyUi::drop`
    // restores the terminal and then prints the remaining stream to stdout,
    // which makes this marker the last line in the CLI as well as an entry
    // in the Logs pane stream. Plain mode has no screen switch: no marker.
    if matches!(tui, ui::Ui::Tty(_)) {
        ui::log(&format!("TUI -> CLI ({})", state.exit_label));
    }
    state.new_count
}

/// All mutable state of the interactive loop.
pub struct InteractiveState {
    /// SSH public keys of accepted devices.
    known_keys: HashSet<SshPublicKey>,
    /// Device info by SSH public key for known devices.
    key_to_device: HashMap<SshPublicKey, Device>,
    /// Pinned Ed25519 signing keys (feature D): devices are keyed by their
    /// SSH public key, and their beacons must be signed with the signing key
    /// pinned at first acceptance. A different key means reinstall (ask the
    /// user) or spoofing (reject).
    pinned_signing_keys: HashMap<SshPublicKey, SigningPublicKeyB64>,
    /// Signing keys the user explicitly refused (rotation declined).
    rejected_signing_keys: HashSet<(SshPublicKey, SigningPublicKeyB64)>,
    /// Added devices presenting a new, not-yet-trusted signing key
    /// (reinstall or spoofing), by SSH public key → the presented key.
    /// Their rows fall under the `── new signing key ──` super-state group
    /// of the Devices pane — shown passively, never as a blocking
    /// question; the user trusts (`t`) or rejects (`n`) from the row.
    new_signing_keys: HashMap<SshPublicKey, SigningPublicKeyB64>,
    /// Queue for pending devices to confirm.
    pending_devices: VecDeque<BeaconDevice>,
    /// Pending devices by public key, to prevent duplicates.
    pending_keys: HashSet<SshPublicKey>,
    /// SHA256 fingerprint of each pending device's SSH public key,
    /// computed when its beacon was queued: shown for explicit
    /// confirmation before the device is trusted and written to the
    /// config (no silent acceptance of the presented key).
    pending_fingerprints: HashMap<SshPublicKey, String>,
    /// Detected device whose SSH key fingerprint confirmation is armed
    /// (key 'a' on its detected row in the full-screen ui): it stays in
    /// the pending queue until the confirm question's 'y' (Action::Add)
    /// or 'n' (Action::Ignore).
    confirm_add: Option<SshPublicKey>,
    /// Which pane is currently active in the UI.
    active_pane: ActivePane,
    /// Navigation state: focus + depth in the context hierarchy.
    navigation: Navigation,
    /// Row selected in the Devices panel (full-screen ui): the local
    /// device, an added device (by name) or a detected device (by key).
    device_selected: Option<DeviceRow>,
    /// Last known IP for known devices, to avoid redundant notifications.
    known_ip: HashMap<SshPublicKey, String>,
    /// Devices the user rejected, to avoid re-asking.
    rejected_keys: HashSet<SshPublicKey>,
    /// Device waiting for the user to pick a new name, plus the suggested
    /// name. Set when the user accepts a device whose name is already taken;
    /// the ui then asks for the new name. Only reachable in interactive
    /// mode: dry run never adds devices.
    rename_state: Option<(BeaconDevice, String)>,
    /// The local device waits for the user to type its new name (key 'n' on
    /// the localhost row), plus the suggested name. Only the local device
    /// may be renamed — a device only writes inside its own
    /// `devices/<name>/` directory.
    local_rename: Option<String>,
    /// Device selected in delete mode (key 'd'), by name. None = not in
    /// delete mode.
    delete_selection: Option<String>,
    /// Wipe confirmation is pending (key 'w'): the ui asks for a final
    /// confirm before the whole configuration is deleted.
    wipe_pending: bool,
    /// Setup-cd confirmation is pending (key 'c'): the ui asks for a final
    /// confirm before the 'regroup-cd' shell function is installed.
    setup_cd_pending: bool,
    /// Temporary user per device (device name → user name), added this
    /// run from the Users panel. Persisted at
    /// `tmp/devices/<name>/users/<user>.json` (never committed or synced,
    /// purged once the device declares the same user in git/); this
    /// in-memory map is the session cache. Its purpose is to build the
    /// git remote URL (and thus allow a sync) until the device's declared
    /// users arrive through that sync.
    temp_users: HashMap<String, String>,
    /// User selected in the Users panel, by name.
    users_selected: Option<String>,
    /// Device waiting for the user to type a temporary user name.
    temp_user_pending: Option<String>,
    /// (device, user) waiting for the "install an SSH key?" answer that
    /// closes the standard add-user flow: 'y' runs the remote
    /// `receive-install-key`, 'n' the remote `receive-add-local` (XOR),
    /// then a device-scoped git sync.
    install_key_pending: Option<(String, String)>,
    /// Which config text-input question is pending (None = none): the
    /// settings editor (udp_port, then wait_secs) or the local port
    /// editor.
    config_input: Option<ConfigInput>,
    /// The udp_port chosen in the settings editor's first step
    /// (None = keep the current value).
    pending_udp_port: Option<u16>,
    /// Devices accepted this run.
    new_count: usize,
    /// Label of the closing `TUI -> CLI (...)` marker: "quit" normally,
    /// "wipe" when the session ends by wiping the configuration.
    exit_label: &'static str,
}

impl InteractiveState {
    fn new(ctx: &Context) -> Self {
        let mut state = Self {
            known_keys: HashSet::new(),
            key_to_device: HashMap::new(),
            pinned_signing_keys: HashMap::new(),
            rejected_signing_keys: HashSet::new(),
            new_signing_keys: HashMap::new(),
            pending_devices: VecDeque::new(),
            pending_keys: HashSet::new(),
            pending_fingerprints: HashMap::new(),
            confirm_add: None,
            active_pane: ActivePane::main_menu(),
            navigation: Navigation::overview(),
            device_selected: None,
            known_ip: HashMap::new(),
            rejected_keys: HashSet::new(),
            rename_state: None,
            local_rename: None,
            delete_selection: None,
            wipe_pending: false,
            setup_cd_pending: false,
            temp_users: HashMap::new(),
            users_selected: None,
            temp_user_pending: None,
            install_key_pending: None,
            config_input: None,
            pending_udp_port: None,
            new_count: 0,
            exit_label: "quit",
        };
        state.reload(ctx);
        state
    }

    /// Rebuild the lookup maps from the device files on disk (e.g. after a
    /// git sync pulled new device files).
    ///
    /// Devices that disappeared from the repository were removed on
    /// another device: their local traces (~/.ssh/config block, git remote,
    /// last known_hosts IP) are cleaned up so the deletion propagates.
    fn reload(&mut self, ctx: &Context) {
        let old = std::mem::take(&mut self.key_to_device);
        let conf = load_config();
        // The local device is never an "added" device: it always has its
        // own pinned row in the Devices pane (whether or not its
        // device.json is in the shared configuration — that membership is
        // what the localhost divider's (added|not added) super-state
        // shows), so it must not also appear in the added section.
        let known: Vec<&Device> = conf
            .devices
            .iter()
            .filter(|m| !is_local_device(ctx, m))
            .collect();
        self.known_keys = known.iter().map(|m| m.ssh_public_key.clone()).collect();
        self.key_to_device = known
            .iter()
            .map(|m| (m.ssh_public_key.clone(), (*m).clone()))
            .collect();
        self.pinned_signing_keys = known
            .iter()
            .map(|m| (m.ssh_public_key.clone(), m.signing_public_key.clone()))
            .collect();
        // Devices that disappeared from the repository are gone: drop
        // their new-signing-key super-state too.
        self.new_signing_keys
            .retain(|k, _| self.known_keys.contains(k));
        self.rejected_signing_keys
            .retain(|(k, _)| self.known_keys.contains(k));
        for (key, device) in &old {
            if !self.key_to_device.contains_key(key) {
                let last_ip = self.known_ip.get(key).cloned();
                remove_local_traces(ctx.home, ctx.ssh_config, device, last_ip.as_deref());
                ui::log(&format!(
                    "  - {} was removed from the configuration (synced) — local traces cleaned",
                    device.name
                ));
                self.known_ip.remove(key);
            }
        }
        // Devices that renamed themselves on another device: rename their
        // ~/.ssh/config Host block too — the beacon path may have missed it
        // (peer offline while announcing).
        let renamed = self.synced_renames(&old, &root_config_dir(ctx.home));
        for (key, old_name, new_name) in renamed {
            self.rename_known_device(ctx, &key, &old_name, &new_name);
        }
    }

    /// Same SSH key under a different name in the freshly loaded device
    /// files compared to `old`: the peer renamed itself and the rename
    /// arrived through the git layer. Only counted when the rename really
    /// is in the git layer (old directory gone, new one present), so an
    /// in-memory name that merely got ahead of the disk (beacon seen, the
    /// sync did not pull the rename) is not reverted.
    fn synced_renames(
        &self,
        old: &HashMap<SshPublicKey, Device>,
        root: &Path,
    ) -> Vec<(SshPublicKey, String, String)> {
        self.key_to_device
            .iter()
            .filter_map(|(key, device)| {
                let old_device = old.get(key)?;
                (old_device.name.as_str() != device.name.as_str()).then(|| {
                    (
                        key.clone(),
                        old_device.name.as_str().to_string(),
                        device.name.as_str().to_string(),
                    )
                })
            })
            .filter(|(_, old_name, new_name)| {
                !crate::config::proxy::in_git(
                    root,
                    &format!("{DEVICES_DIR}/{old_name}/{DEVICE_FILE}"),
                ) && crate::config::proxy::in_git(
                    root,
                    &format!("{DEVICES_DIR}/{new_name}/{DEVICE_FILE}"),
                )
            })
            .collect()
    }

    /// A known device announced a different name under the same SSH key —
    /// it renamed itself (beacon now, devices/<new>/device.json on the next
    /// sync). Rename its `Host <old>` block in ~/.ssh/config via
    /// [`rename_peer_ssh_block`] (the block body is preserved) and update
    /// the in-memory record, so the row shows the new name, later beacons
    /// do not re-trigger the rename, and an IP update in the same beacon
    /// rewrites the block under the new name.
    fn rename_known_device(
        &mut self,
        ctx: &Context,
        key: &SshPublicKey,
        old_name: &str,
        new_name: &str,
    ) {
        // The name must be usable as a Host pattern before it goes anywhere
        // near ~/.ssh/config (whitespace would split into several patterns).
        if !crate::config::valid_device_name(new_name) {
            ui::log_device(
                key,
                old_name,
                Level::Warning,
                "invalid announced name — Host block left unchanged",
                Some(&format!(
                    "[~] Known device {old_name} announces the invalid name '{new_name}' — the ~/.ssh/config Host {old_name} block is left unchanged"
                )),
            );
            return;
        }
        // In-memory first: beacons repeat every 2 s, the rename must not be
        // re-applied (or re-logged) on every one of them.
        if let Some(device) = self.key_to_device.get_mut(key)
            && let Some(name) = crate::config::DeviceName::new(new_name.to_string())
        {
            device.name = name;
        }
        if ctx.dry_run {
            ui::log(&format!(
                "  - (dry run - {old_name} renamed itself to {new_name}: would rename the ~/.ssh/config Host block)"
            ));
            return;
        }
        if rename_peer_ssh_block(ctx.ssh_config, old_name, new_name) {
            ui::log_device(
                key,
                new_name,
                Level::Success,
                "renamed — ~/.ssh/config Host block updated",
                Some(&format!(
                    "[~] Known device renamed: {old_name} -> {new_name} — the ~/.ssh/config Host block was renamed (block body preserved), so `ssh {new_name}` works"
                )),
            );
        }
    }

    /// The super-state of an added device's signing key: `Rejected` when
    /// the user refused the presented key, `New` when it presents a key
    /// different from the pinned one, `Pinned` otherwise.
    fn signing_key_state(&self, key: &SshPublicKey) -> SigningKeyState {
        match self.new_signing_keys.get(key) {
            Some(presented)
                if self
                    .rejected_signing_keys
                    .contains(&(key.clone(), presented.clone())) =>
            {
                SigningKeyState::Rejected
            }
            Some(_) => SigningKeyState::New,
            None => SigningKeyState::Pinned,
        }
    }

    /// The question to display, derived from the current state. Dry run
    /// never asks anything: pending devices are only logged. In plain mode
    /// the pending queue is asked one device at a time; the full-screen ui
    /// adds devices from the Devices panel instead. A new signing key is
    /// never a question: it is the `── new signing key ──` super-state of
    /// the Devices pane, acted on from the row (`t`/`n`).
    fn current_question(&self, ctx: &Context, plain: bool) -> Question {
        if self.wipe_pending {
            Question::wipe(self.key_to_device.len())
        } else if self.setup_cd_pending {
            Question::setup_cd(
                shell_rc_file(ctx.home)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            )
        } else if let Some(name) = &self.delete_selection {
            Question::delete(name.clone())
        } else if let Some((device, suggested)) = &self.rename_state {
            Question::rename(device.name.clone(), suggested.clone())
        } else if let Some(suggested) = &self.local_rename {
            // This device is being renamed (key 'n' on the localhost row —
            // the shared name, not a machine-local change): the question
            // shows the current name and the suggestion.
            Question::rename(ctx.local_name.to_string(), suggested.clone())
        } else if let Some(device) = self.confirm_add_device() {
            Question::confirm_device_key(
                device.name.clone(),
                device.ip.clone(),
                self.fingerprint_of(&device.ssh_public_key),
            )
        } else if let Some(device) = &self.temp_user_pending {
            Question::add_temp_user(device.clone())
        } else if let Some((device, user)) = &self.install_key_pending {
            Question::install_key(device.clone(), user.clone())
        } else if let Some(input) = self.config_input {
            // The config text-input questions carry the current value,
            // shown in the prompt (empty answer = keep it).
            match input {
                ConfigInput::UdpPort => {
                    let current = load_global_settings(&root_config_dir(ctx.home)).udp_port;
                    Question::set_udp_port(current.to_string())
                }
                ConfigInput::WaitSecs => {
                    let current = load_global_settings(&root_config_dir(ctx.home)).wait_secs;
                    Question::set_wait_secs(current.to_string())
                }
                ConfigInput::LocalPort => Question::set_local_port(ctx.local_port.to_string()),
            }
        } else if plain
            && !ctx.dry_run
            && let Some(device) = self.pending_devices.front()
        {
            Question::add_device(
                device.name.clone(),
                device.ip.clone(),
                self.fingerprint_of(&device.ssh_public_key),
            )
        } else {
            Question::idle()
        }
    }

    /// The pending device whose fingerprint confirmation is armed, when
    /// it is still in the pending queue.
    fn confirm_add_device(&self) -> Option<&BeaconDevice> {
        let key = self.confirm_add.as_ref()?;
        self.pending_devices
            .iter()
            .find(|d| &d.ssh_public_key == key)
    }

    /// The fingerprint shown for `key`'s confirmation: computed when the
    /// beacon was queued, falling back to the key preview.
    fn fingerprint_of(&self, key: &SshPublicKey) -> String {
        self.pending_fingerprints
            .get(key)
            .cloned()
            .unwrap_or_else(|| crate::interactive::utils::key_preview(key))
    }

    /// The rows of the Devices pane, in display order: the local device
    /// first, then the added devices (name order), then the detected
    /// devices (name order).
    fn ordered_rows(&self) -> Vec<DeviceRow> {
        let mut rows = vec![DeviceRow::Local];
        let mut added: Vec<String> = self
            .key_to_device
            .values()
            .map(|m| m.name.as_str().to_string())
            .collect();
        added.sort();
        added.dedup();
        rows.extend(added.into_iter().map(DeviceRow::Added));
        let mut detected: Vec<&BeaconDevice> = self.pending_devices.iter().collect();
        detected.sort_by(|a, b| a.name.cmp(&b.name));
        rows.extend(
            detected
                .into_iter()
                .map(|d| DeviceRow::Detected(d.ssh_public_key.clone())),
        );
        rows
    }

    /// The rows of the Devices pane, in display order: the local device
    /// first, then the added devices (known, with their last known IP,
    /// sorted by name), then the detected devices (waiting for a
    /// decision, sorted by name). The pane shows them as one list, each
    /// section under its divider row (localhost / added / detected).
    fn devices_view(&self, ctx: &Context) -> Vec<UiDevice> {
        let root = root_config_dir(ctx.home);
        // The local row's super-state: is the local device in the shared
        // configuration (its device.json present in the git layer)?
        let local_in_config = crate::config::proxy::in_git(
            &root,
            &format!(
                "{}/{}/{}",
                crate::config::DEVICES_DIR,
                ctx.local_name,
                crate::config::DEVICE_FILE
            ),
        );
        let mut devices = Vec::new();
        devices.push(UiDevice {
            key: ctx.local_public_key.as_str().to_string(),
            name: ctx.local_name.to_string(),
            ip: ctx.local_ip.map(|s| s.to_string()),
            port: ctx.local_port,
            section: DeviceSection::Local,
            in_shared_config: local_in_config,
            signing_key: SigningKeyState::Pinned,
        });
        let mut added: Vec<&Device> = self.key_to_device.values().collect();
        // The new-signing-key super-state group comes first (rendered
        // under its own `── new signing key ──` divider), then the plain
        // added rows; name order within each group.
        added.sort_by(|a, b| {
            (self.signing_key_state(&b.ssh_public_key) != SigningKeyState::Pinned)
                .cmp(&(self.signing_key_state(&a.ssh_public_key) != SigningKeyState::Pinned))
                .then_with(|| a.name.as_str().cmp(b.name.as_str()))
        });
        devices.extend(added.iter().map(|m| UiDevice {
            key: m.ssh_public_key.as_str().to_string(),
            name: m.name.as_str().to_string(),
            ip: self.known_ip.get(&m.ssh_public_key).cloned(),
            port: m.port,
            section: DeviceSection::Added,
            in_shared_config: true,
            signing_key: self.signing_key_state(&m.ssh_public_key),
        }));
        let mut detected: Vec<&BeaconDevice> = self.pending_devices.iter().collect();
        detected.sort_by(|a, b| a.name.cmp(&b.name));
        devices.extend(detected.iter().map(|d| UiDevice {
            key: d.ssh_public_key.as_str().to_string(),
            name: d.name.clone(),
            ip: Some(d.ip.clone()),
            port: d.port,
            section: DeviceSection::Detected,
            in_shared_config: false,
            signing_key: SigningKeyState::Pinned,
        }));
        devices
    }

    /// Handle one announced device.
    ///
    /// Returns true when the beacon was fully handled and input processing
    /// must be skipped for this loop iteration (the `continue` of the
    /// original loop).
    fn handle_beacon(&mut self, ctx: &Context, device: BeaconDevice) -> bool {
        // IMPORTANT: Filter out self-detection using SSH public key only.
        // The SSH public key is the unique identifier for a device.
        // We cannot use hostname (Termux changes it) or IP (network changes).
        if device.ssh_public_key == *ctx.local_public_key {
            return true;
        }

        // Every announcement from another device pulses its row, so the
        // user sees the app receiving — including silent beacons from known
        // devices with an unchanged IP.
        ui::pulse_device(&device.ssh_public_key);

        // Signing key pinning: a beacon from a known device must be
        // signed with the key pinned when it was accepted.
        if let Some(pinned) = self.pinned_signing_keys.get(&device.ssh_public_key)
            && pinned.as_str() != device.signing_public_key.as_str()
        {
            // Either the device was reinstalled (regroup regenerated its
            // signing keys) or this is spoofing. The device falls under
            // the `── new signing key ──` super-state group of the
            // Devices pane — passively, never as a blocking question; its
            // beacons are ignored until the user trusts (`t`) or rejects
            // (`n`) the new key from its row.
            if ctx.dry_run {
                ui::log(&format!(
                    "[DRY RUN] {} announces with a NEW signing key — would mark its row in the Devices pane",
                    device.name
                ));
            } else {
                let already_marked = self
                    .new_signing_keys
                    .get(&device.ssh_public_key)
                    .is_some_and(|k| k.as_str() == device.signing_public_key.as_str());
                if !already_marked {
                    ui::log_device(
                        &device.ssh_public_key,
                        &device.name,
                        Level::Warning,
                        "NEW signing key — reinstall or spoofing?",
                        Some(&format!(
                            "[!] {} announces with a NEW signing key (expected: {}…, received: {}…)\n    This is expected after a reinstall (regroup regenerates its signing keys).\n    If you do not expect a reinstall, this may be spoofing.\n    The row sits under '── new signing key ──' — trust it with 't' or reject it with 'n' from the Devices pane.",
                            device.name,
                            &pinned.as_str()[..8.min(pinned.as_str().len())],
                            &device.signing_public_key.as_str()
                                [..8.min(device.signing_public_key.as_str().len())]
                        )),
                    );
                }
                self.new_signing_keys.insert(
                    device.ssh_public_key.clone(),
                    device.signing_public_key.clone(),
                );
            }
            return true;
        }

        // Known device?
        if self.known_keys.contains(&device.ssh_public_key) {
            // Peer rename: the same SSH key announcing a different name
            // means the device renamed itself — its beacons carry the new
            // name right away, before the next git sync brings
            // devices/<new>/. Rename its ~/.ssh/config Host block so
            // `ssh <new>` works and no orphan `Host <old>` lingers. Done
            // before the IP check so an IP update in the same beacon
            // rewrites the block under the new name.
            let stored_name = self
                .key_to_device
                .get(&device.ssh_public_key)
                .map(|d| d.name.as_str().to_string());
            if let Some(old_name) = stored_name
                && old_name != device.name
            {
                self.rename_known_device(ctx, &device.ssh_public_key, &old_name, &device.name);
            }
            // Check if IP changed before notifying
            if let Some(last_ip) = self.known_ip.get(&device.ssh_public_key)
                && last_ip == &device.ip
            {
                return true; // IP unchanged, skip silently
            }
            // Known device with new IP: verify the host key at the new IP
            // before trusting it, then update SSH config and known_hosts.
            // A mismatch means the announced IP does not serve this
            // device's key (spoofing/MITM): keep the last verified IP.
            if let Some(stored_device) = self.key_to_device.get(&device.ssh_public_key)
                && !ctx.dry_run
            {
                let verified = match public_key::compute_fingerprint_from_public_key(
                    stored_device.ssh_public_key.as_str(),
                ) {
                    Some(expected) => match public_key::verify_and_add_to_known_hosts(
                        &device.ip,
                        stored_device.port,
                        &expected,
                    ) {
                        public_key::HostKeyVerification::Success => true,
                        public_key::HostKeyVerification::HostUnreachable => {
                            ui::log_device(
                                &stored_device.ssh_public_key,
                                stored_device.name.as_str(),
                                Level::Warning,
                                "unreachable — keeping last verified IP",
                                Some(&format!(
                                    "[~] Known device: {} at {} — unreachable, keeping last verified IP",
                                    stored_device.name.as_str(), device.ip
                                )),
                            );
                            false
                        }
                        public_key::HostKeyVerification::WriteError => {
                            // Verification passed; only the known_hosts write failed
                            ui::log_device(
                                &stored_device.ssh_public_key,
                                stored_device.name.as_str(),
                                Level::Warning,
                                "verified, but known_hosts write failed",
                                Some(&format!(
                                    "WARNING: could not write {} to ~/.ssh/known_hosts",
                                    stored_device.name.as_str()
                                )),
                            );
                            true
                        }
                        public_key::HostKeyVerification::FingerprintMismatch {
                            expected,
                            actual,
                        } => {
                            ui::log_device(
                                &stored_device.ssh_public_key,
                                stored_device.name.as_str(),
                                Level::Security,
                                "host key MISMATCH — possible spoofing/MITM",
                                Some(&format!(
                                    "[!] SECURITY: {} announces IP {} but serves a DIFFERENT host key — possible spoofing/MITM. SSH config NOT updated.\n    expected fingerprint: {}\n    actual fingerprint:   {}",
                                    stored_device.name.as_str(), device.ip, expected, actual
                                )),
                            );
                            false
                        }
                    },
                    None => {
                        ui::log_device(
                            &device.ssh_public_key,
                            device.name.as_str(),
                            Level::Warning,
                            "cannot compute fingerprint — keeping last verified IP",
                            Some(&format!(
                                "WARNING: cannot compute fingerprint of {}'s host key — keeping last verified IP",
                                device.name.as_str()
                            )),
                        );
                        false
                    }
                };
                if verified {
                    let old_ip = self.known_ip.get(&device.ssh_public_key).cloned();
                    // Credential-aware rewrite: the block keeps the
                    // User/IdentityFile lines of the local user's outgoing
                    // connections to this device.
                    let _ = update_device_ssh_block(
                        ctx.home,
                        ctx.ssh_config,
                        stored_device.name.as_str(),
                        &device.ip,
                        &stored_device,
                    );
                    // Clean the known_hosts entries of the old IP so stale
                    // addresses do not linger — unless another known device
                    // has taken it over in the meantime.
                    if let Some(old_ip) = old_ip
                        && old_ip != device.ip
                        && !self.known_ip.iter().any(|(k, ip)| {
                            k != &device.ssh_public_key && ip == &old_ip
                        })
                        && public_key::remove_known_host(&old_ip) > 0
                    {
                        ui::log_device(
                            &device.ssh_public_key,
                            device.name.as_str(),
                            Level::Info,
                            "cleaned old known_hosts entries",
                            Some(&format!(
                                "  ~ Cleaned old known_hosts entries for {old_ip}"
                            )),
                        );
                    }
                    ui::log_device(
                        &device.ssh_public_key,
                        device.name.as_str(),
                        Level::Success,
                        "IP updated — host key verified",
                        Some(&format!(
                            "[~] Known device: {} at {} (IP updated, host key verified)",
                            device.name.as_str(), device.ip
                        )),
                    );
                }
                // Remember this IP either way, so we do not
                // re-attempt (and re-warn about) the same IP on
                // every beacon.
                self.known_ip
                    .insert(device.ssh_public_key.clone(), device.ip.clone());
            }
            return true; // Don't add to pending queue
        }

        // New device: check for duplicates in pending queue and rejected list
        if self.pending_keys.contains(&device.ssh_public_key)
            || self.rejected_keys.contains(&device.ssh_public_key)
        {
            return false;
        }
        self.pending_keys.insert(device.ssh_public_key.clone());
        // Compute the SSH public key fingerprint once, when the beacon is
        // queued: it is shown to the user for explicit confirmation before
        // the device is trusted and written to the config.
        let fingerprint = public_key::compute_fingerprint_from_public_key(
            device.ssh_public_key.as_str(),
        )
        .map(|f| f.to_string())
        .unwrap_or_else(|| crate::interactive::utils::key_preview(&device.ssh_public_key));
        self.pending_fingerprints
            .insert(device.ssh_public_key.clone(), fingerprint.clone());
        if ctx.dry_run {
            self.new_count += 1;
            ui::log(&format!(
                "[DRY RUN] New device: {} ({}) - key: {} - fingerprint: {}",
                device.name,
                device.ip,
                crate::interactive::utils::key_preview(&device.ssh_public_key),
                fingerprint
            ));
            return false;
        }
        self.pending_devices.push_back(device);
        // Select the new device so it can be added right away — but only
        // while the selection is still on the default local row.
        if matches!(self.device_selected, None | Some(DeviceRow::Local)) {
            self.device_selected = Some(DeviceRow::Detected(
                self.pending_devices.back().unwrap().ssh_public_key.clone(),
            ));
        }
        let added_device = self.pending_devices.back().unwrap();
        ui::log_device(
            &added_device.ssh_public_key,
            added_device.name.as_str(),
            Level::Info,
            "new device detected",
            Some(&format!(
                "[!] New device: {} ({}) - key: {} - fingerprint: {}\n    Verify the fingerprint on the device itself, then 'a' and 'y' to trust it",
                added_device.name.as_str(),
                added_device.ip,
                crate::interactive::utils::key_preview(&added_device.ssh_public_key),
                fingerprint
            )),
        );
        false
    }

    /// Apply a user decision. Returns true when the user asked to quit.
    fn handle_action(&mut self, ctx: &Context, tui: &mut ui::Ui, action: Action) -> bool {
        match action {
            Action::Quit => return true,
            Action::Sync => {
                // Dry run must not modify anything: skip git sync
                if ctx.dry_run {
                    ui::log("  - (dry run - git sync skipped)");
                } else {
                    let scope = self.sync_scope(ctx);
                    tui.with_clean_terminal("git sync", || {
                        sync_git(ctx.home, &self.temp_users, &scope);
                        // A pull may have brought new device configs and
                        // the device-declared users: reload
                        self.reload(ctx);
                    });
                }
            }
            Action::Add => self.accept_selected(ctx),
            Action::AskAdd => self.ask_add_selected(),
            Action::Ignore => self.ignore_selected(),
            Action::AddCurrent => self.accept_front(ctx),
            Action::SkipCurrent => {
                if let Some(device) = self.pending_devices.pop_front() {
                    self.pending_keys.remove(&device.ssh_public_key);
                    if self.confirm_add.as_ref() == Some(&device.ssh_public_key) {
                        self.confirm_add = None;
                    }
                    self.pending_fingerprints.remove(&device.ssh_public_key);
                    // Device rejected, remember to not ask again
                    self.rejected_keys.insert(device.ssh_public_key);
                    ui::log(&format!("  - Skipped {}.", device.name));
                }
                self.after_selection_change();
            }
            Action::TrustKey => self.trust_selected_key(ctx, tui),
            Action::RejectKey => self.reject_selected_key(ctx),
            Action::Rename(name) => {
                // The rename question is shared by two flows: a detected
                // device whose name is taken (rename_state) and this
                // device (local_rename — the shared name; key 'n' on the
                // localhost row).
                if self.rename_state.is_some() {
                    self.rename(ctx, name);
                } else if self.local_rename.is_some() {
                    return self.rename_local(ctx, name);
                }
            }
            Action::SkipRename => {
                if let Some((device, _)) = self.rename_state.take() {
                    ui::log(&format!("  Skipped {}.", device.name));
                }
                if self.local_rename.take().is_some() {
                    ui::log(&format!("  - Rename of {} cancelled.", ctx.local_name));
                }
            }
            Action::RenameLocal => {
                if ctx.dry_run {
                    ui::log("  - (dry run - rename skipped)");
                } else {
                    // Only offered on the localhost row, and only when the
                    // local device is in the shared configuration (there is
                    // a devices/<name>/ directory to rename); check again here
                    // so the action can never fire without it.
                    let root = root_config_dir(ctx.home);
                    let in_config = crate::config::proxy::in_git(
                        &root,
                        &format!(
                            "{}/{}/{}",
                            crate::config::DEVICES_DIR,
                            ctx.local_name,
                            crate::config::DEVICE_FILE
                        ),
                    );
                    if !in_config {
                        ui::log(&format!(
                            "  - {} is not in the shared configuration yet — add it first ('a' on its row)",
                            ctx.local_name
                        ));
                    } else {
                        // Suggest the current name, so an empty answer keeps
                        // it (`rename_local` treats name == local_name as a
                        // no-op). `unique_device_name` cannot be used here:
                        // the current name always counts as taken by the
                        // device itself, so it would suggest `<old>-2`.
                        self.local_rename = Some(ctx.local_name.to_string());
                    }
                }
            }
            Action::DeleteMode => {
                if ctx.dry_run {
                    ui::log("  - (dry run - device removal skipped)");
                } else {
                    // Select the first deletable device, if any.
                    self.move_delete_selection(true);
                }
            }
            Action::DevicesSelectPrev => {
                self.move_device_selection(false);
            }
            Action::DevicesSelectNext => {
                self.move_device_selection(true);
            }
            Action::SelectPrev => {
                if self.delete_selection.is_some() {
                    self.move_delete_selection(false);
                } else {
                    self.move_device_selection(false);
                }
            }
            Action::SelectNext => {
                if self.delete_selection.is_some() {
                    self.move_delete_selection(true);
                } else {
                    self.move_device_selection(true);
                }
            }
            Action::UsersSelectPrev => {
                self.move_users_selection(ctx, false);
            }
            Action::UsersSelectNext => {
                self.move_users_selection(ctx, true);
            }
            Action::AddTempUser => {
                if let Some(name) = self.selected_device(ctx) {
                    self.temp_user_pending = Some(name);
                }
            }
            Action::TempUserName(name) => {
                self.add_temp_user(ctx, name);
            }
            Action::CancelTempUser => {
                self.temp_user_pending = None;
            }
            Action::InstallKeyYes => self.install_key_choice(ctx, tui, true),
            Action::InstallKeyNo => self.install_key_choice(ctx, tui, false),
            Action::RemoveUser => {
                self.remove_user(ctx);
            }
            Action::RevokeIncomingKey => {
                self.revoke_incoming(ctx);
            }
            Action::SetDefaultUser => {
                self.set_default_user(ctx);
            }
            Action::DeleteConfirm => self.delete_selected(ctx),
            Action::DeleteCancel => self.delete_selection = None,
            Action::WipeMode => {
                if ctx.dry_run {
                    ui::log("  - (dry run - wipe skipped)");
                } else {
                    self.wipe_pending = true;
                }
            }
            Action::WipeCancel => self.wipe_pending = false,
            Action::WipeConfirm => {
                self.wipe_pending = false;
                // The session ends right after the wipe, so the closing
                // `TUI -> CLI (...)` marker is labelled "wipe" (and is
                // the last marker before exit), not "quit".
                self.exit_label = "wipe";
                let devices: Vec<Device> = self.key_to_device.values().cloned().collect();
                wipe_config(ctx.home, ctx.ssh_config, &devices);
                // wipe itself leaves known_hosts alone (see its doc
                // comment); the last known IP of each device is recorded
                // only in memory, so clean those entries here, before
                // the process exits.
                for ip in self.known_ip.values() {
                    public_key::remove_known_host(ip);
                }
                ui::log("  - Configuration wiped — quitting.");
                // Wipe then quit: the process exits, so the in-memory
                // state derived from the wiped configuration (device
                // maps, selections, temporary users) needs no cleanup.
                return true;
            }
            Action::SetupCdMode => {
                if ctx.dry_run {
                    ui::log("  - (dry run - setup-cd skipped)");
                } else {
                    self.setup_cd_pending = true;
                }
            }
            Action::SetupCdCancel => self.setup_cd_pending = false,
            Action::SetupCdConfirm => {
                self.setup_cd_pending = false;
                match setup_cd(ctx.home) {
                    Ok(rc) => {
                        let file = rc.file_name().unwrap_or_default().to_string_lossy();
                        ui::log(&format!(
                            "  - 'regroup-cd' installed in ~/{file} — run 'source ~/{file}' \
                             or open a new terminal, then use: regroup-cd"
                        ));
                    }
                    Err(e) => ui::log(&format!("  - could not install 'regroup-cd': {e}")),
                }
            }
            // Plain mode only: the full-screen ui shows its help panel
            // instead, without going through an action.
            Action::Help => usage(),
            Action::InstallKeyToSelected => self.install_key_to_selected(ctx, tui),
            Action::RemoveKeyFromSelected => self.remove_key_from_selected(ctx, tui),
            Action::DeleteSelected => self.delete_selected_device(ctx),
            Action::AddLocalToConfig => {
                if ctx.dry_run {
                    ui::log("  - (dry run - adding the local device to the shared configuration skipped)");
                } else if add_local_device_to_config(ctx.home) {
                    ui::log(&format!(
                        "  - {} added to the shared configuration (device file and current user committed)",
                        ctx.local_name
                    ));
                } else {
                    ui::log(&format!(
                        "  - Could not add {} to the shared configuration — see warnings",
                        ctx.local_name
                    ));
                }
            }
            Action::RemoveLocalFromConfig => {
                if ctx.dry_run {
                    ui::log("  - (dry run - removing the local device from the shared configuration skipped)");
                } else if remove_local_device_from_config(ctx.home) {
                    ui::log(&format!(
                        "  - {} removed from the shared configuration (its directory deleted from the repository; local tmp/ data kept)",
                        ctx.local_name
                    ));
                } else {
                    ui::log(&format!(
                        "  - Could not remove {} from the shared configuration — see warnings",
                        ctx.local_name
                    ));
                }
            }
            Action::EditSettings => {
                if ctx.dry_run {
                    ui::log("  - (dry run - settings editor skipped)");
                } else {
                    self.config_input = Some(ConfigInput::UdpPort);
                }
            }
            Action::SettingsUdpPort(text) => return self.settings_udp_port(ctx, text),
            Action::SettingsWaitSecs(text) => return self.settings_wait_secs(ctx, text),
            Action::EditLocalPort => {
                if ctx.dry_run {
                    ui::log("  - (dry run - port editor skipped)");
                } else {
                    self.config_input = Some(ConfigInput::LocalPort);
                }
            }
            Action::LocalPort(text) => return self.set_local_port(ctx, text),
            Action::CancelConfig => self.config_input = None,
        }
        false
    }

    /// Sorted names of the devices that can be deleted (known ones).
    fn deletable_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .key_to_device
            .values()
            .map(|m| m.name.as_str().to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Move the delete-mode selection (Devices panel) to the next (or
    /// previous when `forward` is false) known device. With no selection,
    /// selects the first one.
    fn move_delete_selection(&mut self, forward: bool) {
        let names = self.deletable_names();
        if names.is_empty() {
            self.delete_selection = None;
            return;
        }
        let pos = names
            .iter()
            .position(|n| Some(n) == self.delete_selection.as_ref());
        let new_pos = match pos {
            Some(p) if forward => (p + 1).min(names.len() - 1),
            Some(p) => p.saturating_sub(1),
            None => 0,
        };
        self.delete_selection = Some(names[new_pos].clone());
    }

    /// Move the selection of the Devices panel to the next (or previous
    /// when `forward` is false) row, in display order (local device,
    /// added devices, detected devices), wrapping around. With no
    /// selection, selects the first row.
    fn move_device_selection(&mut self, forward: bool) {
        let rows = self.ordered_rows();
        if rows.is_empty() {
            self.device_selected = None;
            return;
        }
        let pos = rows
            .iter()
            .position(|r| Some(r) == self.device_selected.as_ref());
        let new_pos = match pos {
            Some(p) if forward => (p + 1) % rows.len(),
            Some(p) => (p + rows.len() - 1) % rows.len(),
            None => 0,
        };
        self.device_selected = Some(rows[new_pos].clone());
        // The Users panel follows the selected device: moving the device
        // selection drops the user selection.
        self.users_selected = None;
    }

    /// Point the Devices-panel selection at a sensible row after the
    /// selected one left the list (added, ignored or deleted): keep the
    /// selection when it still exists, otherwise move to the first
    /// detected device (so several can be added in a row), or to the
    /// local device.
    fn after_selection_change(&mut self) {
        let rows = self.ordered_rows();
        if self
            .device_selected
            .as_ref()
            .is_some_and(|r| rows.contains(r))
        {
            return;
        }
        self.device_selected = rows
            .iter()
            .find(|r| matches!(r, DeviceRow::Detected(_)))
            .cloned()
            .or_else(|| rows.first().cloned());
    }

    /// Remove the selected device: delete its config file (committed, so
    /// the removal propagates on git sync), its ~/.ssh/config block, its
    /// known_hosts entries (last known IP) and its git remote, then drop
    /// it from the in-memory maps.
    fn delete_selected(&mut self, ctx: &Context) {
        let Some(name) = self.delete_selection.take() else {
            return;
        };
        let Some(device) = self
            .key_to_device
            .values()
            .find(|m| m.name.as_str() == name)
            .cloned()
        else {
            return;
        };
        let key = device.ssh_public_key.clone();
        let last_ip = self.known_ip.get(&key).cloned();
        if remove_device(ctx.home, ctx.ssh_config, &device, last_ip.as_deref()) {
            ui::log(&format!(
                "  - Removed {} (device file, ~/.ssh/config block, git remote)",
                device.name
            ));
        } else {
            ui::log(&format!(
                "  - Could not fully remove {} — see warnings",
                device.name
            ));
        }
        self.known_keys.remove(&key);
        self.key_to_device.remove(&key);
        self.pinned_signing_keys.remove(&key);
        self.new_signing_keys.remove(&key);
        self.rejected_signing_keys.retain(|(k, _)| k != &key);
        self.known_ip.remove(&key);
    }

    /// Arm the SSH key fingerprint confirmation for the detected device
    /// selected in the Devices panel (falls back to the front of the
    /// pending queue): the device stays in the queue and the confirm
    /// question shows its fingerprint — only its 'y' (Action::Add) writes
    /// it to the config, 'n' (Action::Ignore) drops it.
    fn ask_add_selected(&mut self) {
        let Some(key) = (match &self.device_selected {
            Some(DeviceRow::Detected(k)) => Some(k.clone()),
            _ => self.pending_devices.front().map(|d| d.ssh_public_key.clone()),
        }) else {
            return;
        };
        if self.pending_devices.iter().any(|d| d.ssh_public_key == key) {
            self.confirm_add = Some(key);
        }
    }

    /// Add the detected device selected in the Devices panel (falls back
    /// to the front of the pending queue). A name collision redirects to
    /// the rename question instead.
    fn accept_selected(&mut self, ctx: &Context) {
        let Some(key) = (match &self.device_selected {
            Some(DeviceRow::Detected(k)) => Some(k.clone()),
            _ => self.pending_devices.front().map(|d| d.ssh_public_key.clone()),
        }) else {
            return;
        };
        let Some(pos) = self
            .pending_devices
            .iter()
            .position(|d| d.ssh_public_key == key)
        else {
            return;
        };
        let device = self.pending_devices.remove(pos).unwrap();
        self.pending_keys.remove(&device.ssh_public_key);
        self.after_selection_change();
        self.accept_device(ctx, device);
    }

    /// Add the front of the pending queue (plain mode). A name collision
    /// redirects to the rename question instead.
    fn accept_front(&mut self, ctx: &Context) {
        let Some(device) = self.pending_devices.pop_front() else {
            return;
        };
        self.pending_keys.remove(&device.ssh_public_key);
        self.after_selection_change();
        self.accept_device(ctx, device);
    }

    /// Accept `device`: a name collision redirects to the rename question.
    fn accept_device(&mut self, ctx: &Context, device: BeaconDevice) {
        // The device leaves the pending queue: drop its armed fingerprint
        // confirmation and its stored fingerprint.
        self.confirm_add = None;
        self.pending_fingerprints.remove(&device.ssh_public_key);
        // If the name is already used by another device,
        // ask the user to pick a new one.
        if device_name_taken(&device.name, ctx.home, ctx.ssh_config) {
            let suggested = unique_device_name(&device.name, ctx.home, ctx.ssh_config);
            let conflicts = find_name_conflicts(&device.name, ctx.home, ctx.ssh_config);
            let conflict_msg = format_name_conflicts(&conflicts);
            ui::log(&format!(
                "  - Name '{}' cannot be used: {}",
                device.name, conflict_msg
            ));
            self.rename_state = Some((device, suggested));
            return;
        }
        let name = device.name.clone();
        self.add_device(ctx, device, name);
    }

    /// Ignore the detected device selected in the Devices panel (falls
    /// back to the front of the pending queue): it is dropped from the
    /// queue and its beacons are ignored for the rest of the run.
    fn ignore_selected(&mut self) {
        let Some(key) = (match &self.device_selected {
            Some(DeviceRow::Detected(k)) => Some(k.clone()),
            _ => self.pending_devices.front().map(|d| d.ssh_public_key.clone()),
        }) else {
            return;
        };
        let Some(pos) = self
            .pending_devices
            .iter()
            .position(|d| d.ssh_public_key == key)
        else {
            return;
        };
        let device = self.pending_devices.remove(pos).unwrap();
        self.pending_keys.remove(&device.ssh_public_key);
        if self.confirm_add.as_ref() == Some(&device.ssh_public_key) {
            self.confirm_add = None;
        }
        self.pending_fingerprints.remove(&device.ssh_public_key);
        // Device rejected, remember to not ask again
        self.rejected_keys.insert(device.ssh_public_key);
        ui::log(&format!(
            "  Ignored {} — its beacons are ignored for this run.",
            device.name
        ));
        self.after_selection_change();
    }

    /// The added device selected in the Devices pane, when its row carries
    /// a new (untrusted) signing key — the `── new signing key ──`
    /// super-state. Returns the device and the presented key.
    fn selected_new_key_device(&self) -> Option<(Device, SigningPublicKeyB64)> {
        let DeviceRow::Added(name) = self.device_selected.as_ref()? else {
            return None;
        };
        let device = self
            .key_to_device
            .values()
            .find(|m| m.name.as_str() == name)?
            .clone();
        let new_key = self.new_signing_keys.get(&device.ssh_public_key)?.clone();
        Some((device, new_key))
    }

    /// In-memory effect of trusting the selected added row's new signing
    /// key: pin the presented key and drop the row from the
    /// `── new signing key ──` super-state group. Returns the device and
    /// the beacon carrying the new key (for trust_new_signing_key).
    fn take_trust_selected_key(&mut self) -> Option<(Device, BeaconDevice)> {
        let (device, new_key) = self.selected_new_key_device()?;
        let key = device.ssh_public_key.clone();
        self.pinned_signing_keys
            .insert(key.clone(), new_key.clone());
        self.new_signing_keys.remove(&key);
        self.rejected_signing_keys
            .remove(&(key.clone(), new_key.clone()));
        let beacon = BeaconDevice {
            name: device.name.as_str().to_string(),
            signing_public_key: new_key,
            ssh_public_key: key,
            ip: self
                .known_ip
                .get(&device.ssh_public_key)
                .cloned()
                .unwrap_or_default(),
            port: device.port,
        };
        Some((device, beacon))
    }

    /// Trust the new signing key presented by the selected added device
    /// (key 't' on its row): pin the presented key, drop the row from the
    /// `── new signing key ──` super-state group, and pull the device's
    /// authoritative device.json (trust_new_signing_key). The next beacon
    /// signed with the new key is processed normally.
    fn trust_selected_key(&mut self, ctx: &Context, tui: &mut ui::Ui) {
        if ctx.dry_run {
            if let Some((device, _)) = self.selected_new_key_device() {
                ui::log(&format!(
                    "  - (dry run - trusting the new signing key of {} skipped)",
                    device.name
                ));
            }
            return;
        }
        let Some((device, beacon)) = self.take_trust_selected_key() else {
            return;
        };
        let key = device.ssh_public_key.clone();
        tui.with_clean_terminal("trust new signing key", || {
            trust_new_signing_key(ctx.home, &beacon);
        });
        ui::log_device(
            &key,
            device.name.as_str(),
            Level::Success,
            "new signing key trusted",
            Some(&format!(
                "  - New signing key for {} trusted — its next beacon will be processed normally.",
                device.name.as_str()
            )),
        );
    }

    /// Reject the new signing key presented by the selected added device
    /// (key 'n' on its row): the (device, key) pair is remembered as
    /// rejected, the row shows the rejected sub-state of the
    /// `── new signing key ──` group, and the device's beacons stay
    /// ignored.
    fn reject_selected_key(&mut self, ctx: &Context) {
        let Some((device, new_key)) = self.selected_new_key_device() else {
            return;
        };
        if ctx.dry_run {
            ui::log(&format!(
                "  - (dry run - rejecting the new signing key of {} skipped)",
                device.name
            ));
            return;
        }
        let key = device.ssh_public_key.clone();
        self.rejected_signing_keys.insert((key.clone(), new_key));
        ui::log_device(
            &key,
            device.name.as_str(),
            Level::Warning,
            "new signing key rejected",
            Some(&format!(
                "  New signing key for {} rejected — its beacons are ignored.",
                device.name.as_str()
            )),
        );
    }

    /// The user picked a new name for the pending rename. A name that is
    /// taken as well re-asks with a fresh suggestion.
    fn rename(&mut self, ctx: &Context, name: String) {
        let Some((device, _)) = self.rename_state.take() else {
            return;
        };
        if device_name_taken(&name, ctx.home, ctx.ssh_config) {
            let suggested = unique_device_name(&name, ctx.home, ctx.ssh_config);
            let conflicts = find_name_conflicts(&name, ctx.home, ctx.ssh_config);
            let conflict_msg = format_name_conflicts(&conflicts);
            ui::log(&format!(
                "  - Name '{}' cannot be used: {}",
                name, conflict_msg
            ));
            self.rename_state = Some((device, suggested));
            return;
        }
        self.add_device(ctx, device, name);
    }

    /// The user picked a new name for this device (the shared name;
    /// key 'n' on the localhost row). Only the local device may be renamed
    /// — a device only writes inside its own `devices/<name>/` directory.
    /// A name that is invalid or taken as well re-asks with a fresh
    /// suggestion. Returns
    /// true when the session should end: the rename was applied, and the
    /// next start resolves the device under its new name (by SSH key), so
    /// the in-session `local_name` is stale from here on.
    fn rename_local(&mut self, ctx: &Context, name: String) -> bool {
        let name = name.trim().to_string();
        if name == ctx.local_name {
            self.local_rename = None;
            ui::log("  - Name unchanged — nothing to do");
            return false;
        }
        if ctx.dry_run {
            self.local_rename = None;
            ui::log("  - (dry run - rename skipped)");
            return false;
        }
        if !crate::config::valid_device_name(&name) {
            ui::log(&format!(
                "  - '{name}' is not a valid device name (no whitespace, '/', '\\', '*', '?', '!' and not '.' or '..') — try again"
            ));
            // Re-ask with the current name as the suggestion (empty = keep
            // it), not `<old>-2` — see Action::RenameLocal above.
            self.local_rename = Some(ctx.local_name.to_string());
            return false;
        }
        if device_name_taken(&name, ctx.home, ctx.ssh_config) {
            let conflicts = find_name_conflicts(&name, ctx.home, ctx.ssh_config);
            ui::log(&format!(
                "  - Name '{}' cannot be used: {}",
                name,
                format_name_conflicts(&conflicts)
            ));
            self.local_rename = Some(unique_device_name(&name, ctx.home, ctx.ssh_config));
            return false;
        }
        self.local_rename = None;
        match rename_local_device(ctx.home, ctx.ssh_config, ctx.local_name, &name) {
            Ok(()) => {
                ui::log(&format!(
                    "  - Renamed {} to {} — shared name: devices/{}/ moved and committed in the git layer (peers follow on the next sync, beacons announce it); ~/.ssh/config Host alias and tmp/ overlay stay local to this machine — restart regroup to use the new name",
                    ctx.local_name, name, name
                ));
                self.exit_label = "restart";
                true
            }
            Err(e) => {
                ui::log(&format!(
                    "  - Could not rename {} to {}: {e}",
                    ctx.local_name, name
                ));
                false
            }
        }
    }

    /// Add `device` under `name`: write to disk and update the in-memory
    /// maps so future beacons for it are treated as a known device. The
    /// add-user prompt then opens by itself: adding a device implies
    /// adding a user, which implies one remote call (XOR
    /// `receive-add-local` / `receive-install-key`) and a device-scoped
    /// git sync (see install_key_choice).
    fn add_device(&mut self, ctx: &Context, beacon_device: BeaconDevice, name: String) {
        if let Some(device) = add_device_to_config(
            ctx.home,
            ctx.ssh_config,
            &beacon_device,
            &name,
            &mut self.new_count,
        ) {
            // Pin the signing key the device used when accepted
            self.pinned_signing_keys.insert(
                beacon_device.ssh_public_key.clone(),
                beacon_device.signing_public_key.clone(),
            );
            self.known_keys.insert(beacon_device.ssh_public_key.clone());
            self.key_to_device
                .insert(beacon_device.ssh_public_key.clone(), device);
            self.known_ip
                .insert(beacon_device.ssh_public_key.clone(), beacon_device.ip.clone());
            if ctx.dry_run {
                ui::log("  - (dry run - automatic add-user prompt, remote call and sync skipped)");
            } else {
                ui::log(&format!(
                    "  - {name} added — type a user name for it next; then choose whether to install a key on it, and the device is synced automatically"
                ));
                self.temp_user_pending = Some(name);
            }
        }
    }
    
    /// The name of the device currently selected in the Devices panel,
    /// when the selected row is the local device or an added device (the
    /// two rows that have a Users sub-panel). The local device's name is
    /// the hostname regroup runs under.
    fn selected_device(&self, ctx: &Context) -> Option<String> {
        match &self.device_selected {
            Some(DeviceRow::Local) => Some(ctx.local_name.to_string()),
            Some(DeviceRow::Added(name)) => Some(name.clone()),
            _ => None,
        }
    }

    /// The scope of a sync triggered now, from where the user is in the TUI:
    /// in the Users pane the selected user pins the selected device (sync is
    /// not offered on the local device's Users pane — the local device has
    /// no remote, so there is no user@device to sync as; the `All` fallback
    /// below only covers the unreachable case); in the Devices pane an
    /// added row scopes the sync to that device; anywhere else (main menu,
    /// plain mode) every device and every user is synced.
    fn sync_scope(&self, ctx: &Context) -> SyncScope {
        match self.active_pane {
            ActivePane::Users(_) => {
                match (self.selected_device(ctx), self.users_selected.as_ref()) {
                    (Some(device), Some(user)) if device != ctx.local_name => SyncScope::User {
                        device,
                        user: user.clone(),
                    },
                    _ => SyncScope::All,
                }
            }
            ActivePane::Devices(_) => match &self.device_selected {
                Some(DeviceRow::Added(name)) => SyncScope::Device(name.clone()),
                _ => SyncScope::All,
            },
            _ => SyncScope::All,
        }
    }

    /// The users of the device selected in the Devices panel (local or
    /// added), for the Users panel: the users the device declared in its
    /// configuration (users/, written by the device itself — for the local
    /// device `ensure_local_user_file` records the current user from
    /// `discovery::local_user()`), plus the temporary user if one was
    /// added this run and the sync has not brought a user of the same
    /// name yet. A confirmed user the local user has an outgoing
    /// connection to shows as "SSH key installed".
    ///
    /// The pane is grouped by super-state: the device's default user (the
    /// `default_user` declared in its device.json, or the only user when
    /// there is exactly one) is the pinned first row under its own
    /// `── default ──` divider; on the localhost device the current user
    /// is pinned next (always shown, whether or not its file is in the
    /// shared configuration), then come the added users, then the
    /// not-added ones; on other devices, added first, then not-added.
    fn users_view(&self, ctx: &Context) -> Vec<UiUser> {
        let Some(name) = self.selected_device(ctx) else {
            return Vec::new();
        };
        let root = root_config_dir(ctx.home);
        let config_dir = root.join(GIT_DIR);
        let current_user = crate::discovery::local_user();
        let connections_dir = config_dir
            .join("devices")
            .join(ctx.local_name)
            .join("connections");
        let mut users = Vec::new();
        // Users through the config proxy: declared by the device in git/
        // (Confirmed) or only present in the tmp/ overlay (Temporary). On
        // overlap git/ wins and the stale tmp/ copy is purged, so a
        // temporary user is superseded by a declared user of the same name.
        if let Ok(known) = load_device_users_merged(&root, &name) {
            for entry in known {
                let user = entry.user;
                // Connection file names sanitize their members (see
                // config::connection), so mirror that here.
                let sanitize = |s: &str| s.replace('@', "_").replace('/', "_").replace(' ', "_");
                let connection_file = format!(
                    "{}->{}@{}.json",
                    sanitize(&current_user),
                    sanitize(&user.name),
                    sanitize(&name)
                );
                let installed = connections_dir.join(connection_file).exists();
                let status = if installed {
                    UserStatus::KeyInstalled
                } else if entry.temporary {
                    UserStatus::Temporary
                } else {
                    UserStatus::Confirmed
                };
                users.push(UiUser {
                    name: user.name,
                    status,
                    added: !entry.temporary,
                    pinned: false,
                    is_default: false,
                    incoming: None,
                });
            }
        }
        // On the localhost device the current user is always shown, as the
        // pinned first row — even when its user file is not (yet) in the
        // shared configuration.
        if matches!(self.device_selected, Some(DeviceRow::Local)) {
            match users.iter().position(|u| u.name == current_user) {
                Some(pos) => {
                    users[pos].pinned = true;
                    let u = users.remove(pos);
                    users.insert(0, u);
                }
                None => users.insert(
                    0,
                    UiUser {
                        name: current_user.clone(),
                        status: UserStatus::Confirmed,
                        added: false,
                        pinned: true,
                        is_default: false,
                        incoming: None,
                    },
                ),
            }
        }
        // The device's default user: the `default_user` declared in the
        // device's own device.json (shared configuration, read through the
        // proxy) when it is still among the device's users, otherwise —
        // with no declared choice — the only user when there is exactly
        // one. It is pinned as the very first row, ahead of the pinned
        // current user.
        let declared = crate::config::proxy::device_file(&root, &name)
            .and_then(|path| crate::config::device::load_device_file(&path).ok())
            .and_then(|d| d.default_user);
        let default = declared
            .filter(|d| users.iter().any(|u| u.name == *d))
            .or_else(|| (users.len() == 1).then(|| users[0].name.clone()));
        if let Some(d) = default
            && let Some(u) = users.iter_mut().find(|u| u.name == d)
        {
            u.is_default = true;
        }
        // On the localhost device, the external group: the incoming
        // connections targeting the current user — the only ones the
        // current user may modify (Connection::can_modify) and revoke
        // (its own authorized_keys). One row per connection, labelled by
        // the source user@device; the target is implicitly the current
        // user. Always present on localhost (the divider shows even when
        // the group is empty, so the feature stays discoverable).
        if matches!(self.device_selected, Some(DeviceRow::Local))
            && let Ok(loaded) = crate::config::connection::load_device_connections(&config_dir, &name)
        {
            for c in loaded.incoming {
                if c.can_modify(&name, &current_user) {
                    users.push(UiUser {
                        name: format!("{}@{}", c.from_user, c.from_device),
                        status: UserStatus::IncomingKey,
                        added: true,
                        pinned: false,
                        is_default: false,
                        incoming: Some(c),
                    });
                }
            }
        }
        // Display order: the default user first, then the pinned row, then
        // added, then not added, then the external rows; name order within
        // each group.
        users.sort_by(|a, b| {
            let key = |u: &UiUser| {
                (
                    if u.is_default { 0 } else { 1 },
                    if u.pinned { 0 } else { 1 },
                    if u.added { 0 } else { 1 },
                    if u.incoming.is_some() { 1 } else { 0 },
                    u.name.clone(),
                )
            };
            key(a).cmp(&key(b))
        });
        users
    }

    /// Whether `user` is a temporary user of `device`: its file exists only
    /// in the tmp/ overlay, not yet declared by the device in git/. Resolved
    /// from disk through the proxy — the same merged view the Users panel
    /// shows — so a temporary user left over from a previous run (or a
    /// second one added this run) is recognized too, not just the single
    /// name recorded in `temp_users`.
    fn is_temporary_user(&self, ctx: &Context, device: &str, user: &str) -> bool {
        let root = root_config_dir(ctx.home);
        load_device_users_merged(&root, device)
            .map(|users| users.iter().any(|u| u.temporary && u.user.name == user))
            .unwrap_or(false)
    }

    /// Move the Users panel selection to the next (or previous when
    /// `forward` is false) user of the selected device, in the same order
    /// as the Users panel. With no selection, selects the first one.
    fn move_users_selection(&mut self, ctx: &Context, forward: bool) {
        let names: Vec<String> = self
            .users_view(ctx)
            .iter()
            .map(|u| u.name.clone())
            .collect();
        if names.is_empty() {
            self.users_selected = None;
            return;
        }
        let pos = names
            .iter()
            .position(|n| Some(n) == self.users_selected.as_ref());
        let new_pos = match pos {
            Some(p) if forward => (p + 1) % names.len(),
            Some(p) => (p + names.len() - 1) % names.len(),
            None => 0,
        };
        self.users_selected = Some(names[new_pos].clone());
    }

    /// The user typed a temporary user name for the pending device:
    /// persist it in the tmp/ overlay and select it, so a git sync can
    /// reach the device. The sync replaces it with the device's declared
    /// users (the tmp/ copy is then purged).
    fn add_temp_user(&mut self, ctx: &Context, name: String) {
        let Some(device) = self.temp_user_pending.take() else {
            return;
        };
        let name = name.trim().to_string();
        if name.is_empty() || name.contains('@') || name.contains('/') || name.contains(' ') {
            ui::log("  - A user name must be non-empty and contain no '@', '/' or space");
            return;
        }
        // Persist in the tmp/ overlay: never committed, never synced, purged
        // once the device declares the same user in git/. The overlay is
        // mandatory — if the write fails (even after re-creating it), crash
        // with the reason.
        let root = root_config_dir(ctx.home);
        if let Err(e) = crate::config::proxy::write_tmp_user_file(&root, &device, &name) {
            die(&format!(
                "cannot persist temporary user {name} on {device} in {}: {e}",
                root.join(crate::config::TMP_DIR).display()
            ));
        }
        ui::log(&format!(
            "  - User {name} added on {device} — temporary until confirmed (kept in tmp/; a git sync or a successful key install confirms it)"
        ));
        self.temp_users.insert(device.clone(), name.clone());
        self.users_selected = Some(name.clone());
        // The standard add-user flow continues: ask whether to install an
        // SSH key (remote receive-install-key) or only run the remote
        // receive-add-local — XOR — then sync the device.
        if ctx.dry_run {
            ui::log("  - (dry run - remote call and device-scoped sync skipped)");
        } else {
            self.install_key_pending = Some((device, name));
        }
    }

    /// The "install an SSH key to user@device?" answer of the add-user
    /// flow: run exactly ONE remote call over SSH through the temporary
    /// CLI pass — 'y' → `receive-install-key` (which first runs the
    /// add-local step on the target), 'n' → `receive-add-local` — then a
    /// git sync scoped to that device, and reload the state (the pull
    /// brings the device's authoritative device.json and users, purging
    /// the tmp/ placeholder). A failing remote call is a warning: the
    /// sync still runs.
    fn install_key_choice(&mut self, ctx: &Context, tui: &mut ui::Ui, install: bool) {
        let Some((device, user)) = self.install_key_pending.take() else {
            return;
        };
        if ctx.dry_run {
            ui::log("  - (dry run - remote call and device-scoped sync skipped)");
            return;
        }
        let Some(target_device) = self
            .key_to_device
            .values()
            .find(|m| m.name.as_str() == device)
            .cloned()
        else {
            ui::log(&format!("  - Device '{device}' not found — no remote call, no sync"));
            return;
        };
        let target_port = target_device.port;
        let config_dir = root_config_dir(ctx.home).join(GIT_DIR);
        let current_user = crate::discovery::local_user();
        // Transport address = the IP the device advertised in its beacon
        // (known_ip), never the device-name alias.
        let Some(target_ip) = self.known_ip.get(&target_device.ssh_public_key).cloned() else {
            ui::log(&format!(
                "  - No beacon received from {device} this run, so its current IP is unknown — remote call skipped (the sync still runs)"
            ));
            self.sync_device(ctx, tui, &device);
            return;
        };

        let what = if install { "install SSH key" } else { "share device config" };
        ui::log(&format!(
            "  - {} {user}@{device} ({target_ip}) — you may be asked for a password",
            if install { "Installing an SSH key on" } else { "Asking" }
        ));
        if !install {
            ui::log(&format!("  - {device} will share its own configuration with the network"));
        }
        let result = tui.with_clean_terminal(what, || {
            if install {
                crate::tui::key_actions::install_key_action(
                    ctx.home,
                    &config_dir,
                    ctx.local_name,
                    &current_user,
                    &device,
                    &target_ip,
                    &user,
                    target_port,
                )
            } else {
                crate::tui::key_actions::receive_add_local_action(
                    &device,
                    &target_ip,
                    &user,
                    target_port,
                )
            }
        });
        match result {
            Ok(crate::tui::key_actions::KeyActionResult::Success(msg)) => {
                ui::log(&format!("  - {msg}"));
            }
            Ok(crate::tui::key_actions::KeyActionResult::Error(msg)) => {
                ui::log(&format!("  - WARNING: remote call failed: {msg} — the device-scoped sync still runs"));
            }
            Ok(crate::tui::key_actions::KeyActionResult::Cancelled) => {
                ui::log("  - Remote call cancelled — the device-scoped sync still runs");
            }
            Err(e) => {
                ui::log(&format!("  - WARNING: remote call failed: {e} — the device-scoped sync still runs"));
            }
        }
        self.sync_device(ctx, tui, &device);
    }

    /// Git sync scoped to one device, then reload the state (a pull may
    /// have brought new device configs and device-declared users).
    fn sync_device(&mut self, ctx: &Context, tui: &mut ui::Ui, device: &str) {
        tui.with_clean_terminal("git sync", || {
            sync_git(ctx.home, &self.temp_users, &SyncScope::Device(device.to_string()));
            self.reload(ctx);
        });
    }

    /// Remove the selected user of the selected device (key 'x' in the
    /// Users pane of an added device). There is no special "remove
    /// temporary user" action: temporary is just the not-yet-confirmed
    /// state of a user. The user file is deleted from both proxy layers;
    /// when it existed in the git layer (confirmed user), the deletion is
    /// committed so it propagates on the next git sync.
    fn remove_user(&mut self, ctx: &Context) {
        let (Some(device), Some(user)) =
            (self.selected_device(ctx), self.users_selected.clone())
        else {
            return;
        };
        if ctx.dry_run {
            ui::log(&format!("  - (dry run - removing user {user} on {device} skipped)"));
            return;
        }
        let root = root_config_dir(ctx.home);
        let rel = format!(
            "{}/{}/{}/{}.json",
            crate::config::DEVICES_DIR,
            device,
            crate::config::USERS_DIR,
            crate::config::users::sanitize_user(&user)
        );
        let was_confirmed = crate::config::proxy::in_git(&root, &rel);
        if let Err(e) = crate::config::proxy::delete_user(&root, &device, &user) {
            die(&format!(
                "cannot remove the user file for {user} on {device} in {}: {e}",
                root.join(crate::config::TMP_DIR).display()
            ));
        }
        if was_confirmed {
            // Commit the git-layer deletion so it propagates on sync.
            let config_dir = root.join(GIT_DIR);
            let users_dir = config_dir
                .join(crate::config::DEVICES_DIR)
                .join(&device)
                .join(crate::config::USERS_DIR);
            if let Err(e) = crate::git::sync::git_add_and_commit_file(
                &config_dir,
                &users_dir,
                &format!("Remove user {user} on {device}"),
            ) {
                ui::log(&format!("  - could not commit the removal of {user} on {device}: {e}"));
            }
        }
        if self.temp_users.get(&device).is_some_and(|temp| temp == &user) {
            self.temp_users.remove(&device);
        }
        self.users_selected = None;
        ui::log(&format!(
            "  - User {user} on {device} removed{}",
            if was_confirmed { " (declared user file deleted and committed)" } else { " (temporary tmp/ entry)" }
        ));
    }

    /// Revoke the incoming connection of the selected external row
    /// (localhost Users pane, key 'r'). A local operation on this
    /// device — no SSH, connecting to the current device is nonsense:
    /// remove the key from the current user's authorized_keys, delete the
    /// connection file (the current user's own data on this device, so
    /// `can_modify` passes) and commit, so the revocation propagates on
    /// the next git sync. The peer's outgoing record and private key
    /// remain on the peer; the key simply stops working here.
    fn revoke_incoming(&mut self, ctx: &Context) {
        let (Some(device), Some(row)) =
            (self.selected_device(ctx), self.users_selected.clone())
        else {
            ui::log("Select a device, then one of its external rows (Right) first");
            return;
        };
        if device != ctx.local_name {
            ui::log("Incoming connections can only be revoked on the localhost device");
            return;
        }
        let root = root_config_dir(ctx.home);
        let config_dir = root.join(GIT_DIR);
        let current_user = crate::discovery::local_user();
        let loaded = match crate::config::connection::load_device_connections(&config_dir, &device) {
            Ok(l) => l,
            Err(e) => {
                ui::log(&format!(
                    "  - cannot read the connections of {device}: {e}"
                ));
                return;
            }
        };
        // The row label is the source "user@device"; the target is
        // implicitly the current user.
        let Some(conn) = loaded
            .incoming
            .iter()
            .find(|c| {
                c.can_modify(&device, &current_user)
                    && format!("{}@{}", c.from_user, c.from_device) == row
            })
            .cloned()
        else {
            ui::log(&format!(
                "  - no incoming connection {row} targeting {current_user} on {device}"
            ));
            return;
        };
        let connection_id = format!("{}->{}@{}", conn.from_user, conn.to_user, conn.to_device);
        if ctx.dry_run {
            ui::log(&format!("  - (dry run - revoking {connection_id} skipped)"));
            return;
        }
        // Remove the key from the current user's authorized_keys.
        if let Err(e) = crate::cli::key_management::remove_authorized_key(&conn.public_key) {
            ui::log(&format!(
                "  - could not remove the key from ~/{current_user}'s authorized_keys: {e}"
            ));
        }
        // Delete the connection file (own data: can_modify passes).
        match crate::config::connection::delete_connection(&config_dir, &device, &conn, &current_user) {
            Ok(true) => {}
            Ok(false) => {
                ui::log(&format!("  - the connection file of {connection_id} was already gone"));
            }
            Err(e) => {
                ui::log(&format!(
                    "  - could not delete the connection file of {connection_id}: {e}"
                ));
                return;
            }
        }
        // Commit the deletion so it propagates on the next git sync.
        let dir = crate::config::connection::connections_dir(&config_dir, &device);
        if let Err(e) = crate::git::sync::git_add_and_commit_file(
            &config_dir,
            &dir,
            &format!("Remove connection: {connection_id}"),
        ) {
            ui::log(&format!("  - could not commit the removal: {e}"));
        }
        ui::log(&format!(
            "  - Revoked {connection_id}: key removed from the authorized_keys of {current_user}, connection file deleted and committed"
        ));
        self.users_selected = None;
    }

    /// Declare the user selected in the Users panel as the default user of
    /// the selected device (key 'd'). The default user is the `default_user`
    /// field of the device's own `device.json` in the git layer — part of
    /// the shared configuration, synced to every peer — so only the device
    /// itself can declare it; on any other device the key only reports
    /// that. Radio semantics: the field holds one name, so declaring
    /// another user replaces the current default.
    fn set_default_user(&mut self, ctx: &Context) {
        let (Some(device), Some(user)) =
            (self.selected_device(ctx), self.users_selected.clone())
        else {
            ui::log("Select a device, then one of its users (Right) first");
            return;
        };
        if device != ctx.local_name {
            ui::log(&format!(
                "  - The default user of {device} is declared by {device} itself as 'default_user' \
                 in its device.json (shared configuration) — set it from that device"
            ));
            return;
        }
        if self.is_temporary_user(ctx, &device, &user) {
            ui::log(&format!(
                "  - {user} on {device} is not confirmed yet — sync git ('s') or install a key ('i') to confirm it first"
            ));
            return;
        }
        if ctx.dry_run {
            ui::log("  - (dry run - default user not changed)");
            return;
        }
        let root = root_config_dir(ctx.home);
        let config_dir = root.join(GIT_DIR);
        // The declaration lives in the device's own device.json in the git
        // layer: the device must already be in the shared configuration.
        let path = device_file_path(&config_dir, &device);
        if !path.exists() {
            ui::log(&format!(
                "  - {device} is not in the shared configuration yet — add it first ('a' on its row)"
            ));
            return;
        }
        // Load-modify-save, so the rest of the file (keys, port) is kept.
        let mut target = match crate::config::device::load_device_file(&path) {
            Ok(d) => d,
            Err(e) => die(&format!("cannot load {}: {e}", path.display())),
        };
        target.default_user = Some(user.clone());
        if let Err(e) = crate::config::device::save_device_file(&path, &target) {
            die(&format!("cannot write {}: {e}", path.display()));
        }
        // Commit the declaration so it propagates on the next git sync.
        if let Err(e) = crate::git::sync::git_add_and_commit_file(
            &config_dir,
            &path,
            &format!("Set default user {user} on {device}"),
        ) {
            ui::log(&format!("  - could not commit the default user: {e}"));
        }
        ui::log(&format!(
            "  - Default user of {device} is now {user} (default_user in devices/{device}/device.json, shared via git)"
        ));
    }

    /// Settings editor, step 1 (key 'p' on the main menu): the udp_port
    /// answer — empty keeps the current value, invalid input re-asks, a
    /// valid port moves the flow to the wait_secs question.
    fn settings_udp_port(&mut self, _ctx: &Context, text: String) -> bool {
        if self.config_input != Some(ConfigInput::UdpPort) {
            return false;
        }
        let text = text.trim().to_string();
        if text.is_empty() {
            self.pending_udp_port = None;
            self.config_input = Some(ConfigInput::WaitSecs);
            return false;
        }
        match text.parse::<u16>() {
            Ok(port) if (1..=65535).contains(&port) => {
                self.pending_udp_port = Some(port);
                self.config_input = Some(ConfigInput::WaitSecs);
            }
            _ => {
                ui::log(&format!(
                    "  - '{text}' is not a valid UDP port (1-65535) — try again"
                ));
                // Stay on the udp_port question.
            }
        }
        false
    }

    /// Settings editor, step 2: the wait_secs answer. When a value
    /// actually changed, saves settings.json (local-only, never synced)
    /// and ends the session so the next start applies the new settings —
    /// the listener and the announcer read them at startup. Returns
    /// whether the session should end.
    fn settings_wait_secs(&mut self, ctx: &Context, text: String) -> bool {
        if self.config_input != Some(ConfigInput::WaitSecs) {
            return false;
        }
        let root = root_config_dir(ctx.home);
        let current = load_global_settings(&root);
        let text = text.trim().to_string();
        let wait_secs = if text.is_empty() {
            current.wait_secs
        } else {
            match text.parse::<u64>() {
                Ok(secs) if (1..=3600).contains(&secs) => secs,
                _ => {
                    ui::log(&format!(
                        "  - '{text}' is not a valid interval (1-3600 seconds) — try again"
                    ));
                    // Stay on the wait_secs question.
                    return false;
                }
            }
        };
        self.config_input = None;
        let udp_port = self.pending_udp_port.take().unwrap_or(current.udp_port);
        if udp_port == current.udp_port && wait_secs == current.wait_secs {
            ui::log("  - Settings unchanged — nothing to apply");
            return false;
        }
        if ctx.dry_run {
            ui::log("  - (dry run - settings not saved)");
            return false;
        }
        let settings = GlobalSettings { udp_port, wait_secs };
        if let Err(e) = save_global_settings(&root, &settings) {
            ui::log(&format!(
                "  - could not save {}: {e} — settings unchanged",
                root.join(crate::config::GLOBAL_CONFIG_FILE).display()
            ));
            return false;
        }
        ui::log(&format!(
            "  - Settings saved (udp_port={udp_port}, wait_secs={wait_secs}) in ~/.regroup-config/settings.json \
             (local only, never synced) — restart regroup to apply them"
        ));
        // The listener and the announcer bound the old values at startup:
        // end the session so the next start picks the new ones up.
        self.exit_label = "restart";
        true
    }

    /// Local port editor (key 'p' on the localhost row): set this
    /// device's own SSH port in its device.json (git layer, committed so
    /// peers learn it on the next sync). Ends the session when the port
    /// changed, so the next start announces it. Refused when the local
    /// device is not in the shared configuration yet.
    fn set_local_port(&mut self, ctx: &Context, text: String) -> bool {
        if self.config_input != Some(ConfigInput::LocalPort) {
            return false;
        }
        self.config_input = None;
        let text = text.trim().to_string();
        let port = if text.is_empty() {
            None
        } else {
            match text.parse::<u16>() {
                Ok(p) if (1..=65535).contains(&p) => Some(p),
                _ => {
                    ui::log(&format!(
                        "  - '{text}' is not a valid port (1-65535) — port unchanged"
                    ));
                    return false;
                }
            }
        };
        let Some(port) = port else {
            ui::log("  - Port unchanged — nothing to apply");
            return false;
        };
        if port == ctx.local_port {
            ui::log("  - Port unchanged — nothing to apply");
            return false;
        }
        if ctx.dry_run {
            ui::log("  - (dry run - port not changed)");
            return false;
        }
        let root = root_config_dir(ctx.home);
        // The port lives in the local device's own device.json in the
        // git layer: the device must already be in the shared
        // configuration (ownership rule: a device only writes inside its
        // own directory).
        let rel = format!(
            "{}/{}/{}",
            crate::config::DEVICES_DIR,
            ctx.local_name,
            crate::config::DEVICE_FILE
        );
        if !crate::config::proxy::in_git(&root, &rel) {
            ui::log(&format!(
                "  - {} is not in the shared configuration yet — add it first ('a' on its row)",
                ctx.local_name
            ));
            return false;
        }
        let config_dir = root.join(GIT_DIR);
        let path = device_file_path(&config_dir, ctx.local_name);
        // Load-modify-save, so the rest of the file (keys, default_user)
        // is kept.
        let mut device = match crate::config::device::load_device_file(&path) {
            Ok(d) => d,
            Err(e) => die(&format!("cannot load {}: {e}", path.display())),
        };
        device.port = port;
        device.port_explicit = true;
        if let Err(e) = crate::config::device::save_device_file(&path, &device) {
            die(&format!("cannot write {}: {e}", path.display()));
        }
        // Commit the change so it propagates to peers on the next sync
        // (their ~/.ssh/config Port lines come from the pulled device.json).
        if let Err(e) = crate::git::sync::git_add_and_commit_file(
            &config_dir,
            &path,
            &format!("Set SSH port {port} on {}", ctx.local_name),
        ) {
            ui::log(&format!("  - could not commit the port change: {e}"));
        }
        ui::log(&format!(
            "  - SSH port of {} set to {port} (devices/{}/device.json, committed — peers learn it on the next sync) \
             — restart regroup to announce it",
            ctx.local_name, ctx.local_name
        ));
        self.exit_label = "restart";
        true
    }

    /// Install the local user's SSH key towards the user selected in the
    /// Users panel, on the added device selected in the Devices panel. A
    /// device action alone is not enough: this is a device+user action.
    fn install_key_to_selected(&mut self, ctx: &Context, ui: &mut ui::Ui) {
        let (Some(target_name), Some(target_user)) =
            (self.selected_device(ctx), self.users_selected.clone())
        else {
            ui::log("Select a device, then one of its users (Right) first");
            return;
        };
        // A temporary user is not special: installing a key on it is
        // allowed — a successful install confirms it (the target device
        // records its own user when the key lands, and the next git sync
        // brings the declared user file here).
        let was_temporary = self.is_temporary_user(ctx, &target_name, &target_user);
        let Some(target_device) = self
            .key_to_device
            .values()
            .find(|m| m.name.as_str() == target_name)
            .cloned()
        else {
            ui::log(&format!("Device '{}' not found", target_name));
            return;
        };

        let config_dir = root_config_dir(ctx.home).join(GIT_DIR);
        let current_user = crate::discovery::local_user();
        let target_port = target_device.port;
        // Transport address = the IP the device advertised in its beacon
        // (known_ip). The device name is never resolved: no DNS, no
        // ~/.ssh/config alias — regroup writes that alias itself.
        let Some(target_ip) = self.known_ip.get(&target_device.ssh_public_key).cloned() else {
            ui::log(&format!(
                "  - No beacon received from {} this run, so its current IP is unknown — \
                 wait for its next announcement (devices announce on every network)",
                target_name
            ));
            return;
        };

        ui::log(&format!(
            "Installing key to {}@{} ({})",
            target_user, target_name, target_ip
        ));

        let result = ui.with_clean_terminal("install SSH key", || {
            crate::tui::key_actions::install_key_action(
                ctx.home,
                &config_dir,
                ctx.local_name,
                &current_user,
                &target_name,
                &target_ip,
                &target_user,
                target_port,
            )
        });

        match result {
            Ok(crate::tui::key_actions::KeyActionResult::Success(msg)) => {
                ui::log(&format!("Success: {}", msg));
                if was_temporary {
                    ui::log(&format!(
                        "  - {target_user} on {target_name} is now confirmed: the device records its own user when the key is installed — a git sync ('s') brings the declared user file here"
                    ));
                }
            }
            Ok(crate::tui::key_actions::KeyActionResult::Error(msg)) => {
                ui::log(&format!("Error: {}", msg));
            }
            Ok(crate::tui::key_actions::KeyActionResult::Cancelled) => {
                ui::log("Installation cancelled");
            }
            Err(e) => {
                ui::log(&format!("Error: {}", e));
            }
        }
    }

    /// Remove the SSH key connection towards the user selected in the
    /// Users panel, on the added device selected in the Devices panel.
    fn remove_key_from_selected(&mut self, ctx: &Context, ui: &mut ui::Ui) {
        let (Some(target_name), Some(target_user)) =
            (self.selected_device(ctx), self.users_selected.clone())
        else {
            ui::log("Select a device, then one of its users (Right) first");
            return;
        };
        // No temporary-user special case here either: if a connection
        // exists (a successful install may have created it while the
        // user is still temporary in this view), it can be removed.
        let config_dir = root_config_dir(ctx.home).join(GIT_DIR);
        let current_user = crate::discovery::local_user();

        let Some(target_device) = self
            .key_to_device
            .values()
            .find(|m| m.name.as_str() == target_name)
            .cloned()
        else {
            ui::log(&format!("Device '{}' not found", target_name));
            return;
        };
        let connection_id = format!("{}->{}@{}", current_user, target_user, target_name);
        let target_port = target_device.port;
        // Transport address = the beacon-advertised IP, never the name alias.
        let Some(target_ip) = self.known_ip.get(&target_device.ssh_public_key).cloned() else {
            ui::log(&format!(
                "  - No beacon received from {} this run, so its current IP is unknown — \
                 wait for its next announcement (devices announce on every network)",
                target_name
            ));
            return;
        };

        ui::log(&format!(
            "Removing connection: {} ({})",
            connection_id, target_ip
        ));

        let result = ui.with_clean_terminal("remove SSH key", || {
            crate::tui::key_actions::remove_key_action(
                ctx.home,
                &config_dir,
                ctx.local_name,
                &current_user,
                &current_user,
                &target_name,
                &target_ip,
                &target_user,
                target_port,
                &connection_id,
            )
        });

        match result {
            Ok(crate::tui::key_actions::KeyActionResult::Success(msg)) => {
                ui::log(&format!("Success: {}", msg));
            }
            Ok(crate::tui::key_actions::KeyActionResult::Error(msg)) => {
                ui::log(&format!("Error: {}", msg));
            }
            Ok(crate::tui::key_actions::KeyActionResult::Cancelled) => {
                ui::log("Removal cancelled");
            }
            Err(e) => {
                ui::log(&format!("Error: {}", e));
            }
        }
    }

    /// Delete the currently selected added device in the Devices pane
    fn delete_selected_device(&mut self, ctx: &Context) {
        if ctx.dry_run {
            ui::log("  - (dry run - device removal skipped)");
            return;
        }
        let Some(name) = self.selected_device(ctx) else {
            ui::log("No added device selected in the Devices pane");
            return;
        };
        
        let Some(device) = self.key_to_device.values().find(|m| m.name.as_str() == name).cloned() else {
            ui::log(&format!("Device '{}' not found", name));
            return;
        };
        
        let key = device.ssh_public_key.clone();
        let last_ip = self.known_ip.get(&key).cloned();
        
        if remove_device(ctx.home, ctx.ssh_config, &device, last_ip.as_deref()) {
            ui::log(&format!("  - Removed {} (device file, ~/.ssh/config block, git remote)", device.name));
        } else {
            ui::log(&format!("  - Could not fully remove {} — see warnings", device.name));
        }
        
        self.known_keys.remove(&key);
        self.key_to_device.remove(&key);
        self.pinned_signing_keys.remove(&key);
        self.new_signing_keys.remove(&key);
        self.rejected_signing_keys.retain(|(k, _)| k != &key);
        self.known_ip.remove(&key);
        self.temp_users.remove(name.as_str());
        self.device_selected = None;
        self.users_selected = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::proxy;
    use crate::config::users::ensure_local_user_file;
    use crate::config::DeviceName;

    fn test_home(tag: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("regroup-state-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp home");
        let home = dir.to_str().unwrap().to_string();
        (dir, home)
    }

    fn test_ctx<'a>(home: &'a str, key: &'a SshPublicKey, ssh_config: &'a Path) -> Context<'a> {
        Context {
            home,
            ssh_config,
            dry_run: true,
            local_public_key: key,
            cli_mode: true,
            local_name: "testhost",
            local_ip: None,
            local_port: 22,
        }
    }

    fn test_state(device: &str, user: &str) -> InteractiveState {
        InteractiveState {
            known_keys: HashSet::new(),
            key_to_device: HashMap::new(),
            pinned_signing_keys: HashMap::new(),
            rejected_signing_keys: HashSet::new(),
            new_signing_keys: HashMap::new(),
            pending_devices: VecDeque::new(),
            pending_keys: HashSet::new(),
            pending_fingerprints: HashMap::new(),
            confirm_add: None,
            active_pane: ActivePane::main_menu(),
            navigation: Navigation::overview(),
            device_selected: Some(DeviceRow::Added(device.to_string())),
            known_ip: HashMap::new(),
            rejected_keys: HashSet::new(),
            rename_state: None,
            local_rename: None,
            delete_selection: None,
            wipe_pending: false,
            setup_cd_pending: false,
            temp_users: HashMap::new(),
            users_selected: Some(user.to_string()),
            temp_user_pending: None,
            install_key_pending: None,
            config_input: None,
            pending_udp_port: None,
            new_count: 0,
            exit_label: "quit",
        }
    }

    #[test]
    fn users_view_serves_the_local_device_row() {
        let (dir, home) = test_home("local-users");
        let root = root_config_dir(&home);
        // The local device's own user file, as written by
        // ensure_local_user_file at config load (current user from
        // discovery::local_user()).
        let current = crate::discovery::local_user();
        ensure_local_user_file(&root.join(GIT_DIR), "testhost", &current).unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("laptop", "alice");
        state.device_selected = Some(DeviceRow::Local);

        let users = state.users_view(&ctx);
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].name, current);
        assert_eq!(users[0].status, UserStatus::Confirmed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_view_lists_incoming_connections_as_external_rows_on_localhost() {
        let (dir, home) = test_home("local-external");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let current = crate::discovery::local_user();
        ensure_local_user_file(&git, "testhost", &current).unwrap();
        // An incoming connection targeting the current user (eve@ordi -> current@testhost).
        let incoming = crate::config::connection::Connection::new(
            "eve",
            "ordi",
            &current,
            "testhost",
            "ssh-ed25519 AAAAevekey",
            "/home/eve/.ssh/id_regroup_eve@testhost",
            "2026-01-01T00:00:00Z",
        );
        crate::config::connection::save_connection(&git, "testhost", &incoming, &current).unwrap();
        // An incoming connection targeting ANOTHER local user: not listed
        // (the current user can only modify/revoke its own connections).
        let other = crate::config::connection::Connection::new(
            "mallory",
            "phone",
            "alice",
            "testhost",
            "ssh-ed25519 AAAAmalkey",
            "/home/mallory/.ssh/id",
            "2026-01-01T00:00:00Z",
        );
        crate::config::connection::save_connection(&git, "testhost", &other, "alice").unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("laptop", "alice");
        state.device_selected = Some(DeviceRow::Local);

        let users = state.users_view(&ctx);
        let external: Vec<&UiUser> = users.iter().filter(|u| u.incoming.is_some()).collect();
        assert_eq!(external.len(), 1, "only the current user's incoming connections are listed");
        assert_eq!(external[0].name, "eve@ordi");
        assert_eq!(external[0].status, UserStatus::IncomingKey);
        assert_eq!(external[0].status_label(), "incoming key");
        assert!(external[0].incoming.as_ref().unwrap().can_modify("testhost", &current));
        // External rows sort last, after the normal user rows.
        assert!(users.last().unwrap().incoming.is_some());
        // On an added device row, no external rows are listed.
        state.device_selected = Some(DeviceRow::Added("laptop".to_string()));
        assert!(state.users_view(&ctx).iter().all(|u| u.incoming.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_view_is_empty_on_a_detected_row() {
        let (dir, home) = test_home("detected-users");
        let root = root_config_dir(&home);
        ensure_local_user_file(&root.join(GIT_DIR), "testhost", "alice").unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("laptop", "alice");
        state.device_selected = Some(DeviceRow::Detected(key.clone()));

        assert!(state.users_view(&ctx).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_view_pins_current_user_first_and_groups_by_membership() {
        let (dir, home) = test_home("local-groups");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        // Declared in git/ on the local device: the current user and alice.
        let current = crate::discovery::local_user();
        ensure_local_user_file(&git, "testhost", &current).unwrap();
        ensure_local_user_file(&git, "testhost", "alice").unwrap();
        // tmp/-only (not in the shared configuration): bob.
        proxy::write_tmp_user_file(&root, "testhost", "bob").unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("laptop", "alice");
        state.device_selected = Some(DeviceRow::Local);

        let users = state.users_view(&ctx);
        let names: Vec<(&str, bool, bool)> = users
            .iter()
            .map(|u| (u.name.as_str(), u.added, u.pinned))
            .collect();
        assert_eq!(
            names,
            [
                (current.as_str(), true, true),
                ("alice", true, false),
                ("bob", false, false),
            ],
            "pinned current user first, then added, then not added"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_view_pins_current_user_even_when_absent_from_disk() {
        let (dir, home) = test_home("local-absent");
        let root = root_config_dir(&home);
        // No user files at all: the current user is still shown, pinned
        // and not added.
        let current = crate::discovery::local_user();
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("laptop", "alice");
        state.device_selected = Some(DeviceRow::Local);
        let _ = root;

        let users = state.users_view(&ctx);
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].name, current);
        assert!(users[0].pinned);
        assert!(!users[0].added);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn devices_view_marks_local_row_by_shared_config_membership() {
        let (dir, home) = test_home("local-membership");
        let root = root_config_dir(&home);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let state = test_state("laptop", "alice");

        // No device file in the git layer: the local row is "not added".
        let devices = state.devices_view(&ctx);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].section, DeviceSection::Local);
        assert!(!devices[0].in_shared_config);

        // device.json present in the git layer: "added".
        let dev_file = root
            .join(GIT_DIR)
            .join("devices")
            .join("testhost")
            .join("device.json");
        std::fs::create_dir_all(dev_file.parent().unwrap()).unwrap();
        std::fs::write(&dev_file, "{}").unwrap();
        let devices = state.devices_view(&ctx);
        assert!(devices[0].in_shared_config);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_device_is_recognized_by_key_or_name() {
        use crate::config::DeviceName;
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let other_key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeOther");
        let (dir, home) = test_home("is-local");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &local_key, &ssh_config);
        let mk = |name: &str, key: &SshPublicKey| Device {
            name: DeviceName::new(name.to_string()).unwrap(),
            ssh_public_key: key.clone(),
            signing_public_key: SigningPublicKeyB64::from("AAAA"),
            port: 22,
            port_explicit: false,
            default_user: None,
        };
        // Same name, different key (hostname match).
        assert!(is_local_device(&ctx, &mk("testhost", &other_key)));
        // Same key, different name (SSH key match).
        assert!(is_local_device(&ctx, &mk("laptop", &local_key)));
        // Neither.
        assert!(!is_local_device(&ctx, &mk("laptop", &other_key)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_user_left_over_from_a_previous_run_is_removable() {
        let (dir, home) = test_home("leftover");
        let root = root_config_dir(&home);
        // A temporary user persisted in a previous run: the file exists only
        // in the tmp/ overlay and the in-memory temp_users map is empty.
        proxy::write_tmp_user_file(&root, "laptop", "alice").unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false; // remove_user really deletes
        let mut state = test_state("laptop", "alice");

        assert!(
            state.is_temporary_user(&ctx, "laptop", "alice"),
            "a tmp/-only user must be recognized as temporary even when temp_users is empty"
        );
        state.remove_user(&ctx);
        assert!(proxy::user_file(&root, "laptop", "alice").is_none(), "tmp/ user file must be deleted");
        assert!(!state.is_temporary_user(&ctx, "laptop", "alice"));
        assert_eq!(state.users_selected, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_user_deletes_a_confirmed_user_from_the_git_layer_too() {
        let (dir, home) = test_home("confirmed");
        let root = root_config_dir(&home);
        // Declared by the device in the git/ layer ...
        ensure_local_user_file(&root.join(GIT_DIR), "laptop", "carol").unwrap();
        // ... plus a tmp/-only user.
        proxy::write_tmp_user_file(&root, "laptop", "alice").unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("laptop", "carol");

        // There is no special "remove temporary user" action: removing a
        // confirmed user deletes its git/ file as well (the commit fails
        // in this test env — no git repo — and is only logged).
        assert!(!state.is_temporary_user(&ctx, "laptop", "carol"));
        state.remove_user(&ctx);
        assert!(proxy::user_file(&root, "laptop", "carol").is_none(), "git/ user file must be deleted");
        assert!(proxy::user_file(&root, "laptop", "alice").is_some(), "the other user must survive");
        assert_eq!(state.users_selected, None);

        state.users_selected = Some("alice".to_string());
        assert!(state.is_temporary_user(&ctx, "laptop", "alice"));
        state.remove_user(&ctx);
        assert!(proxy::user_file(&root, "laptop", "alice").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_user_clears_only_the_matching_in_memory_entry() {
        let (dir, home) = test_home("map");
        let root = root_config_dir(&home);
        // One temp user added this run (in-memory entry) and one left over
        // from a previous run: both live in tmp/, the map holds only one.
        proxy::write_tmp_user_file(&root, "laptop", "alice").unwrap();
        proxy::write_tmp_user_file(&root, "laptop", "bob").unwrap();

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("laptop", "bob");
        state.temp_users.insert("laptop".to_string(), "alice".to_string());

        state.remove_user(&ctx);
        assert!(proxy::user_file(&root, "laptop", "bob").is_none());
        assert!(
            state.temp_users.get("laptop").is_some_and(|u| u == "alice"),
            "the in-memory entry for another temp user must be kept"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Write a device.json (git layer) for `device`, with the given
    /// declared default user.
    fn write_device_json(git: &std::path::Path, device: &str, key: &SshPublicKey, default_user: Option<&str>) {
        let dev = Device {
            name: DeviceName::new(device.to_string()).unwrap(),
            ssh_public_key: key.clone(),
            signing_public_key: SigningPublicKeyB64::from("AAAA"),
            port: 22,
            port_explicit: false,
            default_user: default_user.map(|s| s.to_string()),
        };
        let path = device_file_path(git, device);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        crate::config::device::save_device_file(&path, &dev).unwrap();
    }

    #[test]
    fn users_view_pins_the_declared_default_first() {
        let (dir, home) = test_home("declared-default");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        ensure_local_user_file(&git, "laptop", "alice").unwrap();
        ensure_local_user_file(&git, "laptop", "bob").unwrap();
        // The device declares bob as its default user in its device.json.
        write_device_json(&git, "laptop", &key, Some("bob"));

        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let state = test_state("laptop", "alice");

        let users = state.users_view(&ctx);
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].name, "bob");
        assert!(users[0].is_default, "the declared default is pinned first");
        assert_eq!(users[1].name, "alice");
        assert!(!users[1].is_default);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_view_single_user_is_the_implicit_default() {
        let (dir, home) = test_home("implicit-default");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        ensure_local_user_file(&git, "laptop", "alice").unwrap();
        // No device.json at all: nothing declared.
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let state = test_state("laptop", "alice");

        let users = state.users_view(&ctx);
        assert_eq!(users.len(), 1);
        assert!(users[0].is_default, "the only user is the default, computed on the fly");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_view_ignores_a_default_not_among_the_users() {
        let (dir, home) = test_home("stale-default");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        ensure_local_user_file(&git, "laptop", "alice").unwrap();
        ensure_local_user_file(&git, "laptop", "bob").unwrap();
        write_device_json(&git, "laptop", &key, Some("ghost"));

        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let state = test_state("laptop", "alice");

        let users = state.users_view(&ctx);
        assert!(users.iter().all(|u| !u.is_default), "stale default must not pin anything");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_default_user_on_the_local_device_declares_it_in_device_json() {
        let (dir, home) = test_home("set-default-local");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        // The local device is in the shared configuration, with two users.
        write_device_json(&git, "testhost", &key, None);
        ensure_local_user_file(&git, "testhost", "alice").unwrap();
        ensure_local_user_file(&git, "testhost", "bob").unwrap();

        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("testhost", "bob");
        state.device_selected = Some(DeviceRow::Local);

        state.set_default_user(&ctx);
        // The declaration is written into the local device's own
        // device.json in the git layer (radio semantics: one field).
        let path = device_file_path(&git, "testhost");
        let loaded = crate::config::device::load_device_file(&path).unwrap();
        assert_eq!(loaded.default_user.as_deref(), Some("bob"));
        // ... and the Users pane pins it first.
        let users = state.users_view(&ctx);
        assert_eq!(users[0].name, "bob");
        assert!(users[0].is_default);
        assert_eq!(users.iter().filter(|u| u.is_default).count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_default_user_on_an_added_device_is_refused() {
        let (dir, home) = test_home("set-default-refused");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        write_device_json(&git, "laptop", &key, None);
        ensure_local_user_file(&git, "laptop", "alice").unwrap();
        ensure_local_user_file(&git, "laptop", "bob").unwrap();

        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("laptop", "bob");

        // The Users pane is on an added device ("laptop"), not on the local
        // device ("testhost"): only the device itself declares its default.
        state.set_default_user(&ctx);
        let loaded = crate::config::device::load_device_file(&device_file_path(&git, "laptop")).unwrap();
        assert_eq!(loaded.default_user, None, "nothing must be written for an added device");
        assert!(state.users_view(&ctx).iter().all(|u| !u.is_default));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_scope_follows_the_pane_and_selection() {
        let (dir, home) = test_home("sync-scope");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("laptop", "alice");

        // Main menu (and plain mode): unscoped — every device, every user.
        state.active_pane = ActivePane::main_menu();
        assert_eq!(state.sync_scope(&ctx), SyncScope::All);

        // Devices pane with an added row selected: that device only.
        state.active_pane = ActivePane::devices();
        state.device_selected = Some(DeviceRow::Added("laptop".to_string()));
        assert_eq!(state.sync_scope(&ctx), SyncScope::Device("laptop".to_string()));

        // Devices pane with the local row selected: unscoped (no self-remote).
        state.device_selected = Some(DeviceRow::Local);
        assert_eq!(state.sync_scope(&ctx), SyncScope::All);

        // Users pane on an added device: the selected user pins that device.
        state.active_pane = ActivePane::users();
        state.device_selected = Some(DeviceRow::Added("laptop".to_string()));
        state.users_selected = Some("alice".to_string());
        assert_eq!(
            state.sync_scope(&ctx),
            SyncScope::User {
                device: "laptop".to_string(),
                user: "alice".to_string()
            }
        );

        // Users pane on the local device: the 's' key is not offered there
        // (no remote on the local device), but if a sync were triggered the
        // scope would fall back to unscoped.
        state.device_selected = Some(DeviceRow::Local);
        assert_eq!(state.sync_scope(&ctx), SyncScope::All);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn beacon(name: &str, ssh_key: &str, signing_key: &str) -> BeaconDevice {
        BeaconDevice {
            name: name.to_string(),
            signing_public_key: SigningPublicKeyB64::from(signing_key),
            ssh_public_key: SshPublicKey::from(ssh_key),
            ip: "10.0.0.9".to_string(),
            port: 22,
        }
    }

    fn known_device(name: &str, ssh_key: &str, signing_key: &str) -> Device {
        Device {
            name: DeviceName::new(name.to_string()).unwrap(),
            ssh_public_key: SshPublicKey::from(ssh_key),
            signing_public_key: SigningPublicKeyB64::from(signing_key),
            port: 22,
            port_explicit: false,
            default_user: None,
        }
    }

    fn state_with_known(state: &mut InteractiveState, device: &Device) {
        state.known_keys.insert(device.ssh_public_key.clone());
        state
            .key_to_device
            .insert(device.ssh_public_key.clone(), device.clone());
        state.pinned_signing_keys.insert(
            device.ssh_public_key.clone(),
            device.signing_public_key.clone(),
        );
    }

    /// A known device announcing with a different signing key falls under
    /// the new-signing-key super-state: its row is marked passively, no
    /// question is ever raised, and its beacons are ignored.
    #[test]
    fn new_signing_key_is_a_passive_super_state_not_a_question() {
        let (dir, home) = test_home("new-key-passive");
        let ssh_config = dir.join("ssh_config");
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let mut ctx = test_ctx(&home, &local_key, &ssh_config);
        ctx.dry_run = false; // handle_beacon only marks when not a dry run
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let zdev = known_device("zdev", "ssh-ed25519 AAAAzdev", "CCCCpinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        state_with_known(&mut state, &zdev);

        // laptop announces with a NEW signing key.
        assert!(state.handle_beacon(&ctx, beacon("laptop", "ssh-ed25519 AAAAlaptop", "BBBBnew")));
        assert_eq!(
            state
                .new_signing_keys
                .get(&laptop.ssh_public_key)
                .map(|k| k.as_str()),
            Some("BBBBnew")
        );
        // Never a blocking question, in the full-screen ui or plain mode.
        assert!(matches!(state.current_question(&ctx, false), Question::Idle(_)));
        assert!(matches!(state.current_question(&ctx, true), Question::Idle(_)));
        // The row carries the New super-state and leads the added group,
        // ahead of the plain added rows.
        let devices = state.devices_view(&ctx);
        let added: Vec<&UiDevice> = devices
            .iter()
            .filter(|d| d.section == DeviceSection::Added)
            .collect();
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].name, "laptop");
        assert_eq!(added[0].signing_key, SigningKeyState::New);
        assert_eq!(added[1].name, "zdev");
        assert_eq!(added[1].signing_key, SigningKeyState::Pinned);
        // A repeated beacon with the same key keeps the mark (no re-log)
        // and the device is still not processed as a known device.
        assert!(state.handle_beacon(&ctx, beacon("laptop", "ssh-ed25519 AAAAlaptop", "BBBBnew")));
        assert_eq!(state.known_ip.get(&laptop.ssh_public_key), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rejecting the new key records the rejected sub-state; trusting pins
    /// the presented key and clears the super-state.
    #[test]
    fn reject_then_trust_the_new_signing_key() {
        let (dir, home) = test_home("new-key-reject-trust");
        let ssh_config = dir.join("ssh_config");
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let mut ctx = test_ctx(&home, &local_key, &ssh_config);
        ctx.dry_run = false;
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        // test_state selects the added row "laptop".
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        state.handle_beacon(&ctx, beacon("laptop", "ssh-ed25519 AAAAlaptop", "BBBBnew"));
        assert_eq!(
            state.signing_key_state(&laptop.ssh_public_key),
            SigningKeyState::New
        );

        // 'n' on the row: the rejected sub-state, still marked.
        state.reject_selected_key(&ctx);
        assert_eq!(
            state.signing_key_state(&laptop.ssh_public_key),
            SigningKeyState::Rejected
        );
        assert!(state.new_signing_keys.contains_key(&laptop.ssh_public_key));

        // 't' on the row: the presented key is pinned, the super-state cleared.
        let (device, beacon_dev) = state
            .take_trust_selected_key()
            .expect("a new-key row is selected");
        assert_eq!(device.name.as_str(), "laptop");
        assert_eq!(beacon_dev.signing_public_key.as_str(), "BBBBnew");
        assert_eq!(
            state.signing_key_state(&laptop.ssh_public_key),
            SigningKeyState::Pinned
        );
        assert_eq!(
            state
                .pinned_signing_keys
                .get(&laptop.ssh_public_key)
                .map(|k| k.as_str()),
            Some("BBBBnew")
        );
        assert!(state.new_signing_keys.is_empty());
        assert!(state.rejected_signing_keys.is_empty());

        // With no added new-key row selected, the actions are no-ops.
        state.device_selected = Some(DeviceRow::Local);
        assert!(state.selected_new_key_device().is_none());
        assert!(state.take_trust_selected_key().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Dry run never marks the super-state: it only logs.
    #[test]
    fn dry_run_does_not_mark_new_signing_keys() {
        let (dir, home) = test_home("new-key-dry");
        let ssh_config = dir.join("ssh_config");
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let ctx = test_ctx(&home, &local_key, &ssh_config); // dry_run: true
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        assert!(state.handle_beacon(&ctx, beacon("laptop", "ssh-ed25519 AAAAlaptop", "BBBBnew")));
        assert!(state.new_signing_keys.is_empty());
        assert!(matches!(state.current_question(&ctx, false), Question::Idle(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A known device announcing a different name under the same SSH key
    /// renamed itself: its ~/.ssh/config Host block is renamed (block body
    /// preserved), so `ssh <new>` works and no orphan `Host <old>`
    /// lingers — even when the IP is unchanged and the beacon would
    /// otherwise be skipped silently.
    #[test]
    fn known_device_beacon_with_a_new_name_renames_the_ssh_host_block() {
        let (dir, home) = test_home("peer-beacon-rename");
        let ssh_config = dir.join("ssh_config");
        std::fs::write(
            &ssh_config,
            "Host keep\n    HostName 1.1.1.1\n\nHost laptop\n    HostName 10.0.0.9\n    Port 8022\n    User bob\n    IdentitiesOnly yes\n",
        )
        .unwrap();
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let mut ctx = test_ctx(&home, &local_key, &ssh_config);
        ctx.dry_run = false; // the rename really writes ~/.ssh/config
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        // Same IP as the beacon: stay on the silent known-device path.
        state
            .known_ip
            .insert(laptop.ssh_public_key.clone(), "10.0.0.9".to_string());

        // laptop announces itself as "thinkpad" now.
        assert!(state.handle_beacon(&ctx, beacon("thinkpad", "ssh-ed25519 AAAAlaptop", "AAAApinned")));
        let content = std::fs::read_to_string(&ssh_config).unwrap();
        assert!(
            content.contains("Host thinkpad\n    HostName 10.0.0.9\n    Port 8022\n    User bob\n    IdentitiesOnly yes\n"),
            "the alias follows the new name, the block body is preserved:\n{content}"
        );
        assert!(!content.contains("Host laptop"), "no orphan block lingers");
        assert!(content.contains("Host keep\n    HostName 1.1.1.1\n"), "unrelated block kept");
        // The in-memory record follows, so the row shows the new name and
        // repeated beacons do not re-trigger the rename.
        assert_eq!(
            state.key_to_device[&laptop.ssh_public_key].name.as_str(),
            "thinkpad"
        );
        let devices = state.devices_view(&ctx);
        assert!(
            devices
                .iter()
                .any(|d| d.section == DeviceSection::Added && d.name == "thinkpad")
        );
        assert!(state.handle_beacon(&ctx, beacon("thinkpad", "ssh-ed25519 AAAAlaptop", "AAAApinned")));
        assert_eq!(std::fs::read_to_string(&ssh_config).unwrap(), content, "idempotent");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Dry run only logs the peer rename: ~/.ssh/config is untouched (the
    /// in-memory name still follows, so the rename is not re-logged on
    /// every beacon).
    #[test]
    fn known_device_beacon_rename_in_dry_run_only_logs() {
        let (dir, home) = test_home("peer-beacon-rename-dry");
        let ssh_config = dir.join("ssh_config");
        std::fs::write(&ssh_config, "Host laptop\n    HostName 10.0.0.9\n").unwrap();
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let ctx = test_ctx(&home, &local_key, &ssh_config); // dry_run: true
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        state
            .known_ip
            .insert(laptop.ssh_public_key.clone(), "10.0.0.9".to_string());

        assert!(state.handle_beacon(&ctx, beacon("thinkpad", "ssh-ed25519 AAAAlaptop", "AAAApinned")));
        assert_eq!(
            std::fs::read_to_string(&ssh_config).unwrap(),
            "Host laptop\n    HostName 10.0.0.9\n",
            "dry run must not write ~/.ssh/config"
        );
        assert_eq!(
            state.key_to_device[&laptop.ssh_public_key].name.as_str(),
            "thinkpad",
            "the in-memory name still follows the announced rename"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A peer rename onto a name another Host block already uses is
    /// refused (no merging of two blocks): the old alias stays.
    #[test]
    fn known_device_beacon_rename_onto_a_taken_host_is_refused() {
        let (dir, home) = test_home("peer-beacon-rename-clash");
        let ssh_config = dir.join("ssh_config");
        let original = "Host laptop\n    HostName 10.0.0.9\n\nHost thinkpad\n    HostName 5.5.5.5\n";
        std::fs::write(&ssh_config, original).unwrap();
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let mut ctx = test_ctx(&home, &local_key, &ssh_config);
        ctx.dry_run = false;
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        state
            .known_ip
            .insert(laptop.ssh_public_key.clone(), "10.0.0.9".to_string());

        assert!(state.handle_beacon(&ctx, beacon("thinkpad", "ssh-ed25519 AAAAlaptop", "AAAApinned")));
        assert_eq!(
            std::fs::read_to_string(&ssh_config).unwrap(),
            original,
            "the rename must not merge the two blocks"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An announced name that would break the Host pattern list
    /// (whitespace, wildcards, ...) never reaches ~/.ssh/config.
    #[test]
    fn known_device_beacon_with_an_invalid_name_leaves_the_block() {
        let (dir, home) = test_home("peer-beacon-rename-invalid");
        let ssh_config = dir.join("ssh_config");
        std::fs::write(&ssh_config, "Host laptop\n    HostName 10.0.0.9\n").unwrap();
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAlocal");
        let mut ctx = test_ctx(&home, &local_key, &ssh_config);
        ctx.dry_run = false;
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &laptop);
        state
            .known_ip
            .insert(laptop.ssh_public_key.clone(), "10.0.0.9".to_string());

        assert!(state.handle_beacon(&ctx, beacon("bad name", "ssh-ed25519 AAAAlaptop", "AAAApinned")));
        assert_eq!(
            std::fs::read_to_string(&ssh_config).unwrap(),
            "Host laptop\n    HostName 10.0.0.9\n"
        );
        assert_eq!(
            state.key_to_device[&laptop.ssh_public_key].name.as_str(),
            "laptop",
            "an invalid announced name must not even update the in-memory record"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Post-sync detection: same SSH key under a new name in the pulled
    /// device files counts as a rename only when the rename really
    /// arrived in the git layer (old directory gone, new one present) —
    /// an in-memory name that got ahead of the disk must not be reverted.
    #[test]
    fn synced_renames_detects_only_git_layer_renames() {
        let (dir, home) = test_home("synced-renames");
        let root = root_config_dir(&home);
        let key = SshPublicKey::from("ssh-ed25519 AAAAlaptop");
        let laptop = known_device("laptop", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let thinkpad = known_device("thinkpad", "ssh-ed25519 AAAAlaptop", "AAAApinned");
        let mut state = test_state("laptop", "alice");
        state_with_known(&mut state, &thinkpad);
        let mut old = HashMap::new();
        old.insert(key.clone(), laptop.clone());

        // Nothing in the git layer yet: no rename counted.
        assert!(state.synced_renames(&old, &root).is_empty());

        // The rename arrived: devices/thinkpad/device.json present, the old
        // directory gone.
        write_device_json(&root.join(GIT_DIR), "thinkpad", &key, None);
        assert_eq!(
            state.synced_renames(&old, &root),
            vec![(key.clone(), "laptop".to_string(), "thinkpad".to_string())]
        );

        // The old directory still in git/: the rename did not arrive (the
        // in-memory name merely got ahead of the disk via a beacon) — not
        // counted, so the ssh block is not reverted.
        let old_dir = root.join(GIT_DIR).join("devices").join("laptop");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(old_dir.join(DEVICE_FILE), "{}").unwrap();
        assert!(state.synced_renames(&old, &root).is_empty());

        // Same name on both sides: not a rename.
        let mut old_same = HashMap::new();
        old_same.insert(key.clone(), thinkpad.clone());
        std::fs::remove_dir_all(&old_dir).unwrap();
        assert!(state.synced_renames(&old_same, &root).is_empty());

        // A key unknown to `old` (newly added device): not a rename.
        assert!(state.synced_renames(&HashMap::new(), &root).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn queued_peer(state: &mut InteractiveState, key: &SshPublicKey, fingerprint: &str) {
        state.pending_devices.push_back(BeaconDevice {
            name: "peer".to_string(),
            signing_public_key: SigningPublicKeyB64::from("AAAA"),
            ssh_public_key: key.clone(),
            ip: "10.0.0.9".to_string(),
            port: 22,
        });
        state.pending_keys.insert(key.clone());
        state
            .pending_fingerprints
            .insert(key.clone(), fingerprint.to_string());
    }

    #[test]
    fn detected_device_add_arms_a_fingerprint_confirmation() {
        let (dir, home) = test_home("confirm-add");
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &local_key, &ssh_config);
        let mut state = test_state("laptop", "alice");

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakePeer");
        queued_peer(&mut state, &key, "SHA256:peerfp");
        state.device_selected = Some(DeviceRow::Detected(key.clone()));

        // Full-screen ui, nothing armed: no question — 'a' alone no longer
        // adds the device silently.
        assert!(matches!(state.current_question(&ctx, false), Question::Idle(_)));

        // Arming the add (key 'a' on the detected row) opens the
        // confirmation question, carrying name, ip and fingerprint.
        state.ask_add_selected();
        match state.current_question(&ctx, false) {
            Question::ConfirmDeviceKey(_, name, ip, fingerprint) => {
                assert_eq!(name, "peer");
                assert_eq!(ip, "10.0.0.9");
                assert_eq!(fingerprint, "SHA256:peerfp");
            }
            other => panic!("expected ConfirmDeviceKey, got '{}'", other.def().title),
        }

        // Ignoring (the question's 'n') clears the confirmation, drops the
        // device from the queue and rejects its key for the rest of the run.
        state.ignore_selected();
        assert!(matches!(state.current_question(&ctx, false), Question::Idle(_)));
        assert!(state.pending_devices.is_empty());
        assert!(state.rejected_keys.contains(&key));
        assert!(state.confirm_add.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_flow_saves_and_ends_the_session_on_change() {
        let (dir, home) = test_home("settings-change");
        let root = root_config_dir(&home);
        std::fs::create_dir_all(&root).unwrap();
        crate::config::settings::save_default_global_settings(&root).unwrap();
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("laptop", "alice");
        state.config_input = Some(ConfigInput::UdpPort);

        // Step 1: a valid port moves the flow to the wait_secs question.
        assert!(!state.settings_udp_port(&ctx, "4243".to_string()));
        assert_eq!(state.config_input, Some(ConfigInput::WaitSecs));
        assert_eq!(state.pending_udp_port, Some(4243));
        // Step 2: an empty wait_secs keeps the current value; the udp_port
        // change is saved (local-only settings.json) and the session ends
        // so the next start applies it.
        assert!(state.settings_wait_secs(&ctx, String::new()));
        let saved = crate::config::settings::load_global_settings(&root);
        assert_eq!(saved.udp_port, 4243);
        assert_eq!(saved.wait_secs, 10);
        assert_eq!(state.exit_label, "restart");
        assert_eq!(state.config_input, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_flow_reasks_on_invalid_input_and_stays_on_unchanged() {
        let (dir, home) = test_home("settings-invalid");
        let root = root_config_dir(&home);
        std::fs::create_dir_all(&root).unwrap();
        crate::config::settings::save_default_global_settings(&root).unwrap();
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("laptop", "alice");
        state.config_input = Some(ConfigInput::UdpPort);

        // Invalid port: stays on the udp_port question.
        assert!(!state.settings_udp_port(&ctx, "abc".to_string()));
        assert_eq!(state.config_input, Some(ConfigInput::UdpPort));
        assert_eq!(state.pending_udp_port, None);
        // Same port + empty wait_secs: nothing changed, the session stays.
        assert!(!state.settings_udp_port(&ctx, "4242".to_string()));
        assert!(!state.settings_wait_secs(&ctx, String::new()));
        assert_eq!(state.exit_label, "quit");
        let saved = crate::config::settings::load_global_settings(&root);
        assert_eq!(saved.udp_port, 4242);
        assert_eq!(saved.wait_secs, 10);
        // Invalid wait_secs: stays on the wait_secs question.
        state.config_input = Some(ConfigInput::WaitSecs);
        assert!(!state.settings_wait_secs(&ctx, "0".to_string()));
        assert_eq!(state.config_input, Some(ConfigInput::WaitSecs));
        // Dry run: a change is not saved and the session stays.
        ctx.dry_run = true;
        state.pending_udp_port = Some(4243);
        assert!(!state.settings_wait_secs(&ctx, String::new()));
        assert_eq!(crate::config::settings::load_global_settings(&root).udp_port, 4242);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_editors_are_skipped_in_dry_run() {
        let (dir, home) = test_home("config-dry-run");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config); // dry_run: true
        let mut state = test_state("laptop", "alice");
        let mut ui = ui::Ui::start(true);
        assert!(!state.handle_action(&ctx, &mut ui, Action::EditSettings));
        assert!(!state.handle_action(&ctx, &mut ui, Action::EditLocalPort));
        assert_eq!(state.config_input, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_port_is_refused_when_the_local_device_is_not_shared() {
        let (dir, home) = test_home("port-not-shared");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("testhost", "alice");
        state.device_selected = Some(DeviceRow::Local);
        state.config_input = Some(ConfigInput::LocalPort);

        // No device.json in the git layer: refused, session stays.
        assert!(!state.set_local_port(&ctx, "8022".to_string()));
        assert_eq!(state.config_input, None);
        assert_eq!(state.exit_label, "quit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_mode_add_question_carries_the_fingerprint() {
        let (dir, home) = test_home("plain-add-fp");
        let local_key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &local_key, &ssh_config);
        ctx.dry_run = false; // the plain-mode add question is skipped in dry run
        let mut state = test_state("laptop", "alice");

        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakePeer");
        queued_peer(&mut state, &key, "SHA256:peerfp");

        match state.current_question(&ctx, true) {
            Question::AddDevice(_, name, ip, fingerprint) => {
                assert_eq!(name, "peer");
                assert_eq!(ip, "10.0.0.9");
                assert_eq!(fingerprint, "SHA256:peerfp");
            }
            other => panic!("expected AddDevice, got '{}'", other.def().title),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn local_port_is_written_to_the_local_device_json() {
        let (dir, home) = test_home("port-set");
        let root = root_config_dir(&home);
        let git = root.join(GIT_DIR);
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        write_device_json(&git, "testhost", &key, None);
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false; // ctx.local_port stays 22
        let mut state = test_state("testhost", "alice");
        state.device_selected = Some(DeviceRow::Local);
        state.config_input = Some(ConfigInput::LocalPort);

        // The commit fails in this test env (no git repo) and is only
        // logged; the device.json write itself must succeed.
        assert!(state.set_local_port(&ctx, "8022".to_string()));
        let loaded =
            crate::config::device::load_device_file(&device_file_path(&git, "testhost")).unwrap();
        assert_eq!(loaded.port, 8022);
        assert!(loaded.port_explicit);
        assert_eq!(state.exit_label, "restart");
        // Same value again: unchanged, the session stays.
        ctx.local_port = 8022;
        state.config_input = Some(ConfigInput::LocalPort);
        assert!(!state.set_local_port(&ctx, "8022".to_string()));
        assert_eq!(state.exit_label, "restart"); // set by the previous change
        // Invalid input: flow closed, nothing written.
        state.config_input = Some(ConfigInput::LocalPort);
        assert!(!state.set_local_port(&ctx, "abc".to_string()));
        assert_eq!(state.config_input, None);
        let loaded =
            crate::config::device::load_device_file(&device_file_path(&git, "testhost")).unwrap();
        assert_eq!(loaded.port, 8022, "invalid input must not rewrite the file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_local_action_is_refused_when_the_local_device_is_not_shared() {
        let (dir, home) = test_home("rename-not-shared");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let mut state = test_state("testhost", "alice");
        let mut ui = ui::Ui::start(true);
        // No devices/testhost/device.json in the git layer: the rename key
        // is not even advertised then, and the handler refuses as well.
        assert!(!state.handle_action(&ctx, &mut ui, Action::RenameLocal));
        assert!(state.local_rename.is_none());
        // Dry run: skipped without touching the configuration.
        ctx.dry_run = true;
        assert!(!state.handle_action(&ctx, &mut ui, Action::RenameLocal));
        assert!(state.local_rename.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_rename_shows_the_rename_question_with_the_suggestion() {
        let (dir, home) = test_home("rename-question");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config);
        let mut state = test_state("testhost", "alice");
        state.local_rename = Some("testhost-2".to_string());
        match state.current_question(&ctx, false) {
            Question::Rename(_, name, suggested) => {
                assert_eq!(name, "testhost", "the question names the local device");
                assert_eq!(suggested, "testhost-2");
            }
            other => panic!("expected Rename, got '{}'", other.def().title),
        }
        assert!(state.current_question(&ctx, false).is_text_input());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_action_routes_to_the_local_rename_and_skip_cancels_it() {
        let (dir, home) = test_home("rename-route");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let ctx = test_ctx(&home, &key, &ssh_config); // dry_run: true
        let mut state = test_state("testhost", "alice");
        let mut ui = ui::Ui::start(true);

        // A submitted name with a pending local rename goes to
        // rename_local (dry run: skipped, the pending question cleared).
        state.local_rename = Some("testhost-2".to_string());
        assert!(!state.handle_action(&ctx, &mut ui, Action::Rename("some-name".to_string())));
        assert!(state.local_rename.is_none(), "the rename question is consumed");

        // Esc cancels a pending local rename.
        state.local_rename = Some("testhost-2".to_string());
        assert!(!state.handle_action(&ctx, &mut ui, Action::SkipRename));
        assert!(state.local_rename.is_none());

        // The same name is a no-op, without ending the session.
        state.local_rename = Some("testhost-2".to_string());
        assert!(!state.rename_local(&ctx, "testhost".to_string()));
        assert!(state.local_rename.is_none());
        assert_eq!(state.exit_label, "quit");

        // Dry run never applies a rename.
        state.local_rename = Some("testhost-2".to_string());
        assert!(!state.rename_local(&ctx, "brand-new-name".to_string()));
        assert!(state.local_rename.is_none());
        assert_eq!(state.exit_label, "quit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_rename_suggests_the_current_name_not_old_dash_2() {
        let (dir, home) = test_home("rename-suggest-current");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        // The local device is in the shared configuration: its own
        // devices/testhost/device.json makes the current name count as
        // taken — by the device itself.
        let root = root_config_dir(&home);
        write_device_json(&root.join(GIT_DIR), "testhost", &key, None);
        assert!(
            device_name_taken("testhost", &home, &ssh_config),
            "the current name counts as taken by the device itself"
        );

        let mut state = test_state("testhost", "alice");
        let mut ui = ui::Ui::start(true);
        assert!(!state.handle_action(&ctx, &mut ui, Action::RenameLocal));
        assert_eq!(
            state.local_rename.as_deref(),
            Some("testhost"),
            "the suggestion is the current name, so an empty answer keeps it"
        );

        // The question renders with that suggestion.
        match state.current_question(&ctx, false) {
            Question::Rename(_, name, suggested) => {
                assert_eq!(name, "testhost");
                assert_eq!(suggested, "testhost");
            }
            other => panic!("expected Rename, got '{}'", other.def().title),
        }

        // An empty answer submits the suggestion: a no-op, not a rename to
        // testhost-2, and the session keeps running.
        assert!(!state.rename_local(&ctx, "testhost".to_string()));
        assert!(state.local_rename.is_none());
        assert_eq!(state.exit_label, "quit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_rename_reasks_with_the_current_name_after_an_invalid_name() {
        let (dir, home) = test_home("rename-invalid-suggest");
        let key = SshPublicKey::from("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeLocal");
        let ssh_config = dir.join("ssh_config");
        let mut ctx = test_ctx(&home, &key, &ssh_config);
        ctx.dry_run = false;
        let root = root_config_dir(&home);
        write_device_json(&root.join(GIT_DIR), "testhost", &key, None);

        let mut state = test_state("testhost", "alice");
        state.local_rename = Some("testhost-2".to_string());
        // An invalid name re-asks; the new suggestion is the current name
        // (empty = keep it), not `<old>-2`.
        assert!(!state.rename_local(&ctx, "bad name".to_string()));
        assert_eq!(state.local_rename.as_deref(), Some("testhost"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

