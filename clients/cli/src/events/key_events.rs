//! Keyboard event handler — owns all key-to-action translation.
//!
//! Every key is resolved through the [`Keymap`] of the context that has the
//! keyboard ([`keymap`]), the same value the hint rows are drawn from, and
//! `esc` walks the esc ladder ([`escape_step`]).

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use crate::app::question::{choice_of, ApprovalChoice, Confirmed};
use crate::app::App;
use crate::keymap::{Action, Context, InputState, Key, Keymap};
use crate::panels::{ActivePanel, PanelAction};
use crate::slash::{cmd_focus, cmd_matches};

/// What `enter resume` sends after a turn stopped before finishing:
/// the next message resumes the turn whatever its words.
pub(crate) use agent::ladder::RESUME_MESSAGE;

#[derive(Debug)]
pub(crate) enum KeyAction {
    None,
    Quit,
    Cancel,
    Submit(String),
    CyclePermissions,
    /// A panel raised a notice (a guard), or, `failed`, an error (a
    /// validation failure): a notice's `→` row, or `✗`.
    Notice {
        text: String,
        failed: bool,
    },
    /// A panel emitted a [`PanelAction`] that needs run-loop work (agent
    /// round-trip, MCP control, live config apply). The single forwarding
    /// variant for every panel-driven op — `dispatch_key_action` matches the
    /// inner [`PanelAction`] once. Replaces the old panel-parallel variants.
    Panel(PanelAction),
    /// Wipe the entire terminal screen and rebuild the inline TUI from
    /// scratch at row 0. `ctrl+l`, the conventional "clear screen" of
    /// bash/zsh/readline; the input is untouched.
    ClearScreen,
    /// `ctrl+k`: open the palette on everything. The run loop lists
    /// the recent sessions first, which is why it is not opened here.
    OpenPalette,
    /// `y` in the detail view: hand the step's content to the clipboard.
    /// The run loop does it, so a key test never touches the real one.
    CopyStep(String),
    /// User answered the interactive approval prompt. Routed to the agent
    /// as `AgentOp::ApprovalResponse` so the paused tool call resumes
    /// (allow) or is denied; a deny also stops the turn, so the user can
    /// tell Lulu why.
    RespondApproval {
        approval_id: u64,
        answer: agent::ApprovalAnswer,
    },
    /// The user confirmed a destructive action.
    Confirm(Confirmed),
}

/// What `esc` does now: the first step of the esc ladder that
/// applies, and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Escape {
    /// Steps 1 and 2 in the detail view: it closes the search field, or
    /// goes back to the conversation.
    Detail,
    /// Steps 1 and 2 in a sheet: it cancels the field being edited, or goes
    /// back one level (a sub-screen to its list, the list closed).
    Sheet,
    /// Step 2: close the file picker.
    FilePicker,
    /// Step 2: close the slash-command list.
    Commands,
    /// Step 3: answer the open approval with its safe choice.
    Deny,
    /// Step 3: answer the open confirmation with its safe choice.
    Keep,
    /// Step 4: leave the shell card's runs out of the conversation.
    /// The turn goes on.
    Shell,
    /// Step 4: close the aside card. The turn goes on.
    Aside,
    /// Step 5: stop the `!cmd` runs going. The turn goes on.
    StopCommand,
    /// Step 6: stop the running turn. The typed text stays.
    Stop,
    /// Step 7: clear the input on the second press in a row; the first
    /// arms it.
    Clear,
    /// Step 8: nothing.
    Nothing,
}

/// What step 2 closes before a question is answered: a sheet, the file
/// picker or the command list open over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClosesFirst {
    Sheet,
    FilePicker,
    Commands,
}

fn closes_first(app: &App) -> Option<ClosesFirst> {
    if app.panel.is_open() {
        Some(ClosesFirst::Sheet)
    } else if app.composer.picker.is_open() {
        Some(ClosesFirst::FilePicker)
    } else if commands_open(app) {
        Some(ClosesFirst::Commands)
    } else {
        None
    }
}

pub(crate) fn escape_step(app: &App) -> Escape {
    use agent::ladder::Rung;
    let rung = agent::ladder::escape(agent::ladder::Escape {
        detail: app.detail.is_some(),
        surface: closes_first(app).is_some(),
        approval: app.turn.approval_prompt.is_some(),
        confirmation: app.confirmation.is_some(),
        shell: app.shell.is_asking(),
        aside: app.aside.is_open(),
        command: app.shell.is_running(),
        running: app.turn.is_streaming,
        typed: !input_empty(app),
    });
    match rung {
        Rung::Detail => Escape::Detail,
        Rung::Surface => match closes_first(app) {
            Some(ClosesFirst::FilePicker) => Escape::FilePicker,
            Some(ClosesFirst::Commands) => Escape::Commands,
            Some(ClosesFirst::Sheet) | None => Escape::Sheet,
        },
        Rung::Deny => Escape::Deny,
        Rung::Keep => Escape::Keep,
        Rung::Shell => Escape::Shell,
        Rung::Aside => Escape::Aside,
        Rung::StopCommand => Escape::StopCommand,
        Rung::Stop => Escape::Stop,
        Rung::Clear => Escape::Clear,
        Rung::Nothing => Escape::Nothing,
    }
}

/// The input holds no text and no attachment.
fn input_empty(app: &App) -> bool {
    app.composer.input_buf.is_empty() && app.composer.attachments.is_empty()
}

/// Whether the `/` palette is open under the input.
pub(crate) fn commands_open(app: &App) -> bool {
    !cmd_matches(app).is_empty()
}

/// The keymap of the context that has the keyboard: the detail view, which
/// covers the screen; a question (an approval holds the turn, then a
/// confirmation); then an open sheet, the file picker, and the input.
pub(crate) fn keymap(app: &App) -> Keymap {
    if let Some(view) = &app.detail {
        return Keymap::detail(view.search.is_some());
    }
    if let Some(prompt) = &app.turn.approval_prompt {
        return Keymap::approval(
            question_esc(app, Action::Deny),
            prompt.session_rule.is_some(),
        );
    }
    if let Some(confirmation) = &app.confirmation {
        return match confirmation.action {
            Confirmed::TrustPlugin(_) => {
                Keymap::trust_confirmation(question_esc(app, Action::KeepAsking))
            }
            _ => Keymap::confirmation(question_esc(app, Action::Keep)),
        };
    }
    if app.panel.is_open() {
        return app.panel.keymap();
    }
    if app.composer.picker.is_open() {
        return Keymap::file_picker();
    }
    input_keymap(app)
}

/// What `esc` does with a question open: the ladder's step before the
/// question when there is one (a sheet, the file picker or the command list
/// closes first), else the question's safe choice. The detail view never
/// gets here: it has the keyboard before any question (`keymap`), and an
/// approval closes it.
fn question_esc(app: &App, safe: Action) -> Action {
    match closes_first(app) {
        Some(ClosesFirst::Sheet) => app
            .panel
            .keymap()
            .resolve(KeyEvent::from(KeyCode::Esc))
            .unwrap_or(Action::Close),
        Some(ClosesFirst::FilePicker | ClosesFirst::Commands) => Action::Close,
        None => safe,
    }
}

/// The input's keymap in its current state: the `/` palette's keys while it
/// is open under the input.
pub(crate) fn input_keymap(app: &App) -> Keymap {
    Keymap::input(InputState {
        running: app.turn.is_streaming,
        empty: input_empty(app),
        commands_open: commands_open(app),
        history: !app.composer.history.is_empty(),
        aside: app.aside.is_open(),
        answered: app.aside.has_answer(),
        shell: app.shell.is_asking(),
        command: app.shell.is_running(),
        redo: app.turn.redo,
        step: app.has_detail_step(),
    })
}

pub(crate) fn press_key(app: &mut App, key: KeyEvent) -> KeyAction {
    // Any key other than Ctrl+C disarms a pending double-Ctrl+C quit — the
    // second press must be consecutive, not merely within the time window.
    if !Key::ctrl('c').matches(key) {
        app.turn.ctrl_c_armed_at = None;
    }
    // The same for a pending double-esc clear.
    if !Key::ESC.matches(key) {
        app.composer.esc_armed_at = None;
    }
    let action = route_key(app, key);
    // A list `esc` closed stays closed only while the text it closed at does.
    if !app.lists_closed() {
        app.composer.closed_for = None;
    }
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

fn route_key(app: &mut App, key: KeyEvent) -> KeyAction {
    // An open sheet reads its rows again first, so the keymap and the key
    // act on what it shows now: a model list that came in since the last
    // frame is chosen from, not a stale `loading models…`.
    app.refresh_panel();
    // What the last key said in the detail view lasts until the next.
    if let Some(view) = app.detail.as_mut() {
        view.notice = None;
    }
    let keymap = keymap(app);
    if Key::ESC.matches(key) {
        return escape(app);
    }
    let Some(action) = keymap.resolve(key) else {
        if keymap.is_typing(key) {
            return match keymap.context() {
                Context::Sheet => route_panel_key(app, key),
                Context::Detail => {
                    if let Some(edit) = crate::keymap::edit_of(key) {
                        app.type_detail_search(edit);
                    }
                    KeyAction::None
                }
                _ => type_into_input(app, key),
            };
        }
        return KeyAction::None;
    };
    match action {
        Action::Quit => KeyAction::Quit,
        Action::Interrupt => interrupt(app),
        // The screen only: the typed text, its attachments and any
        // open list stay; `ctrl+c` clears the input.
        Action::ClearScreen => KeyAction::ClearScreen,
        Action::Detail => {
            app.open_detail();
            KeyAction::None
        }
        Action::Palette => KeyAction::OpenPalette,
        _ if keymap.context() == Context::Detail => detail_action(app, action, key),
        _ if keymap.context() == Context::Question => answer(app, action, key),
        _ if keymap.context() == Context::Sheet => route_panel_key(app, key),
        _ if keymap.context() == Context::FilePicker => pick_file(app, action, key),
        _ => input_action(app, action, key),
    }
}

/// `esc`: the first step of the ladder that applies. Only the clear's own
/// first press arms it.
fn escape(app: &mut App) -> KeyAction {
    let step = escape_step(app);
    if step != Escape::Clear {
        app.composer.esc_armed_at = None;
    }
    match step {
        Escape::Detail => {
            if let Some(view) = app.detail.as_mut() {
                if view.search.take().is_none() {
                    app.detail = None;
                }
            }
            KeyAction::None
        }
        Escape::Sheet => route_panel_key(app, KeyEvent::from(KeyCode::Esc)),
        Escape::FilePicker | Escape::Commands => {
            app.close_lists();
            KeyAction::None
        }
        Escape::Deny => answer_approval(app, ApprovalChoice::Deny),
        Escape::Keep => {
            app.confirmation = None;
            KeyAction::None
        }
        Escape::Shell => {
            app.skip_shell_runs();
            KeyAction::None
        }
        Escape::Aside => {
            app.dismiss_aside();
            KeyAction::None
        }
        Escape::StopCommand => {
            app.stop_shell_runs();
            KeyAction::None
        }
        Escape::Stop => KeyAction::Cancel,
        Escape::Clear => {
            if app
                .composer
                .esc_armed_at
                .take()
                .is_some_and(|time| time.elapsed() <= crate::app::DOUBLE_PRESS_WINDOW)
            {
                app.clear_input();
            } else {
                app.composer.esc_armed_at = Some(std::time::Instant::now());
            }
            KeyAction::None
        }
        Escape::Nothing => KeyAction::None,
    }
}

/// The detail view's keys: scroll, step, search, copy.
fn detail_action(app: &mut App, action: Action, key: KeyEvent) -> KeyAction {
    match action {
        Action::Scroll => app.scroll_detail(Key::DOWN.matches(key)),
        Action::Step => app.step_detail(Key::RIGHT.matches(key)),
        Action::Search => app.open_detail_search(),
        Action::NextMatch => app.next_detail_match(),
        Action::ClearField => app.clear_detail_search(),
        Action::Copy => {
            if let Some(text) = app.detail_text() {
                return KeyAction::CopyStep(text);
            }
        }
        _ => {}
    }
    KeyAction::None
}

/// A key the open question answers to: moving between an approval's
/// choices, choosing one, or confirming.
fn answer(app: &mut App, action: Action, key: KeyEvent) -> KeyAction {
    if let Some(prompt) = app.turn.approval_prompt.as_mut() {
        let choice = match action {
            Action::Move => {
                prompt.move_focus(Key::DOWN.matches(key));
                return KeyAction::None;
            }
            Action::Answer => prompt.focused(),
            other => match choice_of(other) {
                Some(choice) => choice,
                None => return KeyAction::None,
            },
        };
        return answer_approval(app, choice);
    }
    if !matches!(action, Action::Delete | Action::Trust) {
        return KeyAction::None;
    }
    // A held key is no answer to a trust.
    if action == Action::Trust && key.kind == KeyEventKind::Repeat {
        return KeyAction::None;
    }
    app.confirmation
        .take()
        .map_or(KeyAction::None, |confirmation| {
            KeyAction::Confirm(confirmation.action)
        })
}

/// Close the approval card with `choice` as its answer.
fn answer_approval(app: &mut App, choice: ApprovalChoice) -> KeyAction {
    match app.turn.approval_prompt.take() {
        Some(prompt) => {
            let answer = choice.answer();
            // A deny settles the call's step now (`agent::question`, the same
            // in every frontend): the stop that follows usually ends the turn
            // before the call's own end arrives.
            prompt.settle(choice, &mut app.conversation.transcript);
            KeyAction::RespondApproval {
                approval_id: prompt.approval_id,
                answer,
            }
        }
        None => KeyAction::None,
    }
}

/// `ctrl+c`, the same in every context: stop the running turn, which
/// also withdraws the question it waits on; on an idle, empty input, a second
/// press within the window quits. An open sheet stays open.
fn interrupt(app: &mut App) -> KeyAction {
    if app.turn.is_streaming {
        app.turn.ctrl_c_armed_at = None;
        // The agent drops the pending approval with the turn, so close its
        // card, unless this press only stops waiting on a reply
        // (`dispatch_key_action`): the turn, and its question, go on.
        if app.pending_reply.pending.is_none() {
            app.turn.approval_prompt = None;
        }
        return KeyAction::Cancel;
    }
    if !input_empty(app) {
        return KeyAction::None;
    }
    if app
        .turn
        .ctrl_c_armed_at
        .is_some_and(|time| time.elapsed() <= crate::app::DOUBLE_PRESS_WINDOW)
    {
        return KeyAction::Quit;
    }
    app.turn.ctrl_c_armed_at = Some(std::time::Instant::now());
    KeyAction::None
}

/// Whether the open sheet binds `key` to moving about it (the focus, the
/// tab, back a level, out of an edit), which edits and reloads nothing.
fn only_moves(app: &App, key: KeyEvent) -> bool {
    matches!(
        app.panel.keymap().resolve(key),
        Some(
            Action::Move
                | Action::Section
                | Action::Back
                | Action::Close
                | Action::CancelEdit
                | Action::Keep
                | Action::RevealField
                | Action::HideField
        )
    )
}

/// Route a key to the open panel and translate its [`PanelAction`] reply into
/// a [`KeyAction`]. Owns the whole panel keypath: the panel state machine
/// (`Close` handled inline), the post-save baseline re-seed, and the `PanelAction
/// -> KeyAction::Panel` forwarding for ops that need run-loop work.
/// Precondition: `app.panel.is_open()`.
fn route_panel_key(app: &mut App, key: KeyEvent) -> KeyAction {
    // `/mcp` is normally queued until `TurnIdle`, but the settings sheet
    // reaches the MCP servers mid-turn too. Do not let it edit config or
    // reconcile global MCP clients while an in-flight tool call may still
    // be using them. Keys that only move about still work: `esc` goes back
    // one level, `←` `→` switch tab.
    if app.turn.is_streaming && app.panel.edits_mcp() && !only_moves(app, key) {
        return KeyAction::Notice {
            text: "Finish or cancel the current turn before changing MCP connections.".to_string(),
            failed: false,
        };
    }

    // A reply the agent still owes (a reload, a model change) would race a
    // second config change; moving about changes nothing, so it goes on.
    let config_blocker = if config_mutating_panel(&app.panel) && !only_moves(app, key) {
        app.pending_agent_reply_label()
    } else {
        None
    };
    if let Some(label) = config_blocker {
        return KeyAction::Notice {
            text: format!(
                "Still waiting for {label}; close this panel or wait before changing settings."
            ),
            failed: false,
        };
    }

    let action = app.panel.send_key(
        key,
        &mut app.settings.config,
        &mut app.settings.global_config,
        &app.settings.config_writer,
    );
    // `/settings` opens on the tab last shown.
    if let Some(tab) = app.panel.settings_tab() {
        app.settings_tab = tab;
    }
    // Panels that mutate config enqueue a global-doc write. Flush and re-seed
    // our stamp baseline so the external-edit watcher doesn't treat this
    // TUI-initiated save as an external reload.
    app.record_config_stamp();
    match action {
        PanelAction::None => KeyAction::None,
        PanelAction::Close => {
            app.panel = ActivePanel::None;
            KeyAction::None
        }
        PanelAction::Message(text) => KeyAction::Notice { text, failed: true },
        PanelAction::RunSlashCommand(command) => {
            app.panel = ActivePanel::None;
            KeyAction::Submit(command)
        }
        PanelAction::OpenSettings { tab, row } => {
            crate::slash::info::open(app, tab, Some(&row));
            KeyAction::None
        }
        PanelAction::CompleteInput(text) => {
            app.panel = ActivePanel::None;
            app.composer.cursor_pos = text.chars().count();
            app.composer.input_buf = text;
            KeyAction::None
        }
        // Everything else needs run-loop work (agent round-trip, MCP
        // control, live config apply) — forward it for `dispatch_key_action`.
        action => KeyAction::Panel(action),
    }
}

fn config_mutating_panel(panel: &ActivePanel) -> bool {
    matches!(
        panel,
        ActivePanel::Settings(_) | ActivePanel::Skills(_) | ActivePanel::Plugins(_)
    )
}

/// The file picker's keys; typing is handled with the input's.
fn pick_file(app: &mut App, action: Action, key: KeyEvent) -> KeyAction {
    match action {
        Action::Move if key.code == KeyCode::Up => {
            app.composer.picker.move_focus(-1);
        }
        Action::Move => app.composer.picker.move_focus(1),
        Action::Insert | Action::InsertAndType => {
            app.complete_at_mention(action == Action::InsertAndType);
        }
        // The picker closes with the text it was narrowing on.
        Action::ClearInput => app.clear_input(),
        _ => {}
    }
    KeyAction::None
}

/// The input's keys, with the slash-command list open or not.
fn input_action(app: &mut App, action: Action, key: KeyEvent) -> KeyAction {
    let up = key.code == KeyCode::Up;
    match action {
        Action::Send | Action::Queue => {
            let text = app.take_input();
            if !text.trim().is_empty() {
                return KeyAction::Submit(text);
            }
        }
        Action::NewLine => app.insert_char('\n'),
        Action::History if up => app.history_up(),
        Action::History => app.history_down(),
        Action::Commands => app.insert_char('/'),
        Action::Files => app.insert_char('@'),
        Action::Shell => app.insert_char('!'),
        Action::Keys => return KeyAction::Submit("/keys".to_string()),
        // Any message resumes an unfinished turn; this one says only that.
        Action::Resume => return KeyAction::Submit(RESUME_MESSAGE.to_string()),
        Action::TryAgain => return KeyAction::Submit("/retry".to_string()),
        Action::CycleMode => return KeyAction::CyclePermissions,
        Action::ClearInput => app.clear_input(),
        Action::KeepAnswer => app.keep_aside(),
        Action::SaveRun => app.save_shell_runs(),
        Action::Skip => app.skip_shell_runs(),
        Action::Move => {
            // `palette_idx` counts moves from where the focus starts.
            let (matches, focus) = cmd_focus(app);
            let target = if up {
                focus.saturating_sub(1)
            } else {
                (focus + 1).min(matches.len().saturating_sub(1))
            };
            app.composer.palette_idx += target as i32 - focus as i32;
        }
        Action::Complete => {
            let (matches, focus) = cmd_focus(app);
            if let Some(command) = matches.get(focus) {
                app.composer.input_buf = format!("/{} ", command.name);
                app.composer.cursor_pos = app.composer.input_buf.chars().count();
                app.composer.palette_idx = 0;
            }
        }
        Action::RunCommand => return run_command(app),
        _ => {}
    }
    KeyAction::None
}

fn run_command(app: &mut App) -> KeyAction {
    let (matches, focus) = cmd_focus(app);
    let Some(command) = matches.get(focus) else {
        return KeyAction::None;
    };
    let text = format!("/{}", command.name);
    app.composer.input_buf.clear();
    app.composer.cursor_pos = 0;
    app.composer.palette_idx = 0;
    KeyAction::Submit(text)
}

/// Typing into the input box: characters, deletion and caret moves.
fn type_into_input(app: &mut App, key: KeyEvent) -> KeyAction {
    match key.code {
        KeyCode::Left => app.move_left(),
        KeyCode::Right => app.move_right(),
        KeyCode::Char('a') if Key::ctrl('a').matches(key) => app.composer.cursor_pos = 0,
        KeyCode::Char('e') if Key::ctrl('e').matches(key) => {
            app.composer.cursor_pos = app.composer.input_buf.chars().count();
        }
        KeyCode::Backspace => app.delete_before(),
        KeyCode::Delete => app.delete_after(),
        KeyCode::Char(character) => {
            app.insert_char(character);
            app.composer.palette_idx = 0;
        }
        _ => {}
    }
    KeyAction::None
}

#[cfg(test)]
mod keymap_tests;
#[cfg(test)]
mod tests;
