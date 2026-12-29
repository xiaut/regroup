//! Full-screen terminal UI implementation using ratatui.
//!
//! This module provides the TtyUi struct which handles the full-screen TUI
//! interface, including device panels, activity log, and question display.

use std::collections::HashMap;
use std::io;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::widgets::BorderType;
use ratatui::DefaultTerminal;

use super::keys::{resolve, Context, KeyResolution};
use super::render::{
    count_wrapped_lines, help_hint_text, idle_hint_text, key_label, modal_hint_text,
    render_all_panes, render_help, render_log, render_question, split_log_strip, KeyFlash,
    QuestionCtx, RowFlash,
};
use super::types::{
    bindings_hint_text, ActivePane, Action, DeviceSection, NavFocus, Navigation, PaneKeyCtx,
    Question, UiDevice, UiEvent, UiUser,
};

/// Calculate the height needed for the question block based on its content.
/// Returns the height in lines, including borders.
fn calculate_question_height(question: &Question, ctx: &QuestionCtx, width: u16) -> u16 {
    // The question block has: title border (1) + content + bottom border (1)
    // Content has: question_line (1 or more when wrapped) + second line (1 or
    // more when wrapped): the hint line, or the typed input for text questions
    // Minimum height is 4: top border + question + second line + bottom border
    
    if width <= 2 {
        return 4; // Minimum height
    }
    
    let content_width = width.saturating_sub(2) as usize; // Subtract border characters
    
    // Get both the question line text and hint text for the current question
    // We need to use owned Strings because format! returns String
    let (question_line_text, hint_text): (String, String) = match question {
        Question::Idle(_) if ctx.help => {
            (
                "Command-line and interactive help".to_string(),
                help_hint_text(),
            )
        }
        Question::Idle(_) => {
            // Hint line driven by the navigation key table, same as render_question
            let status_line = ctx.active_pane.name().to_string();
            (status_line, idle_hint_text(Context::Pane {
                focus: ctx.navigation.focus,
                depth: ctx.navigation.depth,
                keys_ctx: PaneKeyCtx {
                    selected_section: ctx.selected_section,
                    local_in_config: ctx.local_in_config,
                    user_external: ctx.selected_user_external,
                    has_users: ctx.has_users,
                    selected_new_key: ctx.selected_new_key,
                },
            }))
        }
        Question::AddDevice(def, name, ip, fingerprint) => {
            (
                format!("Add {name} ({ip}) to config? SSH key fingerprint: {fingerprint} — confirm to trust this key"),
                modal_hint_text(def),
            )
        }
        Question::ConfirmDeviceKey(def, name, ip, fingerprint) => {
            (
                format!("Trust {name} ({ip})? SSH key fingerprint: {fingerprint} — confirm to add the device"),
                modal_hint_text(def),
            )
        }
        Question::Rename(def, name, suggested) => {
            // Text-input question: the wrapped question line, then the
            // typed input on its own (possibly wrapped) line.
            let question_line = format!(
                "New name for {name} ({}; empty = {suggested})",
                bindings_hint_text(def.bindings)
            );
            let input_line = format!("> {}", ctx.input);
            let lines = count_wrapped_lines(&question_line, content_width, false)
                + count_wrapped_lines(&input_line, content_width, false);
            return (2 + lines as u16).clamp(3, 10);
        }
        Question::AddTempUser(def, device) => {
            // Input line handled like the rename question
            let question_line = format!(
                "Add user on {device} (kept in tmp/ until a sync or a key install confirms it) — {}",
                bindings_hint_text(def.bindings)
            );
            let input_line = format!("> {}", ctx.input);
            let lines = count_wrapped_lines(&question_line, content_width, false)
                + count_wrapped_lines(&input_line, content_width, false);
            return (2 + lines as u16).clamp(3, 10);
        }
        Question::SetUdpPort(def, current)
        | Question::SetWaitSecs(def, current)
        | Question::SetLocalPort(def, current) => {
            // Config editors (key 'p'): input line handled like the rename question
            let question_line = format!(
                "{} — current: {current}; empty = keep ({})",
                def.title,
                bindings_hint_text(def.bindings)
            );
            let input_line = format!("> {}", ctx.input);
            let lines = count_wrapped_lines(&question_line, content_width, false)
                + count_wrapped_lines(&input_line, content_width, false);
            return (2 + lines as u16).clamp(3, 10);
        }
        Question::InstallKey(def, device, user) => {
            (
                format!("Install an SSH key to {user}@{device}? (the device is synced either way)"),
                modal_hint_text(def),
            )
        }
        Question::Delete(def, name) => {
            (
                format!("Delete {name} from configuration?"),
                modal_hint_text(def),
            )
        }
        Question::Wipe(def, count) => {
            (
                format!("Delete the ENTIRE configuration ({count} device block(s) + ~/.regroup-config)?"),
                modal_hint_text(def),
            )
        }
        Question::SetupCd(def, file) => {
            (
                format!("Install the 'regroup-cd' shell function (cd to ~/.regroup-config) in ~/{file}?"),
                modal_hint_text(def),
            )
        }
    };
    
    // Calculate how many lines each part will take when wrapped
    // Question line uses word-based wrapping, hint line uses token-based wrapping
    let question_lines = count_wrapped_lines(&question_line_text, content_width, false);
    let hint_lines = count_wrapped_lines(&hint_text, content_width, true);
    
    // Total content lines = question lines + hint lines
    let total_content_lines = question_lines + hint_lines;
    
    // Total height: top border (1) + content lines + bottom border (1)
    let total_height = 2 + total_content_lines as u16;
    
    total_height.clamp(3, 10) // Clamp between 3 and 10 lines
}

use crate::cli::usage_text;

/// Full-screen ratatui interface.
pub struct TtyUi {
    pub terminal: DefaultTerminal,
    pub log_rx: Receiver<UiEvent>,
    pub log: Vec<String>,
    /// Lines scrolled up from the bottom of the logs pane; 0 follows it.
    pub log_scroll: u16,
    pub question: Question,
    /// Text typed for the rename question.
    pub input: String,
    /// Rows of the Devices panel, in display order: the local device,
    /// then the added devices, then the detected devices.
    pub devices: Vec<UiDevice>,
    /// Row of the Devices panel highlighted by the selection (passed from state).
    pub devices_selected: Option<usize>,
    /// Row of the Devices panel highlighted in delete mode (passed from state).
    pub delete_selected: Option<usize>,
    /// Users of the device selected in the Devices panel, local or added
    /// (Users panel).
    pub users: Vec<UiUser>,
    /// Row of the Users panel highlighted by the selection (passed from state).
    pub users_selected: Option<usize>,
    /// Navigation state: focus + depth in the context hierarchy.
    pub navigation: Navigation,
    /// Which pane is currently active for navigation and actions (derived from navigation).
    pub active_pane: ActivePane,
    /// Whether the help panel is shown (key '?'): it replaces the device
    /// panels and the logs pane; the question block stays interactive.
    pub show_help: bool,
    /// Lines scrolled up from the bottom of the help panel; 0 follows it.
    pub help_scroll: u16,
    /// Animated per-device statuses, by SSH public key.
    pub flashes: HashMap<String, RowFlash>,
    /// Rows currently pulsing after a received beacon, by SSH public key.
    pub pulses: HashMap<String, Instant>,
    /// Last key press, briefly highlighted in the hint line.
    pub key_flash: Option<KeyFlash>,
}

impl Drop for TtyUi {
    fn drop(&mut self) {
        ratatui::restore();
        // Messages logged since the last draw are printed to stdout so
        // nothing is lost when the ui closes.
        for event in self.log_rx.try_iter() {
            match event {
                UiEvent::Global(msg) => println!("{msg}"),
                UiEvent::UiDevice {
                    name,
                    msg,
                    detail,
                    ..
                } => println!("{}", detail.unwrap_or(format!("{name}: {msg}"))),
                UiEvent::Pulse { .. } => {}
            }
        }
    }
}

impl TtyUi {
    /// Set the current question. The full-screen ui clears the typed input
    /// and resets the logs scroll whenever the question changes.
    pub fn set_question(&mut self, question: Question) {
        if question != self.question {
            self.question = question;
            self.input.clear();
            self.log_scroll = 0;
            // An urgent question takes precedence over the help panel:
            // close it so the question gets the full screen back.
            if !matches!(self.question, Question::Idle(_)) {
                self.show_help = false;
                self.help_scroll = 0;
            }
        }
    }

    /// Move messages logged since the last draw into the pane, capped.
    /// General messages become activity lines; device-specific messages
    /// become row flashes (security messages are additionally mirrored into
    /// the activity pane so they do not vanish with the animation).
    pub fn drain_log(&mut self) {
        while let Ok(event) = self.log_rx.try_recv() {
            match event {
                UiEvent::Global(msg) => {
                    for line in msg.split('\n') {
                        self.log.push(line.to_string());
                    }
                }
                UiEvent::UiDevice {
                    key,
                    level,
                    msg,
                    detail,
                    ..
                } => {
                    if level == super::types::Level::Security {
                        let text = detail.as_deref().unwrap_or(&msg);
                        for line in text.split('\n') {
                            self.log.push(line.to_string());
                        }
                    }
                    self.flashes.insert(
                        key,
                        RowFlash {
                            level,
                            msg,
                            start: Instant::now(),
                        },
                    );
                }
                UiEvent::Pulse { key } => {
                    self.pulses.insert(key, Instant::now());
                }
            }
        }
        let excess = self.log.len().saturating_sub(super::logging::LOG_CAP);
        if excess > 0 {
            self.log.drain(..excess);
        }
        // Keep only recent pulses of devices that are still displayed.
        let now = Instant::now();
        self.pulses.retain(|key, t| {
            self.devices.iter().any(|d| d.key == *key)
                && now.duration_since(*t) < Duration::from_millis(super::logging::PULSE_MS)
        });
        // Keep only recent flashes of devices that are still displayed.
        self.flashes.retain(|key, f| {
            self.devices.iter().any(|d| d.key == *key)
                && now.duration_since(f.start) < Duration::from_secs(60)
        });
    }

    /// Wait up to `timeout` for a user action.
    pub fn poll_action(&mut self, timeout: Duration) -> Option<Action> {
        self.drain_log();
        if !event::poll(timeout).unwrap_or(false) {
            return None;
        }
        match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => self.key_action(key),
            _ => None,
        }
    }

    /// Translate one key press into an action.
    ///
    /// The key is resolved against the state's binding table
    /// ([`super::keys::bindings_for`]) — the same table the hint lines
    /// are built from — so a key that is not advertised is not handled,
    /// and every advertised key is. Keys marked internal (navigation,
    /// scrolling, help, text capture) are applied locally here.
    ///
    /// Every press is recorded so the hint line can highlight the key.
    pub fn key_action(&mut self, key: KeyEvent) -> Option<Action> {
        // Record key press for hint highlighting
        if let Some(label) = key_label(key.code) {
            self.key_flash = Some(KeyFlash {
                key: label,
                start: Instant::now(),
            });
        }

        // Ctrl+C or Ctrl+D always quits
        if key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('d'))
        {
            return Some(Action::Quit);
        }

        // Whether the selected Users row is an external row (an incoming
        // connection of the localhost device) drives the revoke key.
        let user_external = self
            .users_selected
            .and_then(|i| self.users.get(i))
            .is_some_and(|u| u.incoming.is_some());
        // The section of the selected Devices row drives which action
        // keys the fullscreen Devices pane offers; for the local row its
        // shared-config membership drives add vs remove.
        let selected_device = self
            .devices_selected
            .and_then(|i| self.devices.get(i));
        let selected_section = selected_device.map(|d| d.section);
        let local_in_config = selected_device
            .map(|d| d.in_shared_config)
            .unwrap_or(false);
        // An added row presenting a new signing key offers the trust/reject
        // keys (t/n) — the rotation decision is a row action, never a
        // blocking question.
        let selected_new_key = selected_device.is_some_and(|d| {
            d.section == DeviceSection::Added
                && d.signing_key != super::types::SigningKeyState::Pinned
        });
        let ctx = if self.show_help {
            Context::Help
        } else {
            let def = self.question.def();
            if self.question.is_text_input() {
                Context::TextInput(def)
            } else if matches!(self.question, Question::Idle(_)) {
                Context::Pane {
                    focus: self.navigation.focus,
                    depth: self.navigation.depth,
                    keys_ctx: PaneKeyCtx {
                        selected_section,
                        local_in_config,
                        user_external,
                        // The Users entry keys are only offered when the
                        // selected device has at least one user.
                        has_users: !self.users.is_empty(),
                        selected_new_key,
                    },
                }
            } else {
                Context::Modal(def)
            }
        };
        match resolve(ctx, key.code) {
            // Not in the table: not handled at all.
            None => None,
            Some(KeyResolution::Action(action)) => Some(action),
            Some(KeyResolution::SubmitInput) => self.submit_input(),
            Some(KeyResolution::Internal) => self.apply_internal(key.code),
        }
    }

    /// Submit the typed text of a text-input question (Enter).
    fn submit_input(&mut self) -> Option<Action> {
        let input = std::mem::take(&mut self.input);
        match &self.question {
            // An empty name accepts the suggestion.
            Question::Rename(_, _, suggested) => Some(Action::Rename(if input.is_empty() {
                suggested.clone()
            } else {
                input
            })),
            // An empty user name cancels.
            Question::AddTempUser(_, _) => {
                if input.is_empty() {
                    Some(Action::CancelTempUser)
                } else {
                    Some(Action::TempUserName(input))
                }
            }
            // The config editors pass the typed text through; an empty
            // answer keeps the current value (handled by the state).
            Question::SetUdpPort(_, _) => Some(Action::SettingsUdpPort(input)),
            Question::SetWaitSecs(_, _) => Some(Action::SettingsWaitSecs(input)),
            Question::SetLocalPort(_, _) => Some(Action::LocalPort(input)),
            _ => None,
        }
    }

    /// Apply a key the binding table marked as internal: navigation,
    /// list selection, logs scrolling, help panel, text capture.
    fn apply_internal(&mut self, code: KeyCode) -> Option<Action> {
        // Help panel: scroll it or close it.
        if self.show_help {
            match code {
                KeyCode::Up => self.help_scroll = self.help_scroll.saturating_add(1),
                KeyCode::Down => self.help_scroll = self.help_scroll.saturating_sub(1),
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_add(10),
                KeyCode::PageDown => self.help_scroll = self.help_scroll.saturating_sub(10),
                // Esc is the only key that closes the help panel (the
                // only "close" binding in HELP_BINDINGS); '?' opens it.
                KeyCode::Esc => {
                    self.show_help = false;
                    self.help_scroll = 0;
                }
                _ => {}
            }
            return None;
        }

        // Text-input questions: capture the typed characters.
        if self.question.is_text_input() {
            match code {
                KeyCode::Char(c) => self.input.push(c),
                KeyCode::Backspace => {
                    self.input.pop();
                }
                _ => {}
            }
            return None;
        }

        // Navigation state machine (arrows, Enter, Esc). The selected
        // Devices row's section decides whether Right/Enter from the
        // fullscreen Devices pane open the Users sub-panel — and with no
        // users on the selected device, the Users pane is not reachable.
        let selected_section = self
            .devices_selected
            .and_then(|i| self.devices.get(i))
            .map(|d| d.section);
        let has_users = !self.users.is_empty();
        let new_nav = self.navigation.handle_key(code, selected_section, has_users);
        if new_nav != self.navigation {
            let old_focus = self.navigation.focus;
            self.navigation = new_nav;
            self.active_pane = new_nav.active_pane();

            // Clear selections when switching focus
            if new_nav.focus != old_focus {
                match new_nav.focus {
                    NavFocus::Devices => {
                        self.users_selected = None;
                    }
                    NavFocus::Users => {}
                    NavFocus::Logs => {
                        self.devices_selected = None;
                        self.users_selected = None;
                    }
                    NavFocus::Center => {
                        self.devices_selected = None;
                        self.users_selected = None;
                    }
                }
            }
            return None;
        }

        // List selection (Up/Down in fullscreen lists).
        if let Some(action) = self.navigation.list_nav_action(code) {
            return Some(action);
        }

        // Logs pane scrolling.
        if matches!(self.active_pane, ActivePane::Logs(_)) {
            match code {
                KeyCode::Up => {
                    self.log_scroll = self.log_scroll.saturating_add(1);
                    return None;
                }
                KeyCode::Down => {
                    self.log_scroll = self.log_scroll.saturating_sub(1);
                    return None;
                }
                KeyCode::PageUp => {
                    self.log_scroll = self.log_scroll.saturating_add(10);
                    return None;
                }
                KeyCode::PageDown => {
                    self.log_scroll = self.log_scroll.saturating_sub(10);
                    return None;
                }
                _ => {}
            }
        }

        // Help toggle.
        if code == KeyCode::Char('?') {
            self.show_help = !self.show_help;
            self.help_scroll = 0;
        }
        None
    }

    /// Draw the UI frame.
    pub fn draw(&mut self) -> io::Result<()> {
        self.drain_log();
        // Split borrows: the closure renders from the data while `draw`
        // mutably borrows the terminal.
        let Self {
            terminal,
            log,
            log_scroll,
            question,
            input,
            devices,
            devices_selected,
            users,
            users_selected,
            show_help,
            help_scroll,
            active_pane,
            navigation,
            flashes,
            pulses,
            key_flash,
            ..
        } = self;
        // The log pane always shows the tail (newest lines at the bottom);
        // only an explicitly scrolled fullscreen Logs pane shifts the view.
        let log_scroll = if matches!(*active_pane, ActivePane::Logs(_)) {
            *log_scroll
        } else {
            0
        };
        let mut cursor = None;
        terminal.draw(|frame| {
            // Calculate the height needed for the question block
            let selected_user_external = users_selected
                .and_then(|i| users.get(i))
                .is_some_and(|u| u.incoming.is_some());
            let selected_device = devices_selected
                .and_then(|i| devices.get(i));
            let selected_section = selected_device.map(|d| d.section);
            let local_in_config = selected_device
                .map(|d| d.in_shared_config)
                .unwrap_or(false);
            let selected_new_key = selected_device.is_some_and(|d| {
                d.section == DeviceSection::Added
                    && d.signing_key != super::types::SigningKeyState::Pinned
            });
            let question_ctx = QuestionCtx {
                input,
                pending: devices
                    .iter()
                    .filter(|d| d.section == DeviceSection::Detected)
                    .count(),
                help: *show_help,
                active_pane: *active_pane,
                navigation: *navigation,
                selected_user_external,
                selected_section,
                local_in_config,
                has_users: !users.is_empty(),
                selected_new_key,
                key_flash: key_flash.as_ref(),
            };
            let question_height = calculate_question_height(question, &question_ctx, frame.area().width);
            
            let [main_area, question_area] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(question_height),
            ])
            .areas(frame.area());
            if *show_help {
                // The help panel replaces the main area; the question block stays interactive.
                let visible = main_area.height.saturating_sub(2) as usize;
                let max_scroll = usage_text()
                    .lines()
                    .count()
                    .saturating_sub(visible) as u16;
                let help_scroll_bounded = (*help_scroll).min(max_scroll);
                render_help(frame, main_area, help_scroll_bounded);
            } else {
                // The Logs pane is a small strip at the bottom of the main
                // area, always visible (like the question block below the
                // main area) — so the Devices pane is always big and needs
                // no fullscreen mode. Only the fullscreen Logs pane fills
                // the whole main area.
                let (pane_area, logs_strip) = if matches!(*active_pane, ActivePane::Logs(_)) {
                    (main_area, None)
                } else {
                    split_log_strip(main_area)
                };
                if let Some(logs_area) = logs_strip {
                    let logs_focus = matches!(navigation.focus, NavFocus::Logs);
                    let (border_style, border_type) = if logs_focus {
                        (Style::new().fg(Color::Cyan).bold(), BorderType::Double)
                    } else {
                        (Style::new().fg(Color::Cyan), BorderType::Plain)
                    };
                    render_log(frame, logs_area, log, log_scroll, border_style, border_type);
                }
                render_all_panes(
                    frame,
                    pane_area,
                    *active_pane,
                    navigation.focus,
                    devices,
                    *devices_selected,
                    log,
                    log_scroll,
                    flashes,
                    pulses,
                    users,
                    *users_selected,
                );
            }
            cursor = render_question(frame, question_area, question, &question_ctx);
        })?;
        // Show the text cursor only while typing a name.
        if let Some(position) = cursor {
            let _ = terminal.set_cursor_position(position);
            let _ = terminal.show_cursor();
        } else {
            let _ = terminal.hide_cursor();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::types::{NavFocus, Navigation};

    fn ctx(input: &str) -> QuestionCtx<'_> {
        QuestionCtx {
            input,
            pending: 0,
            help: false,
            active_pane: ActivePane::main_menu(),
            navigation: Navigation {
                focus: NavFocus::Center,
                depth: None,
            },
            selected_user_external: false,
            selected_section: None,
            local_in_config: false,
            has_users: false,
            selected_new_key: false,
            key_flash: None,
        }
    }

    #[test]
    fn text_question_height_grows_when_the_question_wraps() {
        let long_name = "a-very-long-device-hostname-that-wraps".to_string();
        let q = Question::rename(long_name, "suggested".to_string());
        // Wide terminal: question and input each fit on one line.
        assert_eq!(calculate_question_height(&q, &ctx(""), 120), 4);
        // Narrow terminal: the question line wraps, the block must grow so
        // the input line stays visible.
        let narrow = calculate_question_height(&q, &ctx(""), 30);
        assert!(narrow > 4, "height {narrow} should grow past the fixed 4");
        assert!(narrow <= 10, "height is clamped at 10");
    }

    #[test]
    fn text_question_height_counts_a_wrapped_input_line() {
        let q = Question::add_temp_user("dev".to_string());
        // At width 80 (content 78) the question line and a 100-char input
        // each wrap, so the block is taller than the minimum.
        let input = "x".repeat(100);
        let h = calculate_question_height(&q, &ctx(&input), 80);
        assert_eq!(h, 2 + 2 + 2);
        // Wide enough for the question on one line: only a longer input
        // wraps (130 chars + "> " > 118 content width).
        let long_input = "x".repeat(130);
        let h = calculate_question_height(&q, &ctx(&long_input), 120);
        assert_eq!(h, 2 + 1 + 2);
    }

    #[test]
    fn action_question_height_is_unchanged() {
        let q = Question::wipe(3);
        assert_eq!(calculate_question_height(&q, &ctx(""), 120), 4);
    }
}
