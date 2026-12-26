//! The golden screens: every screen of the
//! design drawn whole, at its size, in dark and light, and compared row for
//! row with its golden text in `screens/<name>.txt`.
//!
//! A screen is what the terminal shows: the rows printed into scrollback with
//! the live area under them (or, for the detail view, the alternate screen).
//! Each is checked in dark and light, 24-bit and 256-colour, and `NO_COLOR`:
//! the text is the golden's every time (under `NO_COLOR` a solid cell's `█`
//! reads as the blank it is with colour), the colours are the theme's
//! tokens, and dark and light give every cell the same role, so a theme
//! changes the colours and nothing else.
//!
//! When a change to what the TUI draws is intended, rewrite the goldens with
//!
//! ```text
//! cargo test -p lulu --all-features -- --ignored bless_the_golden_screens
//! ```
//!
//! and read the diff before committing it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Size};
use ratatui::style::Modifier;
use ratatui::text::Line;

use super::form_sheet_tests::{integrations, model_cfg, model_sheet};
use super::transcript_tests::{diffs_blocks, message, read, states_blocks, step};
use super::*;
use crate::app::App;
use crate::panels::sheet::SheetOwner;
use crate::turn::{ToolStatus, TurnBlock};
use marks::Paint;
use scenes::{
    after_a_turn, approval, aside, done, form, limits_facts, providers_cfg, shell, states,
    the_last_answer, typed, working,
};

mod checks;
mod marks;
mod scenes;
mod sheet_scenes;

/// The mockups' terminal: 1040 × 700 px of 14 px monospace.
const FULL: Size = Size::new(120, 32);
/// The narrow mockup's.
const NARROW: Size = Size::new(80, 24);
/// The sheet mockups' (model, settings, form) in a terminal's rhythm: each
/// half-row gap of a mockup is a whole row here, so their screens
/// are 8 rows taller for a sheet's 60% to hold what the mockup shows.
const TALL: Size = Size::new(120, 40);
/// The states mockup: the problem states and notices, which want two rows
/// more than the mockups of one screen: a call lulu held back is one of them.
const STATES: Size = Size::new(120, 34);

/// A screen of the design, named as its mockup was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Welcome,
    /// The same in a defined project's primary: its name leads the
    /// workspace row.
    WelcomeProject,
    Working,
    Done,
    Diffs,
    Approval,
    Aside,
    /// A `!cmd` run that ended during a turn, asking to be saved.
    Shell,
    /// Typed text in its colours: your message with a path and two
    /// chips, an aside asked with a chip, a `!cmd` in the input.
    Typed,
    Palette,
    Model,
    /// The same tab with keys lulu holds and will not use (a project config
    /// moved the address they were given for).
    ModelNoKey,
    Providers,
    /// `/plugins`: three plugins in three states, each with its hooks.
    Plugins,
    /// `/plugins trust`: what would be pinned, listed, then the question.
    TrustQuestion,
    /// `/skills`: the Folders group, a convention's folder on and others off,
    /// two folders the user added, a plugin's and lulu's own.
    Skills,
    /// A new provider's form, its API key being typed.
    ProviderNew,
    /// An existing provider's form.
    ProviderEdit,
    /// The same while its API key is being written to the OS keyring.
    ProviderSaving,
    /// The same while `Test connection` waits for the server.
    ProviderTesting,
    /// The same after a test the server answered.
    ProviderReachable,
    /// The same after a test that failed.
    ProviderUnreachable,
    /// The engine picker over a provider.
    ProviderEngine,
    /// A provider's form with an engine named and no base URL.
    ProviderEngineUnset,
    Settings,
    /// The Security tab: the sandbox (off, so the words are the same on every
    /// kernel), the permission mode, the guards, the protected places, the keys.
    Security,
    /// The same tab, on the full-size terminal's shorter list, with the
    /// cursor on the Keys' second choice (`Environment` saved, the OS keyring
    /// still in force): the list has scrolled past everything before the
    /// Keys group to it.
    SecurityKeys,
    /// The Effort tab on an engine with a thinking switch: `off` chosen,
    /// the effort level kept below it.
    Effort,
    /// The Effort tab where lulu cannot tell which levels the model takes (a
    /// llama.cpp provider with none declared): the locked row says how to get one.
    EffortUnknown,
    Form,
    Files,
    Detail,
    States,
    Narrow,
    /// `/model` › Engine and limits: an engine detected, with its own window.
    LimitsDetected,
    /// The same with a window below the training maximum the engine names.
    LimitsBelowTraining,
    /// The same with an engine named in config and a configured window.
    LimitsConfigured,
    /// The same before anything is known.
    LimitsUnknown,
}

impl Screen {
    const ALL: [Screen; 38] = [
        Screen::Welcome,
        Screen::WelcomeProject,
        Screen::Working,
        Screen::Done,
        Screen::Diffs,
        Screen::Approval,
        Screen::Aside,
        Screen::Shell,
        Screen::Typed,
        Screen::Palette,
        Screen::Model,
        Screen::ModelNoKey,
        Screen::Providers,
        Screen::Plugins,
        Screen::TrustQuestion,
        Screen::Skills,
        Screen::ProviderNew,
        Screen::ProviderEdit,
        Screen::ProviderSaving,
        Screen::ProviderTesting,
        Screen::ProviderReachable,
        Screen::ProviderUnreachable,
        Screen::ProviderEngine,
        Screen::ProviderEngineUnset,
        Screen::Settings,
        Screen::Security,
        Screen::SecurityKeys,
        Screen::Effort,
        Screen::EffortUnknown,
        Screen::Form,
        Screen::Files,
        Screen::Detail,
        Screen::States,
        Screen::Narrow,
        Screen::LimitsDetected,
        Screen::LimitsBelowTraining,
        Screen::LimitsConfigured,
        Screen::LimitsUnknown,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            Screen::Welcome => "welcome",
            Screen::WelcomeProject => "welcome-project",
            Screen::Working => "working",
            Screen::Done => "done",
            Screen::Diffs => "diffs",
            Screen::Approval => "approval",
            Screen::Aside => "aside",
            Screen::Shell => "shell",
            Screen::Typed => "typed",
            Screen::Palette => "palette",
            Screen::Model => "model",
            Screen::ModelNoKey => "model-no-key",
            Screen::Providers => "providers",
            Screen::Plugins => "plugins",
            Screen::TrustQuestion => "trust-question",
            Screen::Skills => "skills",
            Screen::ProviderNew => "provider-new",
            Screen::ProviderEdit => "provider-edit",
            Screen::ProviderSaving => "provider-saving",
            Screen::ProviderTesting => "provider-testing",
            Screen::ProviderReachable => "provider-reachable",
            Screen::ProviderUnreachable => "provider-unreachable",
            Screen::ProviderEngine => "provider-engine",
            Screen::Settings => "settings",
            Screen::Security => "security",
            Screen::SecurityKeys => "security-keys",
            Screen::Effort => "effort",
            Screen::EffortUnknown => "effort-unknown",
            Screen::Form => "form",
            Screen::Files => "files",
            Screen::Detail => "detail",
            Screen::States => "states",
            Screen::Narrow => "narrow",
            Screen::ProviderEngineUnset => "provider-engine-unset",
            Screen::LimitsDetected => "limits-detected",
            Screen::LimitsBelowTraining => "limits-below-training",
            Screen::LimitsConfigured => "limits-configured",
            Screen::LimitsUnknown => "limits-unknown",
        }
    }

    const fn size(self) -> Size {
        match self {
            Screen::Narrow => NARROW,
            Screen::States => STATES,
            Screen::Model
            | Screen::ModelNoKey
            | Screen::Providers
            | Screen::Plugins
            | Screen::Skills
            | Screen::ProviderNew
            | Screen::ProviderEdit
            | Screen::ProviderSaving
            | Screen::ProviderTesting
            | Screen::ProviderReachable
            | Screen::ProviderUnreachable
            | Screen::ProviderEngine
            | Screen::ProviderEngineUnset
            | Screen::Settings
            | Screen::Security
            | Screen::Effort
            | Screen::EffortUnknown
            | Screen::Form
            | Screen::LimitsDetected
            | Screen::LimitsBelowTraining
            | Screen::LimitsConfigured
            | Screen::LimitsUnknown => TALL,
            _ => FULL,
        }
    }

    /// Whether a list (a sheet, the palette, the file picker) is open
    /// inside the input box, in the status line's place.
    const fn lists(self) -> bool {
        matches!(
            self,
            Screen::Palette
                | Screen::Model
                | Screen::ModelNoKey
                | Screen::Providers
                | Screen::Plugins
                | Screen::Skills
                | Screen::ProviderNew
                | Screen::ProviderEdit
                | Screen::ProviderSaving
                | Screen::ProviderTesting
                | Screen::ProviderReachable
                | Screen::ProviderUnreachable
                | Screen::ProviderEngine
                | Screen::ProviderEngineUnset
                | Screen::Settings
                | Screen::Security
                | Screen::SecurityKeys
                | Screen::Effort
                | Screen::EffortUnknown
                | Screen::Form
                | Screen::Files
                | Screen::LimitsDetected
                | Screen::LimitsBelowTraining
                | Screen::LimitsConfigured
                | Screen::LimitsUnknown
        )
    }

    /// The golden text's file.
    fn golden(self) -> PathBuf {
        // Without an OS sandbox the Security screens and the trust question
        // say so: their words are another file's, blessed by a
        // `--cfg lulu_no_sandbox` build.
        let platform = if !agent::capabilities_core::sandbox::PLATFORM_HAS_SANDBOX
            && matches!(
                self,
                Self::Security | Self::SecurityKeys | Self::TrustQuestion
            ) {
            "-no-sandbox"
        } else {
            ""
        };
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/panels/render_tests/screens")
            .join(format!("{}{platform}.txt", self.as_str()))
    }

    /// The screen as the terminal shows it, and where it leaves the cursor.
    fn draw(self) -> (Buffer, Option<Position>) {
        let size = self.size();
        match self {
            Screen::Welcome => sheet_scenes::welcome(size),
            Screen::WelcomeProject => sheet_scenes::welcome_project(size),
            Screen::Working => terminal(&mut working(FULL), Vec::new(), size),
            Screen::Done => terminal(&mut done(), Vec::new(), size),
            Screen::Diffs => sheet_scenes::diffs(size),
            Screen::Approval => terminal(&mut approval(), Vec::new(), size),
            Screen::Aside => terminal(&mut aside(), Vec::new(), size),
            Screen::Shell => terminal(&mut shell(), Vec::new(), size),
            Screen::Typed => terminal(&mut typed(), Vec::new(), size),
            Screen::Palette => sheet_scenes::palette(size),
            Screen::Model => sheet_scenes::model(size),
            Screen::ModelNoKey => sheet_scenes::model_no_key(size),
            Screen::Providers => sheet_scenes::providers(size),
            Screen::Plugins => sheet_scenes::plugins(size),
            Screen::TrustQuestion => sheet_scenes::trust_question(size),
            Screen::Skills => sheet_scenes::skills(size),
            Screen::ProviderNew => sheet_scenes::provider_new(size),
            Screen::ProviderEdit => sheet_scenes::provider_edit(size),
            Screen::ProviderSaving => sheet_scenes::provider_saving(size),
            Screen::ProviderTesting | Screen::ProviderReachable | Screen::ProviderUnreachable => {
                sheet_scenes::provider_test(self, size)
            }
            Screen::ProviderEngine => sheet_scenes::provider_engine(size),
            Screen::Settings => sheet_scenes::settings(size),
            Screen::Security | Screen::SecurityKeys => sheet_scenes::security(self, size),
            Screen::Effort => sheet_scenes::effort(size),
            Screen::EffortUnknown => sheet_scenes::effort_unknown(size),
            Screen::Form => terminal(&mut form(), Vec::new(), size),
            Screen::Files => sheet_scenes::files(size),
            Screen::Detail => sheet_scenes::detail(size),
            Screen::States => terminal(&mut states(), Vec::new(), size),
            Screen::Narrow => terminal(&mut working(NARROW), Vec::new(), size),
            Screen::ProviderEngineUnset => sheet_scenes::provider_engine_unset(size),
            Screen::LimitsDetected
            | Screen::LimitsBelowTraining
            | Screen::LimitsConfigured
            | Screen::LimitsUnknown => sheet_scenes::limits(self, size),
        }
    }
}

/// A session on the mockups' model with `percent` of its context used.
fn on_model(percent: usize) -> App {
    new_session(percent)
}

/// A new session on the mockups' model with `percent` of its context used:
/// nothing typed or sent yet.
fn new_session(percent: usize) -> App {
    let mut app = status_app();
    app.turn.context_used_tokens = percent * 1_000;
    app
}

/// Focus row `id` of the open sheet.
fn focus(app: &mut App, id: &str) {
    if let Some(sheet) = app.panel.sheet_mut() {
        sheet.set_focus(id);
    }
}

/// Type `text` as the run loop would.
fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        press(app, KeyCode::Char(ch));
    }
}

/// Press `code` as the run loop would.
fn press(app: &mut App, code: KeyCode) {
    crate::events::key_events::press_key(app, KeyEvent::from(code));
}

/// `app` on a terminal of `size`: `history` and then the app's pending
/// blocks printed into scrollback, the live area sized as the run loop sizes
/// it and drawn under them (see [`compose`]). The clocks the live area reads
/// are set just before it is drawn: the run 4s in, the turn 14s.
fn terminal(app: &mut App, history: Vec<Line<'static>>, size: Size) -> (Buffer, Option<Position>) {
    let mut lines = history;
    lines.extend(crate::scrollback::pending_lines(
        app,
        usize::from(size.width),
    ));
    let printed = crate::scrollback::wrap_rows(lines, size.width);
    let rows = crate::events::viewport::viewport_height(app, size);
    let now = Instant::now();
    app.app_start = now;
    if app.turn.is_streaming {
        app.turn.stream_start = now.checked_sub(Duration::from_millis(14_400));
    }
    if app.conversation.transcript.active_block.is_some() {
        app.start_active_tool_at(now.checked_sub(Duration::from_millis(4_400)));
    }
    let mut live = Buffer::empty(Rect::new(0, 0, size.width, rows));
    let cursor = {
        let mut frame = Frame::for_test(&mut live);
        crate::tui::tests::draw(app, &mut frame);
        frame.cursor_position()
    };
    compose(&printed, &live, cursor, size)
}

/// Every row of `buffer`, blanks kept, trailing spaces dropped; a spinner
/// shows its first frame (its phase follows the wall clock).
fn text(buffer: &Buffer) -> String {
    let rows: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            let row = row_at(buffer, y);
            crate::glyph::SPINNER.iter().fold(row, |row, frame| {
                row.replace(frame, crate::glyph::SPINNER[0])
            })
        })
        .collect();
    rows.join("\n") + "\n"
}
