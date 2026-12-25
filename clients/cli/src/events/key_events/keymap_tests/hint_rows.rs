//! Key tests of the hint rows, and of approvals, confirmations, the question row and asides.

use crossterm::event::KeyEventKind;

use super::*;

/// Bindings whose every effect reaches outside the TUI (the logger swaps
/// the process's log layer): shown and resolved, never pressed here.
const NOT_PRESSED: &[(&str, Action)] = &[
    ("sheet: logs", Action::Toggle),
    ("sheet: logs, a level", Action::Choose),
];

/// The state `setup` builds, as the run loop has drawn it before any key:
/// the open sheet brought up to date with the session, so a key is judged
/// only by what it changes.
fn drawn(setup: fn() -> App) -> App {
    let mut app = setup();
    app.refresh_panel();
    app
}

/// In each of `states`, every key a hint row shows does something in that
/// context, and every key that does something is on the row, unless it types
/// into a field or is an app key (quit, stop, clear the screen), which hint
/// rows leave out.
fn shown_keys_are_accepted_and_accepted_keys_shown(states: Vec<Setup>) {
    let events = universe();
    for (name, setup) in states {
        let keymap = keymap(&setup());
        assert!(!keymap.bindings().is_empty(), "{name}: an empty hint row");

        // Shown → accepted: some key of every binding changes something.
        for binding in keymap.bindings().iter().chain(keymap.choices()) {
            if NOT_PRESSED.contains(&(name, binding.action)) {
                continue;
            }
            let acted = binding.keys.iter().any(|key| {
                let mut app = drawn(setup);
                let before = snapshot(&app);
                let action = press_key(&mut app, key_event(*key));
                !matches!(action, KeyAction::None) || snapshot(&app) != before
            });
            assert!(
                acted,
                "{name}: `{} {}` is shown but does nothing",
                binding.label(),
                binding.action.words()
            );
        }

        // Accepted → shown: a key the keymap neither binds nor types does
        // nothing at all.
        let mut app = drawn(setup);
        let before = snapshot(&app);
        for event in &events {
            if keymap.resolve(*event).is_some() || keymap.is_typing(*event) {
                continue;
            }
            let action = press_key(&mut app, *event);
            assert!(
                matches!(action, KeyAction::None),
                "{name}: {event:?} is not shown but acts: {action:?}"
            );
            assert_eq!(
                snapshot(&app),
                before,
                "{name}: {event:?} is not shown but changes the screen"
            );
        }
    }
}

/// The detail view's hint rows show exactly the keys it answers to.
#[tokio::test]
async fn the_detail_views_hint_rows_show_the_keys_it_accepts() {
    shown_keys_are_accepted_and_accepted_keys_shown(detail_states());
}

/// The input's hint rows show exactly the keys it answers to.
#[tokio::test]
async fn the_inputs_hint_rows_show_the_keys_it_accepts() {
    shown_keys_are_accepted_and_accepted_keys_shown(input_states());
}

/// The cards' hint rows show exactly the keys they answer to.
#[tokio::test]
async fn the_cards_hint_rows_show_the_keys_they_accept() {
    shown_keys_are_accepted_and_accepted_keys_shown(card_states());
}

/// The sheets' hint rows show exactly the keys they answer to.
#[tokio::test]
async fn the_sheets_hint_rows_show_the_keys_they_accept() {
    shown_keys_are_accepted_and_accepted_keys_shown(sheet_states());
}

/// The form sheets' hint rows show exactly the keys they answer to.
#[tokio::test]
async fn the_form_sheets_hint_rows_show_the_keys_they_accept() {
    shown_keys_are_accepted_and_accepted_keys_shown(form_sheet_states());
}

/// The palette's hint rows show exactly the keys it answers to.
#[tokio::test]
async fn the_palettes_hint_rows_show_the_keys_it_accepts() {
    shown_keys_are_accepted_and_accepted_keys_shown(palette_states());
}

/// An approval's choices: each letter picks its choice, `↑↓` move
/// the focus (stopping at the ends) and `enter` picks the focused one; `a`
/// works only when a session rule is offered.
#[test]
fn an_approval_is_answered_by_letter_or_by_focus() {
    let answer = |keys: &[KeyCode]| {
        let mut app = test_app();
        ask(&mut app);
        let mut last = KeyAction::None;
        for key in keys {
            last = press(&mut app, *key);
        }
        match last {
            KeyAction::RespondApproval {
                approval_id: 7,
                answer,
            } => Some(answer),
            _ => None,
        }
    };
    use agent::ApprovalAnswer::{AllowForSession, AllowOnce, Deny};
    assert_eq!(answer(&[KeyCode::Char('y')]), Some(AllowOnce));
    assert_eq!(answer(&[KeyCode::Char('a')]), Some(AllowForSession));
    assert_eq!(answer(&[KeyCode::Char('n')]), Some(Deny));
    assert_eq!(
        answer(&[KeyCode::Char('A')]),
        Some(AllowForSession),
        "any case"
    );
    assert_eq!(
        answer(&[KeyCode::Enter]),
        Some(AllowOnce),
        "focus starts first"
    );
    assert_eq!(
        answer(&[KeyCode::Down, KeyCode::Enter]),
        Some(AllowForSession)
    );
    assert_eq!(
        answer(&[KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Enter]),
        Some(Deny),
        "stops at the last"
    );
    assert_eq!(
        answer(&[KeyCode::Up, KeyCode::Down, KeyCode::Up, KeyCode::Enter]),
        Some(AllowOnce),
        "stops at the first"
    );
    assert_eq!(answer(&[KeyCode::Char('x')]), None, "no other letter");

    // No rule can cover a compound command: no `a`, and `n` is second.
    let mut app = test_app();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        7,
        "bash",
        serde_json::json!({"command": "cargo test && cargo build"}),
    ));
    assert!(matches!(
        press(&mut app, KeyCode::Char('a')),
        KeyAction::None
    ));
    assert!(app.turn.approval_prompt.is_some(), "still asking");
    press(&mut app, KeyCode::Down);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::RespondApproval { answer: Deny, .. }
    ));
}

/// A confirmation: `enter` confirms, `esc` keeps; nothing else answers.
#[test]
fn a_confirmation_is_answered_by_enter_or_esc() {
    let mut app = test_app();
    confirm(&mut app);
    assert!(matches!(
        press(&mut app, KeyCode::Char('y')),
        KeyAction::None
    ));
    assert!(app.confirmation.is_some());
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Confirm(Confirmed::DeleteSession(id)) if id == "3fa2c1"
    ));
    assert!(app.confirmation.is_none());

    let mut app = test_app();
    confirm(&mut app);
    app.start_stream();
    assert_eq!(escape_step(&app), Escape::Keep, "keep before stop");
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(app.confirmation.is_none());
    assert_eq!(escape_step(&app), Escape::Stop);
}

/// A trust is answered by `y` or `esc`. The `enter` that opens the question
/// answers nothing, pressed again or held, and neither does a held `y`.
#[test]
fn a_trust_is_answered_by_y_and_never_by_enter_or_a_held_key() {
    use crate::panels::plugins::testing::fixtures;
    use lulu_sdk::capabilities::plugins::ops::{self, Place, PluginFormNext};

    let workspace = tempfile::tempdir().unwrap();
    let cfg = fixtures::three_plugins(workspace.path());
    let dirs = [workspace.path().to_path_buf()];
    let place = Place {
        config: &cfg,
        home: agent::StorageDirs::lulu_home(),
        profile: agent::config::Profile::Off,
        workspace_dirs: &dirs,
        skill_names: None,
    };
    let PluginFormNext::AskTrust(ask) = ops::run(ops::parse("trust shell-guard"), &place) else {
        panic!("an untrusted project plugin is asked about");
    };
    let mut app = test_app();
    crate::slash::plugins_command::ask_to_trust(&mut app, ask);
    assert_eq!(row(&app), "y trust  ·  esc keep asking");

    let held = |code| KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Repeat);
    for key in [
        KeyEvent::from(KeyCode::Enter),
        held(KeyCode::Enter),
        held(KeyCode::Char('y')),
    ] {
        assert!(matches!(press_key(&mut app, key), KeyAction::None));
        assert!(app.confirmation.is_some(), "{key:?}");
    }
    assert!(matches!(
        press(&mut app, KeyCode::Char('y')),
        KeyAction::Confirm(Confirmed::TrustPlugin(_))
    ));
    assert!(app.confirmation.is_none());
}

/// The approval's hint row and the live line's stop hint come from the
/// keymap of the moment: `esc` is shown doing what the ladder will do.
#[test]
fn the_question_row_and_the_live_line_follow_the_ladder() {
    let mut app = test_app();
    ask(&mut app);
    assert_eq!(row(&app), "↑↓ move  ·  enter choose  ·  esc deny");
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert_eq!(
        row(&app),
        "↑↓ move  ·  enter choose  ·  esc close",
        "esc closes the sheet before it answers"
    );

    let mut app = test_app();
    confirm(&mut app);
    assert_eq!(row(&app), "enter delete  ·  esc keep");
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert_eq!(row(&app), "enter delete  ·  esc close");

    let mut app = test_app();
    app.start_stream();
    let stop = keymap(&app).binding(Action::Stop);
    assert_eq!(stop.map(Binding::label), Some("esc".to_string()));
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert_eq!(keymap(&app).binding(Action::Stop), None);
}

/// The aside card closes before the turn stops: `esc` then
/// dismisses it, the turn goes on, and the live line stops offering `esc
/// stop` while `esc` would not stop it. The next `esc` stops the turn.
#[test]
fn esc_closes_the_aside_before_it_stops_the_turn() {
    let mut app = test_app();
    app.start_stream();
    app.open_aside("what is a hook?");

    assert_eq!(escape_step(&app), Escape::Aside);
    assert_eq!(keymap(&app).binding(Action::Stop), None);
    assert_eq!(
        keymap(&app).binding(Action::Dismiss).map(Binding::label),
        Some("esc".to_string())
    );
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(!app.aside.is_open());
    assert!(app.turn.is_streaming, "the turn goes on");

    assert_eq!(escape_step(&app), Escape::Stop);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
}

/// In an idle session `esc` closes the card first; only the next press
/// starts clearing the input.
#[test]
fn esc_closes_an_aside_when_no_turn_runs() {
    let mut app = test_app();
    app.composer.input_buf = "draft".to_string();
    app.open_aside("what is a hook?");

    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));

    assert!(!app.aside.is_open());
    assert_eq!(app.composer.input_buf, "draft");
    assert!(app.composer.esc_armed_at.is_none(), "closing never arms");
    assert_eq!(escape_step(&app), Escape::Clear);
}

/// A question holds the keyboard, so it answers `esc` before the card does.
#[test]
fn a_question_answers_esc_before_the_aside() {
    let mut app = test_app();
    ask(&mut app);
    app.open_aside("what is a hook?");

    assert_eq!(escape_step(&app), Escape::Deny);
    assert!(matches!(
        press(&mut app, KeyCode::Esc),
        KeyAction::RespondApproval {
            answer: agent::ApprovalAnswer::Deny,
            ..
        }
    ));
    assert!(app.aside.is_open(), "the card stays");
    assert_eq!(escape_step(&app), Escape::Aside);
}

/// `enter` on an empty input keeps an answered aside: the card becomes a
/// notice and the answer in the transcript view, and closes. With text
/// typed, `enter` still sends the text; a card still waiting binds nothing.
#[test]
fn enter_keeps_an_answered_aside_only_on_an_empty_input() {
    let mut app = test_app();
    let id = app.open_aside("why?");
    assert_eq!(keymap(&app).binding(Action::KeepAnswer), None, "waiting");
    app.settle_aside(id, Ok("Because.".to_string()));
    assert_eq!(
        keymap(&app).binding(Action::KeepAnswer).map(Binding::label),
        Some("enter".to_string())
    );

    app.composer.input_buf = "draft".to_string();
    assert_eq!(keymap(&app).binding(Action::KeepAnswer), None);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(text) if text == "draft"
    ));
    assert!(app.aside.is_open(), "the card stays while text is sent");

    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert!(!app.aside.is_open(), "kept, and closed");
    assert!(app
        .conversation
        .transcript
        .pending_blocks
        .iter()
        .any(|block| matches!(block, crate::turn::TurnBlock::Text { text } if text == "Because.")));
}

/// An answered aside takes `enter` before a problem state does: the
/// answer on screen is kept, and the hint row says so, not `enter resume`.
#[test]
fn keeping_an_answer_comes_before_resuming_a_stopped_turn() {
    let mut app = test_app();
    app.turn.redo = Some(crate::keymap::Redo::Resume);
    assert_eq!(
        keymap(&app).binding(Action::Resume).map(Binding::label),
        Some("enter".to_string())
    );
    let id = app.open_aside("why?");
    app.settle_aside(id, Ok("Because.".to_string()));

    assert_eq!(keymap(&app).binding(Action::Resume), None);
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert!(!app.aside.is_open());
    assert_eq!(
        keymap(&app).binding(Action::Resume).map(Binding::label),
        Some("enter".to_string()),
        "resume is back once the card is gone"
    );
}

/// `ctrl+c` in the `@` file picker clears the input like anywhere else it
/// has text, which closes the picker; a running turn goes on.
#[test]
fn ctrl_c_in_the_file_picker_clears_the_input() {
    for running in [false, true] {
        let mut app = test_app();
        index_files(&mut app);
        if running {
            app.start_stream();
        }
        type_text(&mut app, "look at @");
        assert_eq!(keymap(&app).context(), Context::FilePicker);
        assert!(matches!(press_key(&mut app, ctrl('c')), KeyAction::None));
        assert_eq!(app.composer.input_buf, "", "running: {running}");
        assert_eq!(keymap(&app).context(), Context::Input);
        assert_eq!(app.turn.is_streaming, running);
    }
}

/// A double press is two presses in a row: a paste, or a turn starting,
/// between them disarms the first; so does an `esc` that does something
/// else on the ladder.
#[test]
fn a_paste_or_a_turn_between_two_presses_disarms_them() {
    let mut app = test_app();
    type_text(&mut app, "draft");
    press(&mut app, KeyCode::Esc);
    assert!(app.composer.esc_armed_at.is_some());
    app.insert_str(" and more");
    assert!(app.composer.esc_armed_at.is_none());
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.composer.input_buf, "draft and more", "armed again only");

    app.start_stream();
    assert!(app.composer.esc_armed_at.is_none());
    // Stopping the turn is the ladder's step; it arms nothing.
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
    assert!(app.composer.esc_armed_at.is_none());

    let mut app = test_app();
    press_key(&mut app, ctrl('c'));
    assert!(app.turn.ctrl_c_armed_at.is_some());
    app.insert_str("pasted");
    assert!(app.turn.ctrl_c_armed_at.is_none());
    press_key(&mut app, ctrl('c'));
    assert!(
        !matches!(press_key(&mut app, ctrl('c')), KeyAction::Quit),
        "the clear does not count toward quitting"
    );
}
