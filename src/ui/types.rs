//! UI types: events, levels, devices, questions, and actions.

use crossterm::event::KeyCode;

/// What a bound key does when pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The key produces this action for the interactive loop.
    Action(Action),
    /// The key submits the text being typed (rename, temporary user).
    SubmitInput,
    /// The key is handled internally by the ui (navigation, scrolling,
    /// help panel, text capture): it produces no action.
    Internal,
}

/// A key binding: the physical key, how it displays, and what it does.
///
/// This is the single source of truth for key handling: the hint lines
/// are built from these tables, and a key press is resolved by looking
/// it up in the same table. A key that is not listed is not handled,
/// so a hint can never advertise a key that does nothing, and a key can
/// never work without being advertised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub key: KeyCode,
    pub label: &'static str,
    pub description: &'static str,
    pub effect: Effect,
}

impl KeyBinding {
    pub const fn new(key: KeyCode, label: &'static str, description: &'static str, effect: Effect) -> Self {
        Self { key, label, description, effect }
    }

    pub const fn internal(key: KeyCode, label: &'static str, description: &'static str) -> Self {
        Self { key, label, description, effect: Effect::Internal }
    }
}

/// The one key that works in every pane state: help. `bindings()` in
/// ui::keys appends it to every pane's key list.
pub const HELP_KEY: KeyBinding = KeyBinding::internal(KeyCode::Char('?'), "?", "help");

/// Keys that work while the help panel is open. Esc is the only key
/// that closes it; `?` opens it from any pane (HELP_KEY) but does not
/// close it.
pub static HELP_BINDINGS: &[KeyBinding] = &[
    KeyBinding::internal(KeyCode::Up, "Up", "scroll help"),
    KeyBinding::internal(KeyCode::Down, "Down", "scroll help"),
    KeyBinding::internal(KeyCode::PageUp, "PgUp", "scroll help"),
    KeyBinding::internal(KeyCode::PageDown, "PgDn", "scroll help"),
    KeyBinding::internal(KeyCode::Esc, "Esc", "close"),
];

/// Render a binding list as a hint line body: `[key] desc   [key] desc`.
pub fn bindings_hint_text(bindings: &[KeyBinding]) -> String {
    bindings
        .iter()
        .map(|b| format!("[{}] {}", b.label, b.description))
        .collect::<Vec<_>>()
        .join("   ")
}

/// A hint entry for the action bar: one or more equivalent keys that
/// trigger the same action, shown as `[Enter/Right] fullscreen`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    /// Key labels joined with `/`, e.g. "Enter/Right".
    pub keys: String,
    /// What the key does, e.g. "fullscreen".
    pub description: &'static str,
}

/// Pane definition: name. The keys of a pane come from the navigation
/// state's binding table, not from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub name: &'static str,
}

/// Question definition: title and its key bindings
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuestionDef {
    pub title: &'static str,
    pub bindings: &'static [KeyBinding],
}

/// A message for the ui, buffered through the log channel.
pub enum UiEvent {
    /// General message: activity pane (full-screen ui) or stdout.
    Global(String),
    /// UiDevice-specific message: animated status on the device's row.
    UiDevice {
        /// SSH public key: identifies the device's row.
        key: String,
        name: String,
        level: Level,
        /// Short status shown on the row (the row already shows the name).
        msg: String,
        /// Long form for plain mode, and for security messages mirrored
        /// into the activity pane.
        detail: Option<String>,
    },
    /// Beacon received from a device: animate its row even when the
    /// beacon changes nothing (known device, same IP). No text output.
    Pulse {
        /// SSH public key: identifies the device's row.
        key: String,
    },
}

/// Which section of the Devices pane a row belongs to. The Devices pane
/// is one list, each section under its divider row: localhost (the local
/// device), then added (known) devices, then detected (pending) ones.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeviceSection {
    /// The device regroup is running on (always the first row).
    Local,
    /// A device in the configuration (added).
    Added,
    /// A device announced but not yet accepted (detected).
    Detected,
}

impl DeviceSection {
    /// Label of the divider row introducing this section of the
    /// Devices pane.
    pub fn label(&self) -> &'static str {
        match self {
            DeviceSection::Local => "localhost",
            DeviceSection::Added => "added",
            DeviceSection::Detected => "detected",
        }
    }

    /// Idle status text of a row in this section, when it has no
    /// animated message.
    pub fn idle_status(&self) -> &'static str {
        match self {
            DeviceSection::Local => "this device",
            DeviceSection::Added => "known",
            DeviceSection::Detected => "detected",
        }
    }
}

/// Super-state of an added device's signing key, shown passively in the
/// Devices pane — never as a blocking question. A device that is already
/// added but presents a new signing key (reinstall or spoofing) sits in
/// the `── new signing key ──` group, ahead of the plain added rows, until
/// the user trusts (`t`) or rejects (`n`) the key from its row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SigningKeyState {
    /// Beacons verify against the pinned key (or no key is pinned yet:
    /// the local and detected rows).
    Pinned,
    /// The added device presents a new, not-yet-trusted signing key.
    New,
    /// The user rejected the presented key; its beacons are ignored.
    Rejected,
}

impl SigningKeyState {
    /// Idle status text of an added row in this state, when it has no
    /// animated message.
    pub fn idle_status(&self) -> &'static str {
        match self {
            SigningKeyState::Pinned => "known",
            SigningKeyState::New => "NEW signing key — reinstall or spoofing?",
            SigningKeyState::Rejected => "signing key rejected",
        }
    }
}

/// New navigation model (docs/navigation.md).
///
/// The user is virtually at the center of the screen.
/// Arrows move directionally: Up (Devices, the single device list on top
/// of the dashboard), Down (Logs, below).
/// Enter goes deeper, Esc goes back.
/// Users sub-panel is nested inside Devices (reached by Right/Enter from
/// Devices with the local or an added device selected).
///
/// Navigation focus: which direction from center.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavFocus {
    /// At center, no panel engaged - all panels visible (overview)
    Center,
    /// Focus on the Devices panel (up from center)
    Devices,
    /// Focus on Users sub-panel (nested inside Devices, right from Devices fullscreen)
    Users,
    /// Focus on Logs panel (down from center)
    Logs,
}

/// Navigation depth: how engaged we are with the focused panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavDepth {
    /// Panel is selected/highlighted (first step from center)
    Selected,
    /// Panel is fullscreen (second step from center)
    Fullscreen,
}

/// Complete navigation state: focus + depth.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Navigation {
    pub focus: NavFocus,
    pub depth: Option<NavDepth>,
}

impl Default for NavFocus {
    fn default() -> Self {
        NavFocus::Center
    }
}

impl Navigation {
    /// Create overview state (center, no panel engaged).
    pub const fn overview() -> Self {
        Self {
            focus: NavFocus::Center,
            depth: None,
        }
    }

    /// Check if this is the overview state.
    pub fn is_overview(&self) -> bool {
        self.focus == NavFocus::Center && self.depth.is_none()
    }

    /// Check if a panel is at Selected depth.
    pub fn is_selected(&self) -> bool {
        self.depth == Some(NavDepth::Selected)
    }

    /// Check if a panel is at Fullscreen depth.
    pub fn is_fullscreen(&self) -> bool {
        self.depth == Some(NavDepth::Fullscreen)
    }

    /// Check if we're in the Users sub-panel.
    pub fn in_users(&self) -> bool {
        self.focus == NavFocus::Users
    }

    /// Check if we're in the Logs panel.
    pub fn in_logs(&self) -> bool {
        self.focus == NavFocus::Logs
    }

    /// Handle a navigation key press, return the new navigation state.
    ///
    /// `selected_section` is the section of the selected row in the
    /// Devices pane, and `has_users` whether that device has at least one
    /// user: from the Devices pane, the local row and an added device row
    /// open the Users sub-panel (a detected row has no users yet) — but
    /// only when the device has users; with none, the Users pane is not
    /// reachable. On any other row Right/Enter do nothing.
    pub fn handle_key(self, key: KeyCode, selected_section: Option<DeviceSection>, has_users: bool) -> Self {
        use KeyCode::*;
        use NavDepth::*;
        use NavFocus::*;

        match (self.focus, self.depth, key) {
            // From Center (overview) - panels are always navigable, even
            // when empty. The Devices panel is above the center, the Logs
            // panel below: Up/Right and Down point at them.
            (Center, None, Up | Right) => Navigation { focus: Devices, depth: Some(Selected) },
            (Center, None, Down) => Navigation { focus: Logs, depth: Some(Selected) },
            (Center, None, Left) | (Center, None, Enter) | (Center, None, Esc) => self,

            // Esc always goes back. From the Devices/Users panes Left also
            // goes back: Up/Down are consumed by the row lists (the
            // documented exception), so they cannot exit the pane.
            (Devices, Some(Selected), Esc | Left) => Navigation::overview(),
            (Users, Some(Selected), Esc | Left) => Navigation { focus: Devices, depth: Some(Selected) },
            (Logs, Some(Selected), Esc) => Navigation::overview(),
            (Logs, Some(Fullscreen), Esc) => Navigation { focus: Logs, depth: Some(Selected) },

            // Right/Enter open the Users sub-panel when the local or an
            // added device row is selected (a detected row has no users
            // yet) and that device has at least one user — with no users
            // the Users pane is not reachable. The Devices pane has no
            // fullscreen mode anymore: the Logs pane is a small
            // always-visible strip, so the Devices pane is always big.
            (Devices, Some(Selected), Right | Enter) => match selected_section {
                Some(DeviceSection::Local | DeviceSection::Added) if has_users => {
                    Navigation { focus: Users, depth: Some(Selected) }
                }
                _ => self,
            },

            // Logs pane (below center): Down/Enter zoom it fullscreen.
            (Logs, Some(Selected), Down | Enter) => Navigation { focus: Logs, depth: Some(Fullscreen) },
            (Logs, Some(Selected), Up) => Navigation::overview(),

            // Note: in Logs/Fullscreen, Up/Down scroll the content (handled
            // outside handle_key); only Esc exits fullscreen logs.

            // Other cases: no navigation change
            _ => self,
        }
    }

    /// Get list navigation action for Up/Down in lists.
    /// Only returns actions when a list pane is focused (Selected depth).
    pub fn list_nav_action(&self, key: KeyCode) -> Option<Action> {
        use KeyCode::*;

        // List navigation only works when the list pane is focused
        if self.depth != Some(NavDepth::Selected) {
            return None;
        }

        match (self.focus, key) {
            (NavFocus::Devices, Up) => Some(Action::DevicesSelectPrev),
            (NavFocus::Devices, Down) => Some(Action::DevicesSelectNext),
            (NavFocus::Users, Up) => Some(Action::UsersSelectPrev),
            (NavFocus::Users, Down) => Some(Action::UsersSelectNext),
            _ => None,
        }
    }

    /// Get the corresponding ActivePane for this navigation state.
    /// The Devices and Users panes are shown as soon as they are focused
    /// (the Devices pane has no fullscreen mode); the Logs pane only
    /// fills the screen at Fullscreen depth — at Selected depth the
    /// dashboard stays up with the Logs strip highlighted.
    pub fn active_pane(&self) -> ActivePane {
        match (self.focus, self.depth) {
            (NavFocus::Center, _) => ActivePane::main_menu(),
            (NavFocus::Devices, Some(_)) => ActivePane::devices(),
            (NavFocus::Users, Some(_)) => ActivePane::users(),
            (NavFocus::Logs, Some(NavDepth::Fullscreen)) => ActivePane::logs(),
            _ => ActivePane::main_menu(),
        }
    }

}

/// The extra context the key dictionary of a pane state depends on,
/// beyond `(focus, depth)`: which row is selected in the Devices pane
/// (drives the action keys of the fullscreen Devices pane) and, in the
/// Users pane, whether the selected user row is an external (incoming
/// connection) row.
#[derive(Clone, Copy, Debug)]
pub struct PaneKeyCtx {
    pub selected_section: Option<DeviceSection>,
    /// Whether the local device is in the shared configuration — drives
    /// the localhost row's keys (add vs remove from the shared config).
    pub local_in_config: bool,
    /// Whether the selected Users row is an external row (an incoming
    /// connection of the localhost device) — drives the revoke key.
    pub user_external: bool,
    /// Whether the device selected in the Devices pane has at least one
    /// user — drives the Right/Enter entry into the Users sub-panel: with
    /// no users the pane is not reachable, so the entry keys are not
    /// offered.
    pub has_users: bool,
    /// Whether the selected added row presents a new (untrusted) signing
    /// key — drives the trust/reject keys (`t`/`n`) on that row.
    pub selected_new_key: bool,
}

/// The key dictionary of a pane state: every key that works in
/// `(focus, depth)`, navigation and command keys alike, in one list.
/// `bindings()` in ui::keys appends the one global key (help) on top.
///
/// This is the single source of truth for the pane states: the hint
/// lines and the key dispatch are both derived from these lists, so a
/// key that is not listed here is not handled.
///
/// Pick the key table of a Devices-pane row with or without the Users
/// entry keys (Right/Enter): the Users sub-panel is only reachable when
/// the selected device has at least one user, so with no users the entry
/// keys are left out (never advertised, never handled).
const fn with_users_entry(
    has_users: bool,
    with: &'static [KeyBinding],
    without: &'static [KeyBinding],
) -> &'static [KeyBinding] {
    if has_users {
        with
    } else {
        without
    }
}

pub fn pane_keys(focus: NavFocus, depth: Option<NavDepth>, ctx: PaneKeyCtx) -> &'static [KeyBinding] {
    use NavDepth::*;
    use NavFocus::*;
    match (focus, depth) {
        (Center, None) => CENTER_KEYS,
        (Center, Some(Selected)) => &[],
        (Center, Some(Fullscreen)) => &[],
        (Devices, None) => &[],
        // The Devices pane is always big (the Logs pane is a small
        // strip), so focusing it already activates the row list.
        (Devices, Some(Selected)) => match ctx.selected_section {
            Some(DeviceSection::Added) => {
                // An added row presenting a new signing key additionally
                // offers the rotation decision (trust/reject) — taken
                // from the row, never via a blocking question.
                if ctx.selected_new_key {
                    with_users_entry(
                        ctx.has_users,
                        DEVICES_ADDED_NEW_KEY_KEYS,
                        DEVICES_ADDED_NEW_KEY_NO_USERS_KEYS,
                    )
                } else {
                    with_users_entry(ctx.has_users, DEVICES_ADDED_KEYS, DEVICES_ADDED_NO_USERS_KEYS)
                }
            }
            Some(DeviceSection::Detected) => DEVICES_DETECTED_KEYS,
            // The localhost row offers add or remove from the shared
            // configuration, depending on its membership.
            Some(DeviceSection::Local) => {
                if ctx.local_in_config {
                    with_users_entry(
                        ctx.has_users,
                        DEVICES_LOCAL_ADDED_KEYS,
                        DEVICES_LOCAL_ADDED_NO_USERS_KEYS,
                    )
                } else {
                    with_users_entry(
                        ctx.has_users,
                        DEVICES_LOCAL_NOT_ADDED_KEYS,
                        DEVICES_LOCAL_NOT_ADDED_NO_USERS_KEYS,
                    )
                }
            }
            _ => with_users_entry(
                ctx.has_users,
                DEVICES_LOCAL_NOT_ADDED_KEYS,
                DEVICES_LOCAL_NOT_ADDED_NO_USERS_KEYS,
            ),
        },
        (Devices, Some(Fullscreen)) => &[],
        (Users, None) => &[],
        (Users, Some(Selected)) => {
            // An external row (incoming connection of the localhost
            // device) only offers revoke.
            if ctx.user_external {
                USERS_EXTERNAL_KEYS
            // On the localhost device no install/remove/remove-user key:
            // connecting to the current device is nonsense, and only the
            // current user's own data may be edited there.
            } else if ctx.selected_section == Some(DeviceSection::Local) {
                USERS_LOCAL_KEYS
            } else {
                USERS_KEYS
            }
        }
        (Users, Some(Fullscreen)) => &[],
        (Logs, None) => &[],
        (Logs, Some(Selected)) => LOGS_SELECTED_KEYS,
        (Logs, Some(Fullscreen)) => LOGS_FULLSCREEN_KEYS,
    }
}

use KeyCode::*;

/// The main menu (overview): navigation plus the **global actions** —
/// everything that is not specific to a device or a user (sync, wipe,
/// setup-cd, settings). A selected device row or user row offers
/// only its own specific actions instead (see the pane tables below).
static CENTER_KEYS: &[KeyBinding] = &[
    // The Devices panel is above the center, the Logs panel below.
    KeyBinding::internal(Up, "Up", "devices"),
    KeyBinding::internal(Right, "Right", "devices"),
    KeyBinding::internal(Down, "Down", "logs"),
    // Global actions, available from the main menu.
    KeyBinding::new(Char('s'), "s", "sync", Effect::Action(Action::Sync)),
    KeyBinding::new(Char('w'), "w", "wipe", Effect::Action(Action::WipeMode)),
    KeyBinding::new(Char('c'), "c", "setup-cd", Effect::Action(Action::SetupCdMode)),
    KeyBinding::new(Char('p'), "p", "settings", Effect::Action(Action::EditSettings)),
    // Quit is only offered on the main menu (overview).
    KeyBinding::new(Char('q'), "q", "quit", Effect::Action(Action::Quit)),
];

/// Focused Devices pane, local row selected, local device NOT in the
/// shared configuration: it can be added back (key 'a' — plain "add", the
/// data stays recoverable in git history, unlike a device deletion), and
/// its own SSH port is editable (key 'p' — the local device's own
/// device.json). No rename key here: with no `devices/<name>/` in the git
/// layer yet, there is nothing to rename. The Users sub-panel
/// (Right/Enter) shows the local device's own users.
/// No add-user key here: a temporary user configures an outgoing
/// connection, and connecting to the current device is nonsense — the
/// local device's users are the local users (the current one is pinned).
/// Global actions (sync, wipe, ...) are not repeated here — they live on
/// the main menu.
static DEVICES_LOCAL_NOT_ADDED_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::internal(Enter, "Enter", "users"),
    KeyBinding::internal(Right, "Right", "users"),
    KeyBinding::new(Char('a'), "a", "add", Effect::Action(Action::AddLocalToConfig)),
    KeyBinding::new(Char('p'), "p", "port", Effect::Action(Action::EditLocalPort)),
];

/// Same as [`DEVICES_LOCAL_NOT_ADDED_KEYS`] but without the Users entry
/// keys: with no users on the local device the Users sub-panel is not
/// reachable, so Right/Enter are not offered.
static DEVICES_LOCAL_NOT_ADDED_NO_USERS_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('a'), "a", "add", Effect::Action(Action::AddLocalToConfig)),
    KeyBinding::new(Char('p'), "p", "port", Effect::Action(Action::EditLocalPort)),
];

/// Focused Devices pane, local row selected, local device in the shared
/// configuration: it can be removed from it (key 'r' — plain "remove",
/// not 'd' "delete": the local files stay recoverable in git history, and
/// ~/.ssh/config / known_hosts are untouched — the local device has no
/// such traces), renamed (key 'n' — the SHARED name: `devices/<name>/`
/// is moved and committed in the git layer, so peers follow on the next
/// sync and beacons announce the new name; only the ~/.ssh/config Host
/// alias and the `tmp/` overlay stay local to this machine — and only
/// the local device may be renamed: a device only writes inside its own
/// directory), and its own SSH port is editable (key 'p').
static DEVICES_LOCAL_ADDED_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::internal(Enter, "Enter", "users"),
    KeyBinding::internal(Right, "Right", "users"),
    KeyBinding::new(Char('r'), "r", "remove", Effect::Action(Action::RemoveLocalFromConfig)),
    KeyBinding::new(Char('n'), "n", "rename (shared)", Effect::Action(Action::RenameLocal)),
    KeyBinding::new(Char('p'), "p", "port", Effect::Action(Action::EditLocalPort)),
];

/// Same as [`DEVICES_LOCAL_ADDED_KEYS`] but without the Users entry keys:
/// with no users on the local device the Users sub-panel is not reachable,
/// so Right/Enter are not offered.
static DEVICES_LOCAL_ADDED_NO_USERS_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('r'), "r", "remove", Effect::Action(Action::RemoveLocalFromConfig)),
    KeyBinding::new(Char('n'), "n", "rename (shared)", Effect::Action(Action::RenameLocal)),
    KeyBinding::new(Char('p'), "p", "port", Effect::Action(Action::EditLocalPort)),
];

/// Focused Devices pane with an added device selected: only
/// device-specific actions plus entry into the Users sub-panel
/// (Right/Enter) — the global actions live on the main menu, except sync
/// which is context-scoped: here it syncs this device, every user of it.
/// Key 'a' is free on this row (it adds the device on a detected row and
/// the local device on the localhost row), so it is re-used for "add
/// user": adding a user is device-specific, no user needs to be selected.
static DEVICES_ADDED_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::internal(Enter, "Enter", "users"),
    KeyBinding::internal(Right, "Right", "users"),
    KeyBinding::new(Char('d'), "d", "delete", Effect::Action(Action::DeleteSelected)),
    KeyBinding::new(Char('s'), "s", "sync device", Effect::Action(Action::Sync)),
    KeyBinding::new(Char('a'), "a", "add user", Effect::Action(Action::AddTempUser)),
];

/// Same as [`DEVICES_ADDED_KEYS`] but without the Users entry keys: with
/// no users on the added device the Users sub-panel is not reachable, so
/// Right/Enter are not offered (the device row keeps its own actions,
/// including 'a' add user and 's' sync — the sync then reports that no
/// user is known on the device yet).
static DEVICES_ADDED_NO_USERS_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('d'), "d", "delete", Effect::Action(Action::DeleteSelected)),
    KeyBinding::new(Char('s'), "s", "sync device", Effect::Action(Action::Sync)),
    KeyBinding::new(Char('a'), "a", "add user", Effect::Action(Action::AddTempUser)),
];

/// Focused Devices pane with an added device selected that presents a NEW
/// signing key (the `── new signing key ──` super-state group): the usual
/// added-row actions plus the rotation decision — `t` trust the new key
/// (expected after a reinstall: pull the device's authoritative
/// device.json), `n` reject it (possible spoofing: its beacons stay
/// ignored). The decision is taken from the row, never via a blocking
/// question, so the user is never interrupted by it.
static DEVICES_ADDED_NEW_KEY_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::internal(Enter, "Enter", "users"),
    KeyBinding::internal(Right, "Right", "users"),
    KeyBinding::new(Char('d'), "d", "delete", Effect::Action(Action::DeleteSelected)),
    KeyBinding::new(Char('s'), "s", "sync device", Effect::Action(Action::Sync)),
    KeyBinding::new(Char('a'), "a", "add user", Effect::Action(Action::AddTempUser)),
    KeyBinding::new(Char('t'), "t", "trust new key", Effect::Action(Action::TrustKey)),
    KeyBinding::new(Char('n'), "n", "reject key", Effect::Action(Action::RejectKey)),
];

/// Same as [`DEVICES_ADDED_NEW_KEY_KEYS`] but without the Users entry
/// keys: with no users on the added device the Users sub-panel is not
/// reachable, so Right/Enter are not offered.
static DEVICES_ADDED_NEW_KEY_NO_USERS_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('d'), "d", "delete", Effect::Action(Action::DeleteSelected)),
    KeyBinding::new(Char('s'), "s", "sync device", Effect::Action(Action::Sync)),
    KeyBinding::new(Char('a'), "a", "add user", Effect::Action(Action::AddTempUser)),
    KeyBinding::new(Char('t'), "t", "trust new key", Effect::Action(Action::TrustKey)),
    KeyBinding::new(Char('n'), "n", "reject key", Effect::Action(Action::RejectKey)),
];

/// Focused Devices pane with a detected device selected: only
/// add/ignore make sense on a pending device. 'a' does not add directly:
/// it arms the fingerprint confirmation question (the device's SSH key
/// fingerprint is shown and must be confirmed before it is trusted).
static DEVICES_DETECTED_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Left, "Left", "back"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('a'), "a", "add", Effect::Action(Action::AskAdd)),
    KeyBinding::new(Char('n'), "n", "ignore", Effect::Action(Action::Ignore)),
];

/// Focused Users pane of an added device, a user row selected: only
/// user-specific actions, in two layers — the user layer (`d` set
/// default, `x` remove user) and, on top, the key layer (`i`/`r`
/// install/remove key). "Temporary" is not a special kind of user: a
/// user added with `a` is temporary until confirmed, and a successful
/// key install confirms it too — so `i`/`r` are offered on every user
/// row, not only confirmed ones. The global actions live on the main
/// menu, except sync which is context-scoped: here it syncs every device
/// but pins the selected user on the selected device. Adding a user is
/// device-specific (key 'a' on the device row), not a user action.
static USERS_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "devices"),
    KeyBinding::internal(Left, "Left", "devices"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('d'), "d", "set default", Effect::Action(Action::SetDefaultUser)),
    KeyBinding::new(Char('s'), "s", "sync user", Effect::Action(Action::Sync)),
    KeyBinding::new(Char('i'), "i", "install key", Effect::Action(Action::InstallKeyToSelected)),
    KeyBinding::new(Char('r'), "r", "remove key", Effect::Action(Action::RemoveKeyFromSelected)),
    KeyBinding::new(Char('x'), "x", "remove user", Effect::Action(Action::RemoveUser)),
];

/// Users pane of the localhost device, a user row selected: only
/// `d` set default — no install/remove key (connecting to the current
/// device is nonsense), no remove-user (on localhost you only edit your
/// own data; the default user is the exception, living in the
/// device-owned device.json), and no sync: the local device has no
/// remote, so there is no user@device to sync as — sync is not available
/// on the current user.
static USERS_LOCAL_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "devices"),
    KeyBinding::internal(Left, "Left", "devices"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('d'), "d", "set default", Effect::Action(Action::SetDefaultUser)),
];

/// Focused Users pane of the localhost device, external row selected
/// (an incoming connection targeting the current user, listed under the
/// `── external ──` divider): the only action is revoke — remove the key
/// from the current user's authorized_keys and delete the connection
/// file (a local operation on this device; no SSH, connecting to the
/// current device is nonsense).
static USERS_EXTERNAL_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "devices"),
    KeyBinding::internal(Left, "Left", "devices"),
    KeyBinding::internal(Up, "Up", "select"),
    KeyBinding::internal(Down, "Down", "select"),
    KeyBinding::new(Char('r'), "r", "revoke", Effect::Action(Action::RevokeIncomingKey)),
];

static LOGS_SELECTED_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Enter, "Enter", "fullscreen"),
    KeyBinding::internal(Down, "Down", "fullscreen"),
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Up, "Up", "back"),
];

static LOGS_FULLSCREEN_KEYS: &[KeyBinding] = &[
    KeyBinding::internal(Esc, "Esc", "back"),
    KeyBinding::internal(Up, "Up", "scroll"),
    KeyBinding::internal(Down, "Down", "scroll"),
    KeyBinding::internal(PageUp, "PgUp", "scroll page"),
    KeyBinding::internal(PageDown, "PgDn", "scroll page"),
];

/// Merge (key, description) pairs into Hints, joining keys that share
/// the same description: ("Left", "Detected") + ("d", "Detected")
/// becomes Hint { keys: "Left/d", description: "Detected" }.
/// Which pane is currently active for navigation and actions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActivePane {
    /// No pane active - in Main menu
    MainMenu(Pane),
    /// The single devices panel: one list with the local device, the
    /// added devices and the detected devices (divider rows between).
    Devices(Pane),
    /// Users sub-panel of the Devices panel: the users of the selected
    /// device (local or added). Device+user actions live here, not in the
    /// device panel.
    Users(Pane),
    /// Logs pane (formerly Activity)
    Logs(Pane),
}

impl ActivePane {
    pub fn name(&self) -> &'static str {
        match self {
            ActivePane::MainMenu(pane) => pane.name,
            ActivePane::Devices(pane) => pane.name,
            ActivePane::Users(pane) => pane.name,
            ActivePane::Logs(pane) => pane.name,
        }
    }

}

/// How important a device-specific message is; drives the row animation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Cyan, steady: something happened, no action needed.
    Info,
    /// Green background, steady: the device's state improved.
    Success,
    /// Yellow, blinking: attention needed (question block says more).
    Warning,
    /// Red, blinking: possible spoofing/MITM; also mirrored to Activity.
    Security,
}

/// One device row of the Devices panel.
#[derive(Clone)]
pub struct UiDevice {
    /// SSH public key: identifies the row for per-device messages.
    pub key: String,
    pub name: String,
    pub ip: Option<String>,
    pub port: u16,
    /// Which section of the Devices pane the row belongs to (local,
    /// added, detected) — decides the divider rows and the action keys.
    pub section: DeviceSection,
    /// Whether the device is in the shared configuration (its
    /// `device.json` is present in the git layer). Only meaningful for
    /// the local row, where it drives the divider label
    /// `── localhost (added|not added) ──` and the add/remove keys;
    /// always true for added rows, false for detected ones.
    pub in_shared_config: bool,
    /// Super-state of an added device's signing key: `New`/`Rejected`
    /// rows form their own `── new signing key ──` group, ahead of the
    /// plain added rows. Always `Pinned` on the local and detected rows.
    pub signing_key: SigningKeyState,
}

/// Status of a user on the selected device, shown in the Users panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UserStatus {
    /// Added manually in the Users panel, persisted in the `tmp/` overlay
    /// (never synced): enough to build the git remote URL and sync, until
    /// the device's declared users arrive.
    Temporary,
    /// Declared by the device itself in its configuration (users/).
    Confirmed,
    /// Confirmed, and the local user has an SSH key installed towards
    /// this user (connection file in the local device's connections/).
    KeyInstalled,
    /// An incoming connection of the localhost device (an external row
    /// under the `── external ──` divider): a key another device's user
    /// installed towards the current user; revocable locally.
    IncomingKey,
}

/// One user of the selected device, for the Users panel.
#[derive(Clone)]
pub struct UiUser {
    pub name: String,
    pub status: UserStatus,
    /// Whether the user is in the shared configuration (its file is
    /// present in the git layer): the Users pane's super-state, shown as
    /// the `── added ──` / `── not added ──` group dividers.
    pub added: bool,
    /// Pinned first row of the Users pane — the current user on the
    /// localhost device, always shown under its own
    /// `── current user (added|not added) ──` divider.
    pub pinned: bool,
    /// The device's default user (at most one per device, declared as
    /// `default_user` in the device's `device.json`): pinned as the very
    /// first row of the Users pane, under its own `── default ──` divider.
    pub is_default: bool,
    /// Set on an external row (localhost Users pane, `── external ──`
    /// group): the incoming connection targeting the current user.
    /// `name` is then the source `user@device`. Carries everything the
    /// revoke action needs (public key, connection id, file name).
    pub incoming: Option<crate::config::connection::Connection>,
}

impl UiUser {
    /// Row label of the status column.
    pub fn status_label(&self) -> &'static str {
        match self.status {
            UserStatus::Temporary => "temporary — to confirm",
            UserStatus::Confirmed => "confirmed",
            UserStatus::KeyInstalled => "SSH key installed",
            UserStatus::IncomingKey => "incoming key",
        }
    }
}

/// What the interactive loop is asking right now. The ui renders it as the
/// bottom block and derives the active keys from it.
#[derive(Clone, PartialEq)]
pub enum Question {
    /// Nothing pending: only global keys.
    Idle(QuestionDef),
    /// Add the front of the pending queue (plain mode only: the
    /// full-screen ui adds devices from the Devices panel instead).
    /// Carries the device's SSH public key fingerprint: it is shown with
    /// the question and must be explicitly confirmed before the device
    /// is trusted and written to the config.
    AddDevice(QuestionDef, String, String, String), // name, ip, fingerprint
    /// Confirm the SSH public key fingerprint of the detected device
    /// selected in the Devices panel (full-screen ui, armed by key 'a' on
    /// the detected row): 'y' adds the device, 'n' ignores it — no silent
    /// acceptance of the presented key.
    ConfirmDeviceKey(QuestionDef, String, String, String), // name, ip, fingerprint
    Rename(QuestionDef, String, String), // name, suggested
    Delete(QuestionDef, String), // name
    /// Wipe the whole configuration (key 'w'), with the number of device
    /// blocks that would be removed from ~/.ssh/config.
    Wipe(QuestionDef, usize), // count
    /// Install the 'regroup-cd' shell function (key 'c') into `file`
    /// (~/.zshrc or ~/.bashrc), replacing any existing definition.
    SetupCd(QuestionDef, String), // file
    /// Type the name of a user to add on `device` (key 'a' on the
    /// device row). The user is temporary (tmp/ overlay) until a sync
    /// or a successful key install confirms it. The input is handled
    /// like the rename question.
    AddTempUser(QuestionDef, String), // device
    /// After a user name was entered (standard add-user flow, auto-opened
    /// right after adding a detected device, or started from the Users
    /// panel): install an SSH key to `user@device`? 'y' runs the remote
    /// `receive-install-key`, 'n' the remote `receive-add-local` — XOR,
    /// exactly one remote call. A device-scoped git sync follows.
    InstallKey(QuestionDef, String, String), // device, user
    /// Type the UDP discovery port (key 'p' on the main menu, settings
    /// editor step 1). The string is the current value, shown in the
    /// prompt; an empty answer keeps it.
    SetUdpPort(QuestionDef, String), // current value
    /// Type the announce interval in seconds (settings editor step 2).
    SetWaitSecs(QuestionDef, String), // current value
    /// Type this device's SSH server port (key 'p' on the localhost
    /// row). The string is the current value; an empty answer keeps it.
    SetLocalPort(QuestionDef, String), // current value
}

impl Question {
    pub fn def(&self) -> &QuestionDef {
        match self {
            Question::Idle(def) => def,
            Question::AddDevice(def, _, _, _) => def,
            Question::ConfirmDeviceKey(def, _, _, _) => def,
            Question::Rename(def, _, _) => def,
            Question::Delete(def, _) => def,
            Question::Wipe(def, _) => def,
            Question::SetupCd(def, _) => def,
            Question::AddTempUser(def, _) => def,
            Question::InstallKey(def, _, _) => def,
            Question::SetUdpPort(def, _) => def,
            Question::SetWaitSecs(def, _) => def,
            Question::SetLocalPort(def, _) => def,
        }
    }

    /// Whether this question captures typed text (rename, add temp user,
    /// the config editors): every character key is input, only the
    /// question's own bindings (Enter submits, Esc cancels) are handled.
    pub fn is_text_input(&self) -> bool {
        matches!(
            self,
            Question::Rename(..)
                | Question::AddTempUser(..)
                | Question::SetUdpPort(..)
                | Question::SetWaitSecs(..)
                | Question::SetLocalPort(..)
        )
    }
}

/// A user decision, translated by the ui from key presses (or, in plain
/// mode, from input lines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Quit,
    /// Sync git, scoped by where the key was pressed: from the main menu,
    /// every device and every user; on a selected device row, every user of
    /// that device; on a selected user row, every device but that user on
    /// the selected device. The handler derives the scope from the current
    /// pane and selections.
    Sync,
    /// Add the detected device selected in the Devices panel — only
    /// reachable from the fingerprint confirmation question: the device
    /// is written to the config only after its SSH key fingerprint was
    /// shown and confirmed.
    Add,
    /// Arm the fingerprint confirmation for the detected device selected
    /// in the Devices panel (key 'a' on a detected row): the confirm
    /// question shows the device's SSH key fingerprint; the device stays
    /// in the pending queue until confirmed.
    AskAdd,
    /// Ignore the detected device selected in the Devices panel (for this run).
    Ignore,
    /// Add the front of the pending queue (plain mode).
    AddCurrent,
    /// Skip the front of the pending queue (plain mode).
    SkipCurrent,
    /// Trust the new signing key presented by the added device selected
    /// in the Devices panel (key 't' on its `── new signing key ──` row):
    /// pin the presented key and pull the device's authoritative
    /// device.json. Never a blocking question — a row action.
    TrustKey,
    /// Reject the new signing key presented by the added device selected
    /// in the Devices panel (key 'n' on its row): its beacons stay
    /// ignored and the row shows the rejected sub-state.
    RejectKey,
    /// Open the rename question for this device (key 'n' on the
    /// localhost row, only offered when it is in the shared
    /// configuration): the rename changes the SHARED name —
    /// `devices/<name>/` is moved and committed in the git layer, so
    /// peers follow on the next sync and beacons announce the new name;
    /// only the `~/.ssh/config` Host alias and the `tmp/` overlay stay
    /// local to this machine. Only the local device may be renamed — a
    /// device only writes inside its own `devices/<name>/` directory, so
    /// renaming another device's directory would violate that ownership
    /// rule. The submitted name arrives as `Action::Rename`.
    RenameLocal,
    Rename(String),
    SkipRename,
    /// Enter delete mode (device selection in the Devices panel).
    DeleteMode,
    /// Select previous row in the Devices panel.
    DevicesSelectPrev,
    /// Select next row in the Devices panel.
    DevicesSelectNext,
    SelectPrev,
    SelectNext,
    DeleteConfirm,
    DeleteCancel,
    /// Enter wipe confirmation (key 'w').
    WipeMode,
    WipeConfirm,
    WipeCancel,
    /// Enter setup-cd confirmation (key 'c').
    SetupCdMode,
    SetupCdConfirm,
    SetupCdCancel,
    /// Open the settings editor (key 'p' on the main menu): a two-step
    /// text input for `udp_port` then `wait_secs`, saved to the
    /// local-only settings.json (never synced). A changed value ends
    /// the session so the next start applies it — the listener and the
    /// announcer read the settings at startup.
    EditSettings,
    /// The `udp_port` answer of the settings editor was submitted
    /// (empty = keep the current value).
    SettingsUdpPort(String),
    /// The `wait_secs` answer of the settings editor was submitted
    /// (empty = keep the current value).
    SettingsWaitSecs(String),
    /// Open the local SSH port editor (key 'p' on the localhost row): a
    /// text input for this device's own `port` in its device.json
    /// (committed, so peers learn it on the next sync).
    EditLocalPort,
    /// The local port answer was submitted (empty = keep the current
    /// value).
    LocalPort(String),
    /// Cancel the pending config text-input question (Esc).
    CancelConfig,
    /// Install SSH key to the currently selected device in the Devices panel.
    InstallKeyToSelected,
    /// Remove SSH key from the currently selected device in the Devices panel.
    RemoveKeyFromSelected,
    /// Delete the currently selected added device in the Devices panel.
    DeleteSelected,
    /// Print the CLI help (plain mode; the full-screen ui shows its help
    /// panel instead, toggled by '?').
    Help,
    /// Select previous user in the Users panel.
    UsersSelectPrev,
    /// Select next user in the Users panel.
    UsersSelectNext,
    /// Start typing a temporary user name for the selected device (key 'a').
    AddTempUser,
    /// The typed temporary user name was submitted.
    TempUserName(String),
    /// Cancel typing a temporary user name.
    CancelTempUser,
    /// The add-user flow asks whether to install an SSH key to
    /// `<user>@<device>`: 'y' runs the remote `receive-install-key`,
    /// 'n' runs the remote `receive-add-local` (XOR — exactly one remote
    /// call per add-user flow). A device-scoped git sync follows either
    /// way.
    InstallKeyYes,
    InstallKeyNo,
    /// Remove the selected user (key 'x' in the Users pane of an added
    /// device): delete its user file — tmp/ overlay for a temporary
    /// user, git layer (committed, so the removal propagates) for a
    /// confirmed one. There is no special "remove temporary user"
    /// action: temporary is just the not-yet-confirmed state of a user.
    RemoveUser,
    /// Revoke the incoming connection of the selected external row
    /// (key 'r' in the localhost Users pane's `── external ──` group):
    /// remove the key from the current user's authorized_keys and delete
    /// the connection file on this device (local operation, committed so
    /// the revocation propagates on git sync).
    RevokeIncomingKey,
    /// Set the selected user as the default user of the selected device
    /// (key 'd' in the Users panel), replacing the current default:
    /// exactly one default per device.
    SetDefaultUser,
    /// Add the local device to the shared configuration (key 'a' on the
    /// localhost row when it is not added): create its device file and
    /// the current user's file in the git layer and commit them.
    AddLocalToConfig,
    /// Remove the local device from the shared configuration (key 'd' on
    /// the localhost row when it is added): delete its directory from the
    /// git layer and commit the deletion. No ~/.ssh/config block or
    /// known_hosts entry is touched — the local device has none.
    RemoveLocalFromConfig,
}

// Static pane definitions. The keys of a pane are not listed here: they
// live in the navigation state's binding table (Navigation::bindings).
pub static MAIN_MENU_PANE: Pane = Pane { name: "Main menu" };

pub static DEVICES_PANE: Pane = Pane { name: "Devices" };

pub static USERS_PANE: Pane = Pane { name: "Users" };

pub static LOGS_PANE: Pane = Pane { name: "Logs" };

// Convenience constructors for ActivePane
impl ActivePane {
    pub const fn main_menu() -> Self {
        ActivePane::MainMenu(MAIN_MENU_PANE)
    }

    pub const fn devices() -> Self {
        ActivePane::Devices(DEVICES_PANE)
    }

    pub const fn users() -> Self {
        ActivePane::Users(USERS_PANE)
    }

    pub const fn logs() -> Self {
        ActivePane::Logs(LOGS_PANE)
    }
}

// Static question definitions. Each binding carries the effect of its
// key; the ui dispatches key presses by looking them up here (plus
// GLOBAL_BINDINGS), exactly the list the hint line is built from.

/// Idle commands, used by the plain ui prompt and dispatch (the
/// full-screen ui builds its Idle keys from the navigation table).
pub static IDLE_QUESTION: QuestionDef = QuestionDef {
    title: "Actions",
    bindings: &[
        KeyBinding::new(KeyCode::Char('q'), "q", "quit", Effect::Action(Action::Quit)),
        KeyBinding::new(KeyCode::Char('s'), "s", "sync git", Effect::Action(Action::Sync)),
        KeyBinding::new(KeyCode::Char('d'), "d", "delete", Effect::Action(Action::DeleteMode)),
        KeyBinding::new(KeyCode::Char('w'), "w", "wipe", Effect::Action(Action::WipeMode)),
        KeyBinding::new(KeyCode::Char('c'), "c", "setup-cd", Effect::Action(Action::SetupCdMode)),
        KeyBinding::new(KeyCode::Char('p'), "p", "settings", Effect::Action(Action::EditSettings)),
        KeyBinding::new(KeyCode::Char('h'), "h", "help", Effect::Action(Action::Help)),
        KeyBinding::new(KeyCode::Char('?'), "?", "help", Effect::Action(Action::Help)),
    ],
};

pub static ADD_DEVICE_QUESTION: QuestionDef = QuestionDef {
    title: "New device",
    bindings: &[
        KeyBinding::new(KeyCode::Char('y'), "y", "add", Effect::Action(Action::AddCurrent)),
        KeyBinding::new(KeyCode::Char('n'), "n", "skip", Effect::Action(Action::SkipCurrent)),
        KeyBinding::new(KeyCode::Char('s'), "s", "sync git", Effect::Action(Action::Sync)),
        KeyBinding::new(KeyCode::Char('d'), "d", "delete", Effect::Action(Action::DeleteMode)),
        KeyBinding::new(KeyCode::Char('w'), "w", "wipe", Effect::Action(Action::WipeMode)),
        KeyBinding::new(KeyCode::Char('c'), "c", "setup-cd", Effect::Action(Action::SetupCdMode)),
        KeyBinding::new(KeyCode::Char('p'), "p", "settings", Effect::Action(Action::EditSettings)),
        KeyBinding::new(KeyCode::Char('?'), "?", "help", Effect::Action(Action::Help)),
    ],
};

/// Fingerprint confirmation of a detected device (full-screen ui, armed
/// by key 'a' on its detected row): the announced SSH public key
/// fingerprint is shown and must be explicitly confirmed — 'y' trusts
/// the key and adds the device, 'n' ignores it. No silent acceptance of
/// the presented key.
pub static CONFIRM_DEVICE_KEY_QUESTION: QuestionDef = QuestionDef {
    title: "Confirm device key",
    bindings: &[
        KeyBinding::new(KeyCode::Char('y'), "y", "trust key & add", Effect::Action(Action::Add)),
        KeyBinding::new(KeyCode::Char('n'), "n", "ignore", Effect::Action(Action::Ignore)),
    ],
};

pub static ADD_TEMP_USER_QUESTION: QuestionDef = QuestionDef {
    title: "Add user",
    bindings: &[
        KeyBinding::new(KeyCode::Enter, "Enter", "confirm", Effect::SubmitInput),
        KeyBinding::new(KeyCode::Esc, "Esc", "cancel", Effect::Action(Action::CancelTempUser)),
    ],
};

/// After a user name was entered in the add-user flow: install an SSH key
/// to user@device (remote `receive-install-key`, which first runs the
/// add-local step on the target), or only run the remote
/// `receive-add-local`? XOR — exactly one remote call, then a
/// device-scoped git sync.
pub static INSTALL_KEY_QUESTION: QuestionDef = QuestionDef {
    title: "Install SSH key",
    bindings: &[
        KeyBinding::new(KeyCode::Char('y'), "y", "yes, install a key", Effect::Action(Action::InstallKeyYes)),
        KeyBinding::new(KeyCode::Char('n'), "n", "no key — just share the device", Effect::Action(Action::InstallKeyNo)),
    ],
};

/// While typing a new name, every character key is captured as text;
/// only Enter and Esc are bound. Used both when an accepted device's name
/// is already taken (the conflict is logged, then this question asks for
/// a new one) and when this device is renamed from its localhost row
/// (key 'n' — the shared name, not a machine-local change).
pub static RENAME_QUESTION: QuestionDef = QuestionDef {
    title: "Rename device",
    bindings: &[
        KeyBinding::new(KeyCode::Enter, "Enter", "accept", Effect::SubmitInput),
        KeyBinding::new(KeyCode::Esc, "Esc", "skip", Effect::Action(Action::SkipRename)),
    ],
};

/// Text-input questions of the config editors (key 'p': settings on the
/// main menu, local port on the localhost row). Every character key is
/// captured as text; Enter submits (an empty answer keeps the current
/// value), Esc cancels.
pub static SET_UDP_PORT_QUESTION: QuestionDef = QuestionDef {
    title: "UDP discovery port",
    bindings: &[
        KeyBinding::new(KeyCode::Enter, "Enter", "accept", Effect::SubmitInput),
        KeyBinding::new(KeyCode::Esc, "Esc", "cancel", Effect::Action(Action::CancelConfig)),
    ],
};

pub static SET_WAIT_SECS_QUESTION: QuestionDef = QuestionDef {
    title: "Announce interval (seconds)",
    bindings: &[
        KeyBinding::new(KeyCode::Enter, "Enter", "accept", Effect::SubmitInput),
        KeyBinding::new(KeyCode::Esc, "Esc", "cancel", Effect::Action(Action::CancelConfig)),
    ],
};

pub static SET_LOCAL_PORT_QUESTION: QuestionDef = QuestionDef {
    title: "SSH port of this device",
    bindings: &[
        KeyBinding::new(KeyCode::Enter, "Enter", "accept", Effect::SubmitInput),
        KeyBinding::new(KeyCode::Esc, "Esc", "cancel", Effect::Action(Action::CancelConfig)),
    ],
};

pub static DELETE_QUESTION: QuestionDef = QuestionDef {
    title: "Delete device",
    bindings: &[
        KeyBinding::new(KeyCode::Up, "Up", "select", Effect::Action(Action::SelectPrev)),
        KeyBinding::new(KeyCode::Down, "Down", "select", Effect::Action(Action::SelectNext)),
        KeyBinding::new(KeyCode::Char('y'), "y", "confirm", Effect::Action(Action::DeleteConfirm)),
        KeyBinding::new(KeyCode::Char('n'), "n", "cancel", Effect::Action(Action::DeleteCancel)),
    ],
};

pub static WIPE_QUESTION: QuestionDef = QuestionDef {
    title: "Wipe configuration",
    bindings: &[
        KeyBinding::new(KeyCode::Char('y'), "y", "confirm", Effect::Action(Action::WipeConfirm)),
        KeyBinding::new(KeyCode::Char('n'), "n", "cancel", Effect::Action(Action::WipeCancel)),
    ],
};

pub static SETUP_CD_QUESTION: QuestionDef = QuestionDef {
    title: "Install regroup-cd",
    bindings: &[
        KeyBinding::new(KeyCode::Char('y'), "y", "confirm", Effect::Action(Action::SetupCdConfirm)),
        KeyBinding::new(KeyCode::Char('n'), "n", "cancel", Effect::Action(Action::SetupCdCancel)),
    ],
};

// Convenience constructors for Question
impl Question {
    pub fn idle() -> Self {
        Question::Idle(IDLE_QUESTION)
    }

    pub fn add_device(name: String, ip: String, fingerprint: String) -> Self {
        Question::AddDevice(ADD_DEVICE_QUESTION, name, ip, fingerprint)
    }

    pub fn confirm_device_key(name: String, ip: String, fingerprint: String) -> Self {
        Question::ConfirmDeviceKey(CONFIRM_DEVICE_KEY_QUESTION, name, ip, fingerprint)
    }

    pub fn rename(name: String, suggested: String) -> Self {
        Question::Rename(RENAME_QUESTION, name, suggested)
    }

    pub fn delete(name: String) -> Self {
        Question::Delete(DELETE_QUESTION, name)
    }

    pub fn wipe(count: usize) -> Self {
        Question::Wipe(WIPE_QUESTION, count)
    }

    pub fn setup_cd(file: String) -> Self {
        Question::SetupCd(SETUP_CD_QUESTION, file)
    }

    pub fn add_temp_user(device: String) -> Self {
        Question::AddTempUser(ADD_TEMP_USER_QUESTION, device)
    }

    pub fn install_key(device: String, user: String) -> Self {
        Question::InstallKey(INSTALL_KEY_QUESTION, device, user)
    }

    pub fn set_udp_port(current: String) -> Self {
        Question::SetUdpPort(SET_UDP_PORT_QUESTION, current)
    }

    pub fn set_wait_secs(current: String) -> Self {
        Question::SetWaitSecs(SET_WAIT_SECS_QUESTION, current)
    }

    pub fn set_local_port(current: String) -> Self {
        Question::SetLocalPort(SET_LOCAL_PORT_QUESTION, current)
    }
}


#[cfg(test)]
mod navigation_tests {
    use super::*;
    use crossterm::event::KeyCode::*;

    fn nav(focus: NavFocus, depth: Option<NavDepth>) -> Navigation {
        Navigation { focus, depth }
    }

    #[test]
    fn devices_panel_has_no_fullscreen_mode_anymore() {
        let center = Navigation::overview();
        // Up focuses the Devices panel (it is above the center); the row
        // list is active right away — there is no fullscreen step.
        let focused = center.handle_key(Up, None, false);
        assert_eq!(focused, nav(NavFocus::Devices, Some(NavDepth::Selected)));
        assert_eq!(focused.handle_key(Up, None, false), focused);
        assert_eq!(focused.handle_key(Down, None, false), focused);
        assert_eq!(focused.list_nav_action(Up), Some(Action::DevicesSelectPrev));
        assert_eq!(focused.list_nav_action(Down), Some(Action::DevicesSelectNext));
        // Left/Esc go back to the overview (Up/Down are consumed by the list).
        assert_eq!(focused.handle_key(Left, None, false), center);
        assert_eq!(focused.handle_key(Esc, None, false), center);
        // Right also focuses the Devices panel from the overview; Left does not.
        assert_eq!(center.handle_key(Left, None, false), center);
        assert_eq!(center.handle_key(Right, None, false), focused);
    }

    #[test]
    fn users_entry_from_local_and_added_rows_only() {
        let focused = nav(NavFocus::Devices, Some(NavDepth::Selected));
        // The local row and an added device row: Right/Enter open the
        // Users sub-panel when the device has users.
        for section in [Some(DeviceSection::Local), Some(DeviceSection::Added)] {
            for key in [Enter, Right] {
                assert_eq!(
                    focused.handle_key(key, section, true),
                    nav(NavFocus::Users, Some(NavDepth::Selected))
                );
            }
        }
        // On a detected row (no users yet) or with no selection, Right/Enter do nothing.
        for section in [Some(DeviceSection::Detected), None] {
            assert_eq!(focused.handle_key(Enter, section, true), focused);
            assert_eq!(focused.handle_key(Right, section, true), focused);
        }
        let users = nav(NavFocus::Users, Some(NavDepth::Selected));
        assert_eq!(users.handle_key(Left, None, true), focused);
        assert_eq!(users.handle_key(Esc, None, true), focused);
        assert_eq!(users.list_nav_action(Down), Some(Action::UsersSelectNext));
    }

    #[test]
    fn users_entry_is_blocked_when_the_device_has_no_users() {
        let focused = nav(NavFocus::Devices, Some(NavDepth::Selected));
        // With no users on the selected device, the Users pane is not
        // reachable: Right/Enter do nothing on the local or an added row.
        for section in [Some(DeviceSection::Local), Some(DeviceSection::Added)] {
            for key in [Enter, Right] {
                assert_eq!(focused.handle_key(key, section, false), focused);
            }
        }
    }

    #[test]
    fn logs_down_goes_deeper_up_rewinds() {
        let selected = Navigation::overview().handle_key(Down, None, false);
        assert_eq!(selected, nav(NavFocus::Logs, Some(NavDepth::Selected)));
        let fullscreen = selected.handle_key(Down, None, false);
        assert_eq!(fullscreen, nav(NavFocus::Logs, Some(NavDepth::Fullscreen)));
        // Fullscreen logs: Up/Down scroll the content, only Esc exits.
        assert_eq!(fullscreen.handle_key(Up, None, false), fullscreen);
        assert_eq!(
            fullscreen.handle_key(Esc, None, false),
            nav(NavFocus::Logs, Some(NavDepth::Selected))
        );
        let back_to_center = selected.handle_key(Up, None, false);
        assert_eq!(back_to_center, Navigation::overview());
    }

    #[test]
    fn right_does_not_zoom_the_logs_panel() {
        let selected = nav(NavFocus::Logs, Some(NavDepth::Selected));
        assert_eq!(selected.handle_key(Right, None, false), selected);
    }

    #[test]
    fn list_navigation_only_when_a_list_pane_is_focused() {
        // At the overview, no list is active.
        assert_eq!(Navigation::overview().list_nav_action(Up), None);
        // A focused list pane navigates with Up/Down at any depth.
        let focused = nav(NavFocus::Devices, Some(NavDepth::Selected));
        assert_eq!(focused.list_nav_action(Up), Some(Action::DevicesSelectPrev));
        assert_eq!(focused.list_nav_action(Down), Some(Action::DevicesSelectNext));
        // The Logs pane is not a row list.
        let logs = nav(NavFocus::Logs, Some(NavDepth::Fullscreen));
        assert_eq!(logs.list_nav_action(Up), None);
    }
}
