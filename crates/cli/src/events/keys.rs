//! Keyboard event handler — owns all key-to-action translation.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::App;
use crate::panels::{ActivePanel, CommandResultTone, PanelAction};
use crate::slash::cmd_matches;

#[derive(Debug)]
pub(crate) enum KeyAction {
    None,
    Quit,
    Cancel,
    Submit(String),
    CyclePermissions,
    /// A panel raised a notice (a guard or a validation failure). Rendered as
    /// the `name (value)` command row of the command the panel belongs to, so
    /// it looks the same as the typed-argument form would.
    CommandNotice {
        command: &'static str,
        tone: CommandResultTone,
        text: String,
    },
    /// A panel emitted a [`PanelAction`] that needs run-loop work (engine
    /// round-trip, browser control, live config apply). The single forwarding
    /// variant for every panel-driven op — `dispatch_key_action` matches the
    /// inner [`PanelAction`] once. Replaces the old panel-parallel variants.
    Panel(PanelAction),
    /// Wipe the entire terminal screen and rebuild the inline TUI from
    /// scratch at row 0. Triggered by Ctrl+L (or Cmd+K, on terminals
    /// configured to forward it) — matches the conventional "clear
    /// screen" keybind in bash/zsh/readline.
    ClearScreen,
    /// Toggle expanded/collapsed on the most recent settled Thinking
    /// block in scrollback (Ctrl+R). Flips the `expanded` field on the
    /// last `TurnBlock::Thinking` in `transcript_cells` and triggers a
    /// reflow so scrollback re-renders at the new height.
    ToggleThinking,
    /// User answered the interactive approval prompt. Routed to the engine
    /// as `EngineOp::ApprovalResponse` so the paused tool call resumes
    /// (allow) or is denied.
    RespondApproval {
        approval_id: u64,
        allow: bool,
    },
}

pub(crate) fn handle_key(app: &mut App, key: KeyEvent) -> KeyAction {
    // Any key other than Ctrl+C disarms a pending double-Ctrl+C quit — the
    // second press must be consecutive, not merely within the time window.
    if !(key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)) {
        app.turn.ctrl_c_armed_at = None;
    }
    let action = handle_key_inner(app, key);
    // Re-evaluate the file picker after every key — input may have been
    // mutated (chars typed, backspace, history nav, etc.) and we want the
    // picker entries to track the cursor in real time. Cheap: the index is
    // already cached and query_files filters in O(n) on a small list.
    // Runs even while a turn is in flight — input editing stays fully
    // functional during streaming so the user can compose the next
    // message (or queue several) without waiting.
    app.refresh_file_picker();
    action
}

/// Route a key to the open panel and translate its [`PanelAction`] reply into
/// a [`KeyAction`]. Owns the whole panel keypath: the panel state machine
/// (`Close` handled inline), the post-save mtime re-seed, and the `PanelAction
/// -> KeyAction::Panel` forwarding for ops that need run-loop work.
/// Precondition: `app.panel.is_open()`.
fn route_panel_key(app: &mut App, key: KeyEvent) -> KeyAction {
    // `/mcp` is normally queued until `TurnIdle`, so this state is only a
    // defensive fallback (for example, a future programmatic panel open).
    // Do not let the panel edit config or reconcile global MCP clients while
    // an in-flight tool call may still be using them.
    if app.turn.is_streaming && matches!(app.panel, ActivePanel::Mcp(_)) {
        if key.code == KeyCode::Esc {
            app.panel = ActivePanel::None;
            return KeyAction::None;
        }
        return KeyAction::CommandNotice {
            command: app.panel.command_name(),
            tone: CommandResultTone::Warning,
            text: "Finish or cancel the current turn before changing MCP connections.".to_string(),
        };
    }

    let config_blocker = if config_mutating_panel(&app.panel) {
        app.pending_engine_reply_label()
    } else {
        None
    };
    if let Some(label) = config_blocker {
        if key.code == KeyCode::Esc {
            app.panel = ActivePanel::None;
            return KeyAction::None;
        }
        return KeyAction::CommandNotice {
            command: app.panel.command_name(),
            tone: CommandResultTone::Warning,
            text: format!(
                "Still waiting for {label}; close this panel or wait before changing settings."
            ),
        };
    }

    // Captured before the panel handles the key: a handler may close it.
    let command = app.panel.command_name();
    let action = app.panel.handle_key(
        key,
        &mut app.settings.config,
        &mut app.settings.global_config,
        &app.settings.config_writer,
    );
    // Panels that mutate config enqueue a global-doc write. Flush and re-seed
    // our mtime baseline so the external-edit watcher doesn't treat this
    // TUI-initiated save as an external reload.
    app.record_config_mtime();
    match action {
        PanelAction::None => KeyAction::None,
        PanelAction::Close => {
            app.panel = ActivePanel::None;
            KeyAction::None
        }
        PanelAction::Message(text) => KeyAction::CommandNotice {
            command,
            tone: CommandResultTone::Error,
            text,
        },
        PanelAction::RunSlashCommand(command) => {
            app.panel = ActivePanel::None;
            KeyAction::Submit(command)
        }
        // Everything else needs run-loop work (engine round-trip, browser
        // control, live config apply) — forward it for `dispatch_key_action`.
        action => KeyAction::Panel(action),
    }
}

fn config_mutating_panel(panel: &ActivePanel) -> bool {
    matches!(
        panel,
        ActivePanel::Browser(_)
            | ActivePanel::Capabilities(_)
            | ActivePanel::CapabilitySettings(_)
            | ActivePanel::Mcp(_)
            | ActivePanel::Model(_)
            | ActivePanel::Permissions(_)
            | ActivePanel::Profile(_)
            | ActivePanel::Skills(_)
            | ActivePanel::Thinking(_)
            | ActivePanel::Logger(_)
            | ActivePanel::Telemetry(_)
    )
}

fn handle_key_inner(app: &mut App, key: KeyEvent) -> KeyAction {
    if let Some(action) = route_modal_key(app, key) {
        return action;
    }
    if let Some(action) = route_global_key(app, key) {
        return action;
    }
    if let Some(action) = route_file_picker_key(app, key) {
        return action;
    }
    let (palette_active, palette_action) = route_palette_key(app, key);
    if let Some(action) = palette_action {
        return action;
    }
    if let Some(action) = route_history_key(app, key, palette_active) {
        return action;
    }
    route_composer_key(app, key)
}

/// Approval and panel state own the keyboard before any global/composer route.
fn route_modal_key(app: &mut App, key: KeyEvent) -> Option<KeyAction> {
    if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Some(KeyAction::Quit);
    }

    if let Some(prompt) = &app.turn.approval_prompt {
        let approval_id = prompt.approval_id;
        let allow = match key.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => Some(true),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(false),
            _ => None,
        };
        if let Some(allow) = allow {
            app.turn.approval_prompt = None;
            return Some(KeyAction::RespondApproval { approval_id, allow });
        }
        return Some(KeyAction::None);
    }

    if app.panel.is_open() {
        let key = if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            KeyEvent::from(KeyCode::Esc)
        } else {
            key
        };
        return Some(route_panel_key(app, key));
    }
    None
}

/// Process global bindings after modal ownership and before picker/composer input.
fn route_global_key(app: &mut App, key: KeyEvent) -> Option<KeyAction> {
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        if app.turn.is_streaming {
            app.turn.ctrl_c_armed_at = None;
            return Some(KeyAction::Cancel);
        }
        if app
            .turn
            .ctrl_c_armed_at
            .is_some_and(|time| time.elapsed() <= crate::app::CTRL_C_QUIT_WINDOW)
        {
            return Some(KeyAction::Quit);
        }
        app.turn.ctrl_c_armed_at = Some(std::time::Instant::now());
        return Some(KeyAction::None);
    }

    if key.code == KeyCode::Esc {
        if app.turn.is_streaming {
            return Some(KeyAction::Cancel);
        }
        app.composer.input_buf.clear();
        app.composer.attachments.clear();
        app.composer.cursor_pos = 0;
        app.composer.palette_idx = 0;
        app.composer.history_idx = -1;
        return Some(KeyAction::None);
    }
    if key.code == KeyCode::BackTab {
        return Some(KeyAction::CyclePermissions);
    }
    if key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Some(KeyAction::ToggleThinking);
    }

    let clear_screen =
        key.code == KeyCode::Char('l') && key.modifiers.contains(KeyModifiers::CONTROL);
    let clear_screen = clear_screen
        || (key.code == KeyCode::Char('k')
            && (key.modifiers.contains(KeyModifiers::SUPER)
                || key.modifiers.contains(KeyModifiers::META)));
    if clear_screen {
        app.composer.input_buf.clear();
        app.composer.cursor_pos = 0;
        app.composer.palette_idx = 0;
        app.composer.fp_entries.clear();
        app.composer.fp_at_char = None;
        return Some(KeyAction::ClearScreen);
    }
    None
}

fn route_file_picker_key(app: &mut App, key: KeyEvent) -> Option<KeyAction> {
    if app.composer.fp_entries.is_empty() {
        return None;
    }
    let entry_count = app.composer.fp_entries.len();
    match key.code {
        KeyCode::Up => {
            app.composer.fp_idx = app.composer.fp_idx.saturating_sub(1);
            Some(KeyAction::None)
        }
        KeyCode::Down => {
            if app.composer.fp_idx + 1 < entry_count {
                app.composer.fp_idx += 1;
            }
            Some(KeyAction::None)
        }
        KeyCode::Tab | KeyCode::Enter => {
            if let Some(entry) = app.composer.fp_entries.get(app.composer.fp_idx).cloned() {
                app.complete_at_mention(&entry, key.code == KeyCode::Enter);
            }
            Some(KeyAction::None)
        }
        _ => None,
    }
}

/// Returns whether the palette is open plus an action when it consumes the key.
fn route_palette_key(app: &mut App, key: KeyEvent) -> (bool, Option<KeyAction>) {
    let matches = cmd_matches(app);
    if matches.is_empty() {
        return (false, None);
    }

    let max_idx = matches.len() as i32 - 1;
    let action = match key.code {
        KeyCode::Up => {
            app.composer.palette_idx = (app.composer.palette_idx - 1).max(0);
            Some(KeyAction::None)
        }
        KeyCode::Down => {
            app.composer.palette_idx = (app.composer.palette_idx + 1).min(max_idx);
            Some(KeyAction::None)
        }
        KeyCode::Tab => {
            let idx = app.composer.palette_idx as usize;
            if let Some(command) = matches.get(idx) {
                app.composer.input_buf = format!("/{} ", command.name);
                app.composer.cursor_pos = app.composer.input_buf.chars().count();
                app.composer.palette_idx = 0;
            }
            Some(KeyAction::None)
        }
        KeyCode::Enter => select_palette_command(app, &matches),
        KeyCode::Right if app.composer.cursor_pos == app.composer.input_buf.chars().count() => {
            select_palette_command(app, &matches)
        }
        _ => None,
    };
    (true, action)
}

fn select_palette_command(app: &mut App, matches: &[crate::slash::Cmd]) -> Option<KeyAction> {
    let command = matches.get(app.composer.palette_idx as usize)?;
    let text = format!("/{}", command.name);
    app.composer.input_buf.clear();
    app.composer.cursor_pos = 0;
    app.composer.palette_idx = 0;
    Some(KeyAction::Submit(text))
}

fn route_history_key(app: &mut App, key: KeyEvent, palette_active: bool) -> Option<KeyAction> {
    if palette_active {
        return None;
    }
    match key.code {
        KeyCode::Up => {
            app.history_up();
            Some(KeyAction::None)
        }
        KeyCode::Down => {
            app.history_down();
            Some(KeyAction::None)
        }
        _ => None,
    }
}

fn route_composer_key(app: &mut App, key: KeyEvent) -> KeyAction {
    match key.code {
        KeyCode::Left => app.move_left(),
        KeyCode::Right => app.move_right(),
        KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.composer.cursor_pos = 0;
        }
        KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.composer.cursor_pos = app.composer.input_buf.chars().count();
        }
        KeyCode::Backspace => app.delete_before(),
        KeyCode::Delete => app.delete_after(),
        KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => app.insert_char('\n'),
        KeyCode::Enter => {
            let text = app.take_input();
            if !text.trim().is_empty() {
                return KeyAction::Submit(text);
            }
        }
        KeyCode::Char(character)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            app.insert_char(character);
            app.composer.palette_idx = 0;
        }
        _ => {}
    }
    KeyAction::None
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::panels::{ActivePanel, HelpCommand, HelpPanel, McpPanel, ProfilePanel};

    fn help_panel() -> ActivePanel {
        ActivePanel::Help(HelpPanel::new(vec![HelpCommand {
            name: "status".to_string(),
            desc: "Show status".to_string(),
            usage: String::new(),
            aliases: Vec::new(),
        }]))
    }

    #[test]
    fn enter_on_help_command_submits_command_and_closes_panel() {
        let mut app = App::new(
            Some(model::ModelRef::new(model::Provider::OpenAi, "test-model")),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            vec![],
        );
        app.panel = help_panel();
        app.begin_engine_reply(crate::app::PendingEngineReplyKind::ModelChange)
            .unwrap();

        let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

        assert!(matches!(action, KeyAction::Submit(command) if command == "/status"));
        assert!(matches!(app.panel, ActivePanel::None));
    }

    #[test]
    fn approval_prompt_has_precedence_over_an_open_panel() {
        let mut app = App::new(
            Some("openai:test".parse().unwrap()),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            vec![],
        );
        app.panel = help_panel();
        app.turn.approval_prompt = Some(crate::app::ApprovalPrompt {
            approval_id: 42,
            tool_name: "read".to_string(),
            args: serde_json::Value::Null,
        });

        let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

        assert!(matches!(
            action,
            KeyAction::RespondApproval {
                approval_id: 42,
                allow: true
            }
        ));
        assert!(app.turn.approval_prompt.is_none());
        assert!(matches!(app.panel, ActivePanel::Help(_)));
    }

    #[test]
    fn pending_rebuild_blocks_panel_mutation_before_handler_runs() {
        let mut app = App::new(
            Some("openai:test".parse().unwrap()),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            vec![],
        );
        app.panel = ActivePanel::Profile(ProfilePanel::new(&app.settings.config));
        app.begin_engine_reply(crate::app::PendingEngineReplyKind::ModelChange)
            .unwrap();

        let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

        assert!(matches!(
            action,
            KeyAction::CommandNotice { command: "profile", tone: CommandResultTone::Warning, text }
                if text.contains("model change")
        ));
        assert!(app.settings.config.profile.is_none());
        assert!(matches!(app.panel, ActivePanel::Profile(_)));
    }

    #[test]
    fn active_turn_blocks_mcp_panel_before_it_can_touch_connections() {
        let mut app = App::new(
            Some("openai:test".parse().unwrap()),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            vec![],
        );
        app.panel = ActivePanel::Mcp(McpPanel::new(app.settings.capabilities.mcp.clone()));
        app.start_stream();

        let action = handle_key(&mut app, KeyEvent::from(KeyCode::Char('r')));

        assert!(matches!(
            action,
            KeyAction::CommandNotice { command: "mcp", tone: CommandResultTone::Warning, text }
                if text.contains("current turn")
        ));
        assert!(app.pending_reply.pending.is_none());
        assert!(matches!(app.panel, ActivePanel::Mcp(_)));
    }
}
