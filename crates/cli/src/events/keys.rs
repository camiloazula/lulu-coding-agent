//! Keyboard event handler — owns all key-to-action translation.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::App;
use crate::panels::{ActivePanel, PanelAction};
use crate::slash::cmd_matches;

#[derive(Debug)]
pub(crate) enum KeyAction {
    None,
    Quit,
    Cancel,
    Submit(String),
    CyclePermissions,
    /// Panel asked to surface a system message after closing.
    SystemMessage(String),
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
        app.ctrl_c_armed_at = None;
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
/// (Close / `CloseWithMessage` handled inline), the post-save mtime re-seed, and
/// the `PanelAction -> KeyAction::Panel` forwarding for ops that need run-loop
/// work. Precondition: `app.panel.is_open()`.
fn route_panel_key(app: &mut App, key: KeyEvent) -> KeyAction {
    let action = app.panel.handle_key(
        key,
        &mut app.config,
        &mut app.global_config,
        &app.config_writer,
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
        PanelAction::CloseWithMessage(msg) => {
            app.panel = ActivePanel::None;
            KeyAction::SystemMessage(msg)
        }
        PanelAction::Message(msg) => KeyAction::SystemMessage(msg),
        // Everything else needs run-loop work (engine round-trip, browser
        // control, live config apply) — forward it for `dispatch_key_action`.
        action => KeyAction::Panel(action),
    }
}

fn handle_key_inner(app: &mut App, key: KeyEvent) -> KeyAction {
    // Ctrl+Q — always quit, even from a panel.
    if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return KeyAction::Quit;
    }

    // ── interactive approval prompt ───────────────────────────────────────────
    // When an approval prompt is up, it owns the keyboard: y/Y/Enter allow,
    // n/N/Esc deny, everything else is swallowed so stray keys can't leak
    // into the input or trigger other actions while the turn is paused.
    if let Some(prompt) = &app.approval_prompt {
        let approval_id = prompt.approval_id;
        let allow = match key.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => Some(true),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(false),
            _ => None,
        };
        if let Some(allow) = allow {
            app.approval_prompt = None;
            return KeyAction::RespondApproval { approval_id, allow };
        }
        return KeyAction::None;
    }

    // ── panel routing ─────────────────────────────────────────────────────────
    // When a panel is open it owns every other key. Esc / Enter / arrows /
    // typing all go to the panel handler; only Ctrl+Q escapes. Ctrl+C inside a
    // panel is a deliberate (unlabeled) Esc alias — cancel edit / back out of
    // a drill / close — so a reflexive Ctrl+C never quits from a panel.
    if app.panel.is_open() {
        let key = if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            KeyEvent::from(KeyCode::Esc)
        } else {
            key
        };
        return route_panel_key(app, key);
    }

    // Ctrl+C — cancel streaming if active; otherwise quitting takes TWO
    // consecutive presses within CTRL_C_QUIT_WINDOW (the first arms and the
    // status bar shows "press ctrl+c again to exit"), so a stray Ctrl+C can't
    // kill the session. Ctrl+Q remains the immediate quit.
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        if app.is_streaming {
            // Cancelling a turn never counts toward quitting.
            app.ctrl_c_armed_at = None;
            return KeyAction::Cancel;
        }
        if app
            .ctrl_c_armed_at
            .is_some_and(|t| t.elapsed() <= crate::app::CTRL_C_QUIT_WINDOW)
        {
            return KeyAction::Quit;
        }
        app.ctrl_c_armed_at = Some(std::time::Instant::now());
        return KeyAction::None;
    }
    // Esc — cancel streaming if active, else clear input. Never quits.
    if key.code == KeyCode::Esc {
        if app.is_streaming {
            return KeyAction::Cancel;
        }
        app.input_buf.clear();
        app.attachments.clear();
        app.cursor_pos = 0;
        app.palette_idx = 0;
        app.history_idx = -1;
        return KeyAction::None;
    }
    // Shift+Tab — cycle permissions
    if key.code == KeyCode::BackTab {
        return KeyAction::CyclePermissions;
    }
    // Ctrl+R — toggle expand/collapse on ALL settled Thinking blocks in the
    // current turn as one unit (a turn often has several). Mirrors Claude
    // Code's binding. The toggle is per-block view state (lives on
    // `TurnBlock::Thinking.expanded`) — blocks default to collapsed and Ctrl+R
    // reveals the whole turn's reasoning without any global setting.
    if key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return KeyAction::ToggleThinking;
    }
    // Ctrl+L — clear input AND the terminal screen. Matches bash/zsh
    // convention. Without the screen wipe + viewport reset, a previous
    // bottom-anchored chrome would leave the input stranded mid-screen
    // with stale rows above it (see `Terminal::clear_and_anchor_top`).
    //
    // Cmd+K (KeyModifiers::SUPER on macOS, sometimes META on Linux) maps
    // to the same action. On macOS Terminal.app and iTerm2 with default
    // settings, Cmd+K is intercepted by the terminal app before it ever
    // reaches us — but for users who remap their terminal to forward
    // Cmd-keys (or who use a terminal that does so by default), this
    // gives them the native "Cmd+K clears" experience without needing
    // to learn Ctrl+L. Recommended terminal config: remap Cmd+K to send
    // Ctrl+L (hex 0x0c); this branch is the fallback for forwarders.
    let is_ctrl_l = key.code == KeyCode::Char('l') && key.modifiers.contains(KeyModifiers::CONTROL);
    let is_cmd_k = key.code == KeyCode::Char('k')
        && (key.modifiers.contains(KeyModifiers::SUPER)
            || key.modifiers.contains(KeyModifiers::META));
    if is_ctrl_l || is_cmd_k {
        app.input_buf.clear();
        app.cursor_pos = 0;
        app.palette_idx = 0;
        app.fp_entries.clear();
        app.fp_at_char = None;
        return KeyAction::ClearScreen;
    }

    // ── @-mention file picker ────────────────────────────────────────────────
    // When an `@`-fragment is open, the picker owns arrow keys, Tab and Enter
    // so the user can drill into the tree. Typing keeps appending characters
    // to the input (refresh runs at the bottom).
    if !app.fp_entries.is_empty() {
        let n = app.fp_entries.len();
        if key.code == KeyCode::Up {
            if app.fp_idx > 0 {
                app.fp_idx -= 1;
            }
            return KeyAction::None;
        }
        if key.code == KeyCode::Down {
            if app.fp_idx + 1 < n {
                app.fp_idx += 1;
            }
            return KeyAction::None;
        }
        if key.code == KeyCode::Tab {
            // Tab inserts the path. Dirs keep the picker open; files
            // intentionally don't add a trailing space so the user can append.
            if let Some(entry) = app.fp_entries.get(app.fp_idx).cloned() {
                app.complete_at_mention(&entry, false);
            }
            return KeyAction::None;
        }
        if key.code == KeyCode::Enter {
            // Enter finalises the selection with a trailing space.
            if let Some(entry) = app.fp_entries.get(app.fp_idx).cloned() {
                app.complete_at_mention(&entry, true);
            }
            return KeyAction::None;
        }
    }

    // ── palette navigation ────────────────────────────────────────────────────
    let matches = cmd_matches(app);
    let palette_active = !matches.is_empty();
    if palette_active {
        let max_idx = matches.len() as i32 - 1;
        if key.code == KeyCode::Up {
            app.palette_idx = (app.palette_idx - 1).max(0);
            return KeyAction::None;
        }
        if key.code == KeyCode::Down {
            app.palette_idx = (app.palette_idx + 1).min(max_idx);
            return KeyAction::None;
        }
        if key.code == KeyCode::Tab {
            let idx = app.palette_idx as usize;
            if let Some(cmd) = matches.get(idx) {
                app.input_buf = format!("/{} ", cmd.name);
                app.cursor_pos = app.input_buf.chars().count();
                app.palette_idx = 0;
            }
            return KeyAction::None;
        }
        // → selects like Enter, but ONLY with the cursor at the end of the
        // input — mid-input it stays cursor movement (falls through to the
        // input-line handler below), so editing a typo can't fire a command.
        let right_selects =
            key.code == KeyCode::Right && app.cursor_pos == app.input_buf.chars().count();
        if key.code == KeyCode::Enter || right_selects {
            let idx = app.palette_idx as usize;
            if let Some(cmd) = matches.get(idx) {
                let text = format!("/{}", cmd.name);
                app.input_buf.clear();
                app.cursor_pos = 0;
                app.palette_idx = 0;
                return KeyAction::Submit(text);
            }
        }
    }

    // ── history (when no palette) ─────────────────────────────────────────────
    if !palette_active {
        if key.code == KeyCode::Up {
            app.history_up();
            return KeyAction::None;
        }
        if key.code == KeyCode::Down {
            app.history_down();
            return KeyAction::None;
        }
    }

    // ── cursor movement ───────────────────────────────────────────────────────
    if key.code == KeyCode::Left {
        app.move_left();
        return KeyAction::None;
    }
    if key.code == KeyCode::Right {
        app.move_right();
        return KeyAction::None;
    }
    if key.code == KeyCode::Char('a') && key.modifiers.contains(KeyModifiers::CONTROL) {
        app.cursor_pos = 0;
        return KeyAction::None;
    }
    if key.code == KeyCode::Char('e') && key.modifiers.contains(KeyModifiers::CONTROL) {
        app.cursor_pos = app.input_buf.chars().count();
        return KeyAction::None;
    }

    // ── editing ───────────────────────────────────────────────────────────────
    if key.code == KeyCode::Backspace {
        app.delete_before();
        return KeyAction::None;
    }
    if key.code == KeyCode::Delete {
        app.delete_after();
        return KeyAction::None;
    }

    // ── Enter / Shift+Enter ──────────────────────────────────────────────────
    // Shift+Enter inserts a newline (multi-line input). Plain Enter submits.
    // Must be checked in this order — bare Enter has no modifier, Shift+Enter
    // has the SHIFT bit, so the modifier check has to come first. Modifier
    // detection on Enter requires the Kitty keyboard protocol; we push
    // those flags in `runtime::terminal::setup`.
    if key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::SHIFT) {
        app.insert_char('\n');
        return KeyAction::None;
    }
    if key.code == KeyCode::Enter {
        let text = app.take_input();
        if text.trim().is_empty() {
            return KeyAction::None;
        }
        return KeyAction::Submit(text);
    }

    // ── regular char ─────────────────────────────────────────────────────────
    if let KeyCode::Char(ch) = key.code {
        if !key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT)
        {
            app.insert_char(ch);
            app.palette_idx = 0;
        }
    }
    KeyAction::None
}
