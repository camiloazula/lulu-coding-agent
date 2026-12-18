//! The golden screens (design spec §11): every screen of the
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

/// The mockups' terminal: 1040 × 700 px of 14 px monospace.
const FULL: Size = Size::new(120, 32);
/// The narrow mockup's.
const NARROW: Size = Size::new(80, 24);
/// The sheet mockups' (model, settings, form) in a terminal's rhythm: each
/// half-row gap of a mockup is a whole row here (§9.12), so their screens
/// are 8 rows taller for a sheet's 60% to hold what the mockup shows.
const TALL: Size = Size::new(120, 40);
/// The states mockup: the problem states and notices, which want two rows
/// more than the mockups of one screen: a call lulu held back is one of them.
const STATES: Size = Size::new(120, 34);

/// A screen of the design, named as its mockup was (design spec §11).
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
    /// A `!cmd` run that ended during a turn, asking to be saved (§9.18).
    Shell,
    /// Typed text in its colours (§9.1): your message with a path and two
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
    const ALL: [Screen; 37] = [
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
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/panels/render_tests/screens")
            .join(format!("{}.txt", self.as_str()))
    }

    /// The screen as the terminal shows it, and where it leaves the cursor.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn draw(self) -> (Buffer, Option<Position>) {
        let size = self.size();
        match self {
            Screen::Welcome => {
                let mut app = new_session(0);
                let welcome = crate::runtime::welcome::Welcome::sample();
                terminal(&mut app, welcome.lines(usize::from(size.width)), size)
            }
            Screen::WelcomeProject => {
                let mut app = new_session(0);
                let welcome = crate::runtime::welcome::Welcome {
                    project: Some("lulu".to_string()),
                    ..crate::runtime::welcome::Welcome::sample()
                };
                terminal(&mut app, welcome.lines(usize::from(size.width)), size)
            }
            Screen::Working => terminal(&mut working(FULL), Vec::new(), size),
            Screen::Done => terminal(&mut done(), Vec::new(), size),
            Screen::Diffs => {
                let mut app = on_model(28);
                app.conversation.transcript.pending_blocks = diffs_blocks();
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Approval => terminal(&mut approval(), Vec::new(), size),
            Screen::Aside => terminal(&mut aside(), Vec::new(), size),
            Screen::Shell => terminal(&mut shell(), Vec::new(), size),
            Screen::Typed => terminal(&mut typed(), Vec::new(), size),
            Screen::Palette => {
                let mut app = after_a_turn(model_cfg());
                set_input(&mut app, "/mo");
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Model => {
                let mut app = after_a_turn(model_cfg());
                app.panel = crate::panels::ActivePanel::settings(model_sheet());
                // The mockup's focus: the model after the one in use.
                press(&mut app, KeyCode::Down);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::ModelNoKey => {
                // A project config moved both providers' addresses: the keys held
                // for them are not used. `anthropic` is the protocol's own cloud, so
                // its list is not asked for and says why; `openai` is a local
                // address and is asked like any keyless server.
                let mut cfg = model_cfg();
                for (provider, changed) in [
                    (agent::ProviderName::anthropic(), "protocol"),
                    (agent::ProviderName::openai(), "base_url"),
                ] {
                    cfg.set_resolved_key(
                        &provider,
                        Some(agent::credentials::SecretString::from(
                            "sk-fake-for-a-golden",
                        )),
                    );
                    cfg.providers.entry(provider).or_default().key_withheld =
                        Some(agent::config::schema::WithheldKey {
                            file: PathBuf::from("/work/repo/.lulu/config.yaml"),
                            changed: vec![changed],
                            had_key: true,
                        });
                }
                let mut app = after_a_turn(cfg.clone());
                app.panel = crate::panels::ActivePanel::settings(
                    crate::panels::model::ModelSheet::with_unasked_lists(
                        &cfg,
                        &[(
                            agent::ProviderName::openai(),
                            vec![
                                "nemotron-3.5-lightning".to_string(),
                                "qwen2.5-coder:14b".to_string(),
                                "gemma3:12b".to_string(),
                            ],
                        )],
                    ),
                );
                press(&mut app, KeyCode::Down);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Providers => {
                let cfg = providers_cfg();
                let mut app = after_a_turn(cfg.clone());
                let mut page = crate::panels::ProvidersSheet::new(&cfg);
                SheetOwner::sheet_mut(&mut page).set_focus("provider:Work OpenAI");
                app.panel = crate::panels::ActivePanel::settings(page);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Plugins => {
                // Three project plugins: trusted and on, asking, and trusted
                // and off. Their folders read from the workspace, so the
                // screen does not hold a temporary path.
                let workspace = tempfile::tempdir().unwrap();
                let cfg =
                    crate::panels::plugins::testing::fixtures::three_plugins(workspace.path());
                let mut app = after_a_turn(cfg.clone());
                let dirs: std::sync::Arc<[PathBuf]> =
                    std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
                let mut page =
                    crate::panels::PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs);
                SheetOwner::sheet_mut(&mut page).set_focus("project:shell-guard");
                app.panel = crate::panels::ActivePanel::Plugins(page);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Skills => {
                let mut app = after_a_turn(crate::app::manual_test_config());
                let mut page = crate::panels::skills::testing::listing();
                SheetOwner::sheet_mut(&mut page).set_focus("folder:~/shared-skills");
                app.panel = crate::panels::ActivePanel::Skills(page);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::ProviderNew => {
                let mut app = after_a_turn(crate::app::manual_test_config());
                app.panel = crate::panels::ActivePanel::settings(
                    crate::panels::ProvidersSheet::new(&Config::default()),
                );
                // `Add provider`, then the fields of the mockup, the key last.
                press(&mut app, KeyCode::Enter);
                for (row, text) in [
                    ("name", "Groq"),
                    ("base-url", "https://api.groq.com/openai/v1"),
                ] {
                    focus(&mut app, row);
                    press(&mut app, KeyCode::Enter);
                    type_text(&mut app, text);
                    press(&mut app, KeyCode::Enter);
                }
                focus(&mut app, "api-key");
                press(&mut app, KeyCode::Enter);
                type_text(&mut app, "sk-groq-0123456789abcdefghij");
                terminal(&mut app, Vec::new(), size)
            }
            Screen::ProviderEdit => {
                let cfg = providers_cfg();
                let mut app = after_a_turn(cfg.clone());
                let mut page = crate::panels::ProvidersSheet::new(&cfg);
                SheetOwner::sheet_mut(&mut page).set_focus("provider:Work OpenAI");
                app.panel = crate::panels::ActivePanel::settings(page);
                press(&mut app, KeyCode::Enter);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::ProviderSaving => {
                let cfg = providers_cfg();
                let mut app = after_a_turn(cfg.clone());
                let mut page = crate::panels::ProvidersSheet::new(&cfg);
                SheetOwner::sheet_mut(&mut page).set_focus("provider:Local Ollama");
                app.panel = crate::panels::ActivePanel::settings(page);
                press(&mut app, KeyCode::Enter);
                // Type a key and save it: the keyring has not answered yet.
                focus(&mut app, "api-key");
                press(&mut app, KeyCode::Enter);
                type_text(&mut app, "sk-local-0123456789abcdefghij");
                press(&mut app, KeyCode::Enter);
                focus(&mut app, "api-key");
                terminal(&mut app, Vec::new(), size)
            }
            Screen::ProviderTesting | Screen::ProviderReachable | Screen::ProviderUnreachable => {
                let cfg = providers_cfg();
                let answer = match self {
                    Screen::ProviderTesting => None,
                    Screen::ProviderReachable => Some(("reachable · 12 models", true)),
                    _ => Some(("401: the key was refused", false)),
                };
                let form = crate::panels::providers::ProviderForm::edit(
                    agent::ProviderName::new("Work OpenAI").expect("a provider name"),
                    &cfg,
                )
                .with_test_standing_at(answer);
                let mut page = crate::panels::ProvidersSheet::new(&cfg).with_form(form);
                let mut app = after_a_turn(cfg);
                // Open the form as the person left it: on the row they pressed.
                SheetOwner::sheet_mut(&mut page).set_focus("test-connection");
                app.panel = crate::panels::ActivePanel::settings(page);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::ProviderEngine => {
                let cfg = providers_cfg();
                let mut app = after_a_turn(cfg.clone());
                let mut page = crate::panels::ProvidersSheet::new(&cfg);
                SheetOwner::sheet_mut(&mut page).set_focus("provider:Groq");
                app.panel = crate::panels::ActivePanel::settings(page);
                press(&mut app, KeyCode::Enter);
                focus(&mut app, "engine");
                press(&mut app, KeyCode::Enter);
                focus(&mut app, "engine:ollama");
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Settings => {
                let mut app = after_a_turn(crate::app::manual_test_config());
                let registry = std::sync::Arc::new(crate::registration::capability_registry(
                    capability_memory::register(),
                    capability_mcp::register(),
                ));
                let mut page = CapabilitiesSheet::new(&Config::default(), registry);
                page.sheet_mut().set_focus("cap:web-fetch-direct");
                app.panel = crate::panels::ActivePanel::settings(page);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Security | Screen::SecurityKeys => {
                // The sandbox is off in the fixture, so its words do not name
                // the kernel's mechanism (Seatbelt, Landlock): the screen is
                // the same on every machine.
                let mut cfg = crate::app::manual_test_config();
                cfg.set_capability_config_value(
                    agent::capabilities_core::sandbox::CAPABILITY,
                    agent::capabilities_core::sandbox::SANDBOX,
                    serde_json::Value::Bool(false),
                );
                let mut app = after_a_turn(cfg.clone());
                let registry = std::sync::Arc::new(crate::registration::capability_registry(
                    capability_memory::register(),
                    capability_mcp::register(),
                ));
                if self == Screen::SecurityKeys {
                    // Saved for the next start; this run keeps the keyring.
                    cfg.set_keys_in_force(agent::config::KeysInForce::Keyring);
                    cfg.set_key_store(agent::config::KeyStore::Env);
                }
                let mut page = crate::panels::security::SecuritySheet::new(
                    &cfg,
                    registry,
                    std::sync::Arc::from([]),
                    capability_permission::Mode::Manual,
                );
                if self == Screen::SecurityKeys {
                    page.sheet_mut().set_focus("keys:env");
                }
                app.panel = crate::panels::ActivePanel::settings(page);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Effort => {
                // A llama.cpp provider, which has a thinking switch recorded and reads an effort level:
                // `off` chosen, the effort level `low` kept below it.
                let mut cfg = Config::default();
                cfg.providers.insert(
                    agent::ProviderName::openai(),
                    agent::ProviderConfig {
                        engine: Some(agent::model::EngineChoice::Named(
                            agent::model::Engine::LlamaCpp,
                        )),
                        effort_levels: Some(crate::app::test_effort_levels()),
                        ..Default::default()
                    },
                );
                let mut app = after_a_turn(cfg);
                app.settings
                    .session_thinking
                    .insert(agent::ProviderName::openai(), "off".to_string());
                crate::slash::info::open(&mut app, crate::panels::SettingsTab::Effort, None);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::EffortUnknown => {
                // The same provider with no levels declared: lulu cannot back an
                // effort, so the tab keeps the thinking switch and a locked row
                // takes the levels' place.
                let mut cfg = Config::default();
                cfg.providers.insert(
                    agent::ProviderName::openai(),
                    agent::ProviderConfig {
                        engine: Some(agent::model::EngineChoice::Named(
                            agent::model::Engine::LlamaCpp,
                        )),
                        ..Default::default()
                    },
                );
                let mut app = after_a_turn(cfg);
                crate::slash::info::open(&mut app, crate::panels::SettingsTab::Effort, None);
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Form => terminal(&mut form(), Vec::new(), size),
            Screen::Files => {
                let mut app = palette_tests::picker_app();
                app.conversation.transcript.pending_blocks = the_last_answer();
                app.turn.context_used_tokens = 47_000;
                terminal(&mut app, Vec::new(), size)
            }
            Screen::Detail => {
                let mut app = detail_tests::detail_app();
                let mut buffer = Buffer::empty(Rect::new(0, 0, size.width, size.height));
                let cursor = {
                    let mut frame = Frame::for_test(&mut buffer);
                    crate::tui::tests::draw_detail(&mut app, &mut frame);
                    frame.cursor_position()
                };
                (buffer, cursor)
            }
            Screen::States => terminal(&mut states(), Vec::new(), size),
            Screen::Narrow => terminal(&mut working(NARROW), Vec::new(), size),
            Screen::ProviderEngineUnset => {
                let mut cfg = providers_cfg();
                let section = cfg
                    .providers
                    .get_mut(&agent::ProviderName::new("Local Ollama").expect("a provider name"))
                    .expect("the provider is there");
                section.base_url = None;
                section.engine = Some(agent::model::EngineChoice::Named(
                    agent::model::Engine::Ollama,
                ));
                let mut app = after_a_turn(cfg.clone());
                let mut page = crate::panels::ProvidersSheet::new(&cfg);
                SheetOwner::sheet_mut(&mut page).set_focus("provider:Local Ollama");
                app.panel = crate::panels::ActivePanel::settings(page);
                press(&mut app, KeyCode::Enter);
                focus(&mut app, "engine");
                terminal(&mut app, Vec::new(), size)
            }
            Screen::LimitsDetected
            | Screen::LimitsBelowTraining
            | Screen::LimitsConfigured
            | Screen::LimitsUnknown => {
                let cfg = model_cfg();
                let mut app = after_a_turn(cfg.clone());
                let sheet = crate::panels::ModelSheet::showing_limits(&cfg, &limits_facts(self));
                app.panel = crate::panels::ActivePanel::settings(sheet);
                terminal(&mut app, Vec::new(), size)
            }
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
