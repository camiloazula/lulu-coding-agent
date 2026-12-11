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

/// Where a mark looks: a cell's foreground or its background.
#[derive(Clone, Copy, Debug)]
enum Paint {
    Fg(Token),
    Bg(Token),
    /// The foreground, bold.
    Bold(Token),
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

    /// The cells whose colours say what the mockup's classes say: the first
    /// cell showing each text, and the token it is painted in.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn marks(self) -> &'static [(&'static str, Paint)] {
        use Paint::{Bg, Bold, Fg};
        use Token::{
            Accent, AccentSoft, ChipImage, ChipPaste, DiffAdd, DiffAddWord, DiffDel, DiffDelWord,
            Err, Hint, Line as Rule, ModeBypass, ModeManual, Muted, Ok, Raised, SignAdd, SignDel,
            TagPath, Text, Warn,
        };
        match self {
            Screen::WelcomeProject => &[
                ("lulu", Bold(Accent)),
                ("lulu · ", Fg(Text)),
                ("~/Development", Fg(Muted)),
                ("main", Fg(Text)),
            ],
            Screen::Welcome => &[
                ("lulu", Bold(Accent)),
                ("0.1.0", Fg(Hint)),
                ("~/Development", Fg(Muted)),
                ("coding agent for local LLMs", Fg(Hint)),
                ("main", Fg(Text)),
                ("Rust", Fg(Hint)),
                ("CLAUDE.md", Fg(Hint)),
                ("❯", Fg(Accent)),
                ("Ask Lulu anything", Fg(Hint)),
                ("╭", Fg(Hint)),
                ("‖ Manual", Fg(ModeManual)),
                ("♙", Fg(Hint)),
                ("Agents", Fg(Muted)),
                ("? keys", Bold(Text)),
                ("○ 0%", Fg(Accent)),
                ("0%", Fg(Muted)),
            ],
            Screen::Working => &[
                ("▌", Fg(Accent)),
                ("✻", Fg(Hint)),
                ("✓", Fg(Ok)),
                ("Read", Bold(Text)),
                ("clients/cli/src/slash/status.rs", Fg(Muted)),
                ("112 lines", Fg(Hint)),
                ("+5", Fg(Ok)),
                ("−1", Fg(Err)),
                ("fn run", Fg(Hint)),
                ("⊙ Run", Fg(Accent)),
                ("Running", Bold(Accent)),
                ("also mention", Fg(Text)),
                ("ctrl+o", Bold(Text)),
                ("◑", Fg(Accent)),
            ],
            Screen::Done => &[
                ("✓", Fg(Ok)),
                ("lulu status --json", Bg(AccentSoft)),
                ("•", Fg(Hint)),
                ("5.4s", Fg(Hint)),
                ("▌", Fg(Accent)),
                ("+2", Fg(Ok)),
                ("+    ", Bg(DiffAdd)),
                ("Ask Lulu anything", Fg(Hint)),
            ],
            Screen::Diffs => &[
                ("+2", Fg(Ok)),
                ("−1", Fg(Err)),
                ("⋯ fn client", Fg(Hint)),
                ("−      let", Bold(SignDel)),
                ("−    ", Bg(DiffDel)),
                ("30", Bg(DiffDelWord)),
                ("cfg.timeout_secs", Bg(DiffAddWord)),
                ("+    ", Bg(DiffAdd)),
                ("+      let", Bold(SignAdd)),
                ("Create", Bold(Text)),
                ("+24", Fg(Ok)),
                ("21 more lines", Fg(Hint)),
            ],
            Screen::Approval => &[
                ("╭", Fg(Warn)),
                ("Run a command?", Bold(Warn)),
                ("manual mode asks", Fg(Hint)),
                ("cargo test --workspace", Bold(Text)),
                ("in /work", Fg(Hint)),
                ("›", Fg(Accent)),
                ("Allow once", Bg(Raised)),
                ("Answer the question", Fg(Hint)),
            ],
            Screen::Shell => &[
                // The input keeps the keyboard: the card's border is `line`.
                ("╭", Fg(Rule)),
                ("Shell", Bold(Text)),
                ("goes with your next message", Fg(Hint)),
                ("✗", Fg(Err)),
                ("cargo test -p lulu status", Fg(Muted)),
                ("31 lines", Fg(Hint)),
                ("… 22 more lines", Fg(Hint)),
                ("test result: FAILED", Fg(Muted)),
                ("enter", Bold(Text)),
                ("skip", Fg(Hint)),
                ("Running", Bold(Accent)),
            ],
            Screen::Typed => &[
                // Your message keeps the input's colours; the aside's question
                // is muted with its chip coloured; the `!cmd` is red.
                ("fix the failing", Fg(Text)),
                ("@clients/cli/src/slash/status.rs", Fg(TagPath)),
                ("[Pasted text #1 · 212 lines]", Fg(ChipPaste)),
                ("[Image #2]", Fg(ChipImage)),
                ("the same bug?", Fg(Muted)),
                ("[Pasted text #3 · 40 lines]", Fg(ChipPaste)),
                ("!cargo", Bold(Err)),
                ("test -p lulu status", Fg(Err)),
            ],
            Screen::Aside => &[
                // The input keeps the keyboard: the card's border is `line`.
                ("╭", Fg(Rule)),
                ("Aside", Bold(Text)),
                ("not saved", Fg(Hint)),
                ("what does", Fg(Muted)),
                ("esc", Bold(Text)),
                ("Running", Bold(Accent)),
                ("❯", Fg(Accent)),
            ],
            Screen::Palette => &[
                // The palette is inside the input box, which keeps `hint`.
                ("╭", Fg(Hint)),
                ("/mo", Fg(Text)),
                ("Commands", Bold(Text)),
                ("›", Fg(Accent)),
                ("/mode", Bg(Raised)),
                ("esc", Bold(Text)),
            ],
            Screen::Model => &[
                // The sheet has the keyboard: the input's border is `line`.
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Model", Fg(Accent)),
                ("Permissions", Fg(Muted)),
                ("openai  ", Fg(Hint)),
                ("●", Fg(Accent)),
                ("○", Fg(Hint)),
                ("›", Fg(Accent)),
                ("in use", Fg(Muted)),
            ],
            Screen::ModelNoKey => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("Model", Fg(Accent)),
                ("anthropic", Fg(Hint)),
                // The reason a key is not used, in `err`; the fact on the detail
                // line is `hint`, like `no API key`.
                ("No API key used", Fg(Err)),
                ("in use", Fg(Muted)),
            ],
            Screen::Providers => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Providers", Fg(Accent)),
                ("Permissions", Fg(Muted)),
                ("no API key", Fg(Hint)),
                ("API key set", Fg(Text)),
                ("›", Fg(Accent)),
                ("Work OpenAI", Bg(Raised)),
            ],
            Screen::Plugins => &[
                ("╭", Fg(Hint)),
                ("Plugins", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("redact-paths", Fg(Text)),
            ],
            Screen::Skills => &[
                ("╭", Fg(Hint)),
                ("Skills", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Folders", Bold(Hint)),
            ],
            Screen::ProviderNew => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Providers", Fg(Hint)),
                ("Permissions", Fg(Muted)),
            ],
            Screen::ProviderEdit => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderSaving => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saving…", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderTesting => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("testing…", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderReachable => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("reachable · 12 models", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderUnreachable => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("401: the key was refused", Fg(Err)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderEngine => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("●", Fg(Accent)),
                ("○", Fg(Hint)),
            ],
            Screen::Settings => &[
                ("╭", Fg(Hint)),
                ("Capabilities", Bold(Accent)),
                ("Integrations", Fg(Muted)),
                ("›", Fg(Accent)),
                ("web fetch", Bg(Raised)),
                ("filter", Fg(Hint)),
            ],
            Screen::Security => &[
                ("╭", Fg(Hint)),
                ("Security", Bold(Accent)),
                ("Integrations", Fg(Muted)),
                ("Sandbox", Bold(Hint)),
                ("filter", Fg(Hint)),
            ],
            Screen::SecurityKeys => &[
                ("╭", Fg(Hint)),
                ("Security", Bold(Accent)),
                ("Environment", Bold(Text)),
                ("filter", Fg(Hint)),
            ],
            Screen::Effort => &[("╭", Fg(Hint)), ("Thinking", Fg(Hint))],
            Screen::EffortUnknown => &[("╭", Fg(Hint)), ("Thinking", Fg(Hint))],
            Screen::Form => &[
                ("╭", Fg(Hint)),
                ("MCP server github", Bold(Text)),
                ("45", Fg(Text)),
                ("seconds", Fg(Hint)),
                ("Delete this server", Fg(Err)),
                ("enter", Bold(Text)),
            ],
            Screen::Files => &[
                ("╭", Fg(Hint)),
                ("@clients/cli/src/tu", Fg(TagPath)),
                ("Files", Bold(Text)),
                ("folder", Fg(Hint)),
                ("›", Fg(Accent)),
                ("clients/cli/src/setup.rs", Fg(Muted)),
            ],
            Screen::Detail => &[
                ("✓", Fg(Ok)),
                ("step 3 of 7", Fg(Hint)),
                ("──", Fg(Hint)),
                ("30", Bg(DiffDelWord)),
                ("↑↓", Bold(Text)),
                ("‖ Manual", Fg(ModeManual)),
            ],
            Screen::States => &[
                ("↻", Fg(Hint)),
                ("Stopped before finishing", Bold(Warn)),
                ("The turn failed", Bold(Err)),
                ("→ Read", Fg(Muted)),
                ("lulu held this call", Fg(Hint)),
                ("held by lulu", Fg(Hint)),
                ("⊘ Stopped by you", Fg(Hint)),
                ("→ Saved as default", Fg(Muted)),
                ("Delete session 3fa2c1?", Bold(Warn)),
                ("» Bypass", Fg(ModeBypass)),
                ("Bypass   ", Fg(ModeBypass)),
            ],
            Screen::Narrow => &[
                ("▌", Fg(Accent)),
                ("…/slash/status.rs", Fg(Muted)),
                ("−    ", Bg(DiffDel)),
                ("⊙ Run", Fg(Accent)),
                ("Running", Bold(Accent)),
                ("‖ Manual", Fg(ModeManual)),
            ],
            Screen::ProviderEngineUnset => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
                ("Ollama ▸", Fg(Err)),
                ("No base URL", Fg(Hint)),
            ],
            Screen::LimitsDetected
            | Screen::LimitsBelowTraining
            | Screen::LimitsConfigured
            | Screen::LimitsUnknown => &[
                ("╭", Fg(Hint)),
                ("engine and limits", Bold(Text)),
                ("read-only", Fg(Hint)),
            ],
        }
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
                    crate::tui::detail::render(&mut app, &mut frame);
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

/// Three providers: a local server with no key, and two cloud ones with theirs
/// (held in memory, as the keyring would hand them over).
fn providers_cfg() -> Config {
    let mut cfg = Config {
        model: Some("Work OpenAI:gpt-5.5".parse().expect("a model reference")),
        ..Config::default()
    };
    for (name, base_url) in [
        ("Local Ollama", "http://localhost:11434/v1"),
        ("Groq", "https://api.groq.com/openai/v1"),
        ("Work OpenAI", "https://api.openai.com/v1"),
    ] {
        cfg.providers.insert(
            agent::ProviderName::new(name).expect("a provider name"),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some(base_url.to_string()),
                ..Default::default()
            },
        );
    }
    for name in ["Groq", "Work OpenAI"] {
        cfg.set_resolved_key(
            &agent::ProviderName::new(name).expect("a provider name"),
            Some("sk-test".to_string().into()),
        );
    }
    cfg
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
    crate::events::keys::handle_key(app, KeyEvent::from(code));
}

/// The answer and footer the sheet mockups show above the input.
fn the_last_answer() -> Vec<TurnBlock> {
    vec![
        TurnBlock::Text {
            text: "Added a line for `--json` to `lulu status --help`.".to_string(),
        },
        TurnBlock::Stats {
            in_tok: 2_000,
            out_tok: 64,
            elapsed_ms: 1_100,
            work: agent::turn::Tally::default(),
        },
    ]
}

/// An idle session on `cfg` after a turn, 47% of its context used.
fn after_a_turn(cfg: Config) -> App {
    // With no provider configured, the model's own provider declares the levels
    // lulu then backs (#356): the status line shows an effort
    // only for levels it can. A config that lists providers of its own
    // (the Providers screens) is left as it is, and the model's provider, which
    // it does not list, declares none.
    let mut cfg = cfg;
    if cfg.providers.is_empty() {
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .effort_levels = Some(crate::app::test_effort_levels());
    }
    // The screens show the mode that asks, unless a screen chose another.
    if capability_permission::PermissionConfigExt::permission_mode(&cfg).is_none() {
        capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    }
    let cfg = std::sync::Arc::new(with_openai_key(cfg));
    let mut app = App::new(
        Some("openai:nemotron-3.5-lightning".parse().unwrap()),
        std::sync::Arc::clone(&cfg),
        cfg,
        None,
        Vec::new(),
    );
    app.turn.context_window_tokens = 100_000;
    app.turn.context_used_tokens = 47_000;
    app.conversation.transcript.pending_blocks = the_last_answer();
    app
}

/// `status.rs` from line 38, before and after its `print_table` line became
/// `new`.
fn status_rs(new: &str) -> (String, String) {
    let mut before = (1..=37)
        .map(|at| format!("// line {at}\n"))
        .collect::<Vec<_>>()
        .concat();
    before.push_str(
        "pub fn run(args: &StatusArgs) -> anyhow::Result<()> {\n\
         \x20   let report = collect(args.all)?;\n\
         \x20   print_table(&report);\n\
         \x20   Ok(())\n\
         }\n",
    );
    let after = before.replace("    print_table(&report);\n", new);
    (before, after)
}

/// A finished edit of `path` from `before` to `after`, in `ms`.
fn edit(path: &str, (before, after): (String, String), ms: u64) -> TurnBlock {
    let result = serde_json::json!({
        "code": "ok",
        "data": { "path": path, "before": before, "after": after },
    });
    step(
        "edit",
        serde_json::json!({ "path": path }),
        Some(&result.to_string()),
        ms,
    )
}

/// The working mockup on a terminal of `size`: your message, the thought,
/// the steps (at the full size three more reads, folded, and the answer so
/// far), the edit, then the run going for 4s over the live line, 14s into
/// the turn, and at the full size your next message typed. The narrow
/// screen's edit is one line, so its 24 rows keep your message on screen.
fn working(size: Size) -> App {
    let status = "clients/cli/src/slash/status.rs";
    let new = if size == FULL {
        "    if args.json {\n\
         \x20       println!(\"{}\", serde_json::to_string_pretty(&report)?);\n\
         \x20   } else {\n\
         \x20       print_table(&report);\n\
         \x20   }\n"
    } else {
        "    print_report(&report, args.json)?;\n"
    };
    let mut app = on_model(42);
    app.start_stream();
    let search = r#"{"code":"ok","summary":"","data":{"count":4,"truncated":false}}"#;
    app.conversation.transcript.pending_blocks = vec![
        message(
            "Add a --json flag to the status command. Keep the table as the default \
             output, and cover it with a test.",
        ),
        TurnBlock::Thinking {
            text: "The table printer is called unconditionally.".to_string(),
            elapsed_ms: Some(3_000),
        },
        read(status, 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "print_table", "path": "clients/" }),
            Some(search),
            8,
        ),
    ];
    if size == FULL {
        app.conversation.transcript.pending_blocks.extend([
            read("clients/cli/src/slash/mod.rs", 40, 10),
            read("clients/cli/src/main.rs", 900, 11),
            read("clients/cli/src/app/mod.rs", 380, 10),
            TurnBlock::Text {
                text: "`run` always calls `print_table`, so I'll branch on a new `json` flag."
                    .to_string(),
            },
        ]);
    }
    app.conversation
        .transcript
        .pending_blocks
        .push(edit(status, status_rs(new), 40));
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of(
            "bash",
            &serde_json::json!({ "command": "cargo test -p lulu status" }),
        ),
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    app.turn.stream_out_tokens = 3_100;
    // A step runs: the live line says so, as the step's `ToolStart` set it.
    app.turn.phase = crate::app::Phase::Running;
    app.rest_the_light();
    if size == FULL {
        set_input(&mut app, "also mention it in --help");
    }
    app
}

/// The done mockup: the run, the answer with its list and footer, your
/// follow-up, its edit, the answer and footer; the input empty.
fn done() -> App {
    let mut app = on_model(47);
    app.start_stream();
    let main = |lines: &str| {
        let head = (1..=87)
            .map(|at| format!("// line {at}\n"))
            .collect::<Vec<_>>()
            .concat();
        format!("{head}{lines}    json: bool,\n")
    };
    app.conversation.transcript.pending_blocks = vec![
        step(
            "bash",
            serde_json::json!({ "command": "cargo test -p lulu status" }),
            Some(r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"ok"}}"#),
            6_200,
        ),
        TurnBlock::Text {
            text: "**Done.** `lulu status --json` prints the report as JSON; the table stays \
                   the default.\n\n\
                   - Added a `json` flag to `StatusArgs`\n\
                   - New test `status_json_prints_valid_json`, and the suite passes"
                .to_string(),
        },
        TurnBlock::Stats {
            in_tok: 1_800,
            out_tok: 312,
            elapsed_ms: 5_400,
            work: agent::turn::Tally {
                steps: 1,
                ..agent::turn::Tally::default()
            },
        },
        message("also mention it in --help"),
        edit(
            "clients/cli/src/main.rs",
            (
                main(""),
                main("    /// Print the report as JSON instead of a table.\n    #[arg(long)]\n"),
            ),
            18,
        ),
    ];
    app.conversation
        .transcript
        .pending_blocks
        .extend(the_last_answer());
    // Its footer says the edit it made, as the reducer counts it.
    if let Some(TurnBlock::Stats { work, .. }) =
        app.conversation.transcript.pending_blocks.last_mut()
    {
        *work = agent::turn::Tally {
            steps: 1,
            added: 2,
            removed: 0,
        };
    }
    app.finish_stream();
    app
}

/// The approval mockup: the turn so far, then the card asking to run the
/// tests.
fn approval() -> App {
    let mut app = question_tests::asking(question_tests::run_tests());
    // The run waits on the card: the live line says it runs.
    app.turn.phase = crate::app::Phase::Running;
    app.rest_the_light();
    app.turn.context_used_tokens = 31_000;
    app.conversation.transcript.pending_blocks = vec![
        message("Run the status tests and fix anything that fails."),
        read("clients/cli/src/slash/status.rs", 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "status", "path": "clients/cli/tests/" }),
            Some(r#"{"code":"ok","summary":"","data":{"count":2,"truncated":false}}"#),
            6,
        ),
        TurnBlock::Text {
            text: "The status tests live in `slash/tests.rs`. I'll run them first.".to_string(),
        },
    ];
    app
}

/// The shell card over the aside mockup's running turn: `!cargo test` ended
/// while it ran, so it waits in the card with its output's last rows rather
/// than landing between the agent's steps (§9.18).
fn shell() -> App {
    let mut app = aside();
    app.dismiss_aside();
    let log: String = (1..=30)
        .map(|n| format!("test status::case_{n:02} ... ok\n"))
        .chain(std::iter::once(
            "test result: FAILED. 29 passed; 1 failed".to_string(),
        ))
        .collect();
    app.shell_run_finished(crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": "cargo test -p lulu status" }),
        ToolStatus::Error,
        format!("exit 101: {log}"),
        Some(6_200),
    ));
    app
}

/// The typed screen (§9.1): your message as the input drew it, with a path, a
/// paste chip and an image chip; an aside asked with a chip; and a `!cmd`
/// being typed, in red.
fn typed() -> App {
    let mut app = after_a_turn(model_cfg());
    app.conversation.transcript.pending_blocks.insert(
        0,
        message(
            "fix the failing case in @clients/cli/src/slash/status.rs: \
             [Pasted text #1 · 212 lines] and [Image #2]",
        ),
    );
    let id = app.open_aside("is [Pasted text #3 · 40 lines] the same bug?");
    app.settle_aside(
        id,
        Ok("Yes: both traces end in `print_table`, called with no report.".to_string()),
    );
    type_text(&mut app, "!cargo test -p lulu status");
    app
}

/// The aside mockup: a turn running, and a side question answered above the
/// input without touching it (§9.17).
fn aside() -> App {
    let mut app = on_model(42);
    app.start_stream();
    let search = r#"{"code":"ok","summary":"","data":{"count":4,"truncated":false}}"#;
    app.conversation.transcript.pending_blocks = vec![
        message(
            "Add a --json flag to the status command. Keep the table as the default \
             output, and cover it with a test.",
        ),
        read("clients/cli/src/slash/status.rs", 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "print_table", "path": "clients/" }),
            Some(search),
            8,
        ),
        TurnBlock::Text {
            text: "`run` always calls `print_table`, so I'll branch on a new `json` flag."
                .to_string(),
        },
    ];
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of(
            "bash",
            &serde_json::json!({ "command": "cargo test -p lulu status" }),
        ),
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    app.turn.stream_out_tokens = 3_100;
    // A step runs: the live line says so, as the step's `ToolStart` set it.
    app.turn.phase = crate::app::Phase::Running;
    app.rest_the_light();
    let id = app.open_aside("what does --no-verify do?");
    app.settle_aside(
        id,
        Ok(
            "It skips the pre-commit and commit-msg hooks, so a commit goes through \
            even when a check would have failed. Use it when a hook is broken, not to \
            get past one that is right."
                .to_string(),
        ),
    );
    app
}

/// The form mockup: Settings › Integrations › MCP server github, its
/// startup timeout being edited.
fn form() -> App {
    let mut app = after_a_turn(model_cfg());
    app.panel = integrations(&app.settings.config, "mcp");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    app.panel
        .sheet_mut()
        .expect("the server's form")
        .set_focus("startup");
    press(&mut app, KeyCode::Enter);
    app
}

/// The states mockup: the problem states and notices, then the delete
/// confirmation card, with your next message typed; bypass and effort high
/// for this session.
fn states() -> App {
    let mut app = on_model(18);
    app.session_id = Some("s-1".to_string());
    app.session_setting_changed("s-1", "mode", "bypass");
    app.session_setting_changed("s-1", agent::EFFORT_SETTING, "high");
    app.conversation.transcript.pending_blocks = states_blocks();
    app.confirmation = Some(crate::app::Confirmation {
        question: "Delete session 3fa2c1".to_string(),
        detail: "Turns end early: the model announces a tool call".to_string(),
        action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
    });
    set_input(&mut app, "and what would it cost to add tavily");
    app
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
        crate::tui::render(app, &mut frame);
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

/// The first cell showing `text`.
fn cell_of(buffer: &Buffer, text: &str) -> ratatui::buffer::Cell {
    let want: Vec<String> = text.chars().map(String::from).collect();
    for y in 0..buffer.area.height {
        let row: Vec<String> = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect();
        if let Some(x) = (0..row.len()).find(|x| row[*x..].starts_with(&want)) {
            return buffer[(u16::try_from(x).unwrap(), y)].clone();
        }
    }
    panic!("no {text:?}:\n{}", self::text(buffer));
}

/// The tokens `theme` paints `colour` with (`Reset`: none).
fn roles(theme: &Theme, colour: Color) -> Vec<Token> {
    Token::ALL
        .into_iter()
        .filter(|token| colour != Color::Reset && theme.get(*token) == colour)
        .collect()
}

/// `buffer`, drawn with `NO_COLOR`, as the colour drawing `colour` shows it:
/// a `█` is where nothing can paint a solid cell, and may be blanked only
/// where `colour` has a space on a background there.
fn blank_solid_cells(screen: Screen, buffer: &Buffer, colour: &Buffer) -> Buffer {
    let mut blanked = buffer.clone();
    for (at, cell) in buffer.content().iter().enumerate() {
        if cell.symbol() != "█" {
            continue;
        }
        let (x, y) = buffer.pos_of(at);
        let painted = &colour[(x, y)];
        assert!(
            painted.symbol() == " " && painted.bg != Color::Reset,
            "{}: a `█` at ({x}, {y}) under NO_COLOR is {:?} on {:?} with colour",
            screen.as_str(),
            painted.symbol(),
            painted.bg
        );
        blanked[(x, y)].set_symbol(" ");
    }
    blanked
}

/// Each screen at its size, in dark and light, 24-bit and 256-colour, and
/// with `NO_COLOR`: its text is its golden's (under `NO_COLOR` a solid cell,
/// which has no background to show, is a `█` and reads as the blank it is
/// with colour: see [`blank_solid_cells`]), it paints only its theme's tokens (nothing
/// under `NO_COLOR`), and the cursor is where dark left it.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn every_screen_matches_its_golden_in_every_theme() {
    for screen in Screen::ALL {
        let golden = std::fs::read_to_string(screen.golden())
            .unwrap_or_else(|e| panic!("{}: {e}; bless the goldens", screen.as_str()));
        let (colour, cursor) = with_theme(Theme::default(), || screen.draw());
        for (mode, depth) in [
            (Mode::Dark, Depth::TrueColor),
            (Mode::Light, Depth::TrueColor),
            (Mode::Dark, Depth::Ansi256),
            (Mode::Light, Depth::Ansi256),
            (Mode::Dark, Depth::None),
        ] {
            let case = format!("{} {mode:?} {depth:?}", screen.as_str());
            let theme = Theme::new(mode, depth, DiffPalette::Standard);
            let (buffer, at) = with_theme(theme, || screen.draw());
            let size = screen.size();
            assert_eq!(buffer.area, Rect::new(0, 0, size.width, size.height));
            let shown = if depth == Depth::None {
                text(&blank_solid_cells(screen, &buffer, &colour))
            } else {
                text(&buffer)
            };
            assert_eq!(shown, golden, "{case}");
            assert_eq!(at, cursor, "{case}");
            for colour in painted(&buffer) {
                assert!(
                    depth != Depth::None && !roles(&theme, colour).is_empty(),
                    "{case}: {colour:?} is not a token"
                );
            }
        }
    }
}

/// Dark and light draw each screen with the same roles: every cell's
/// foreground and background are the same token (or both unpainted) and
/// carry the same modifiers, and the mockup's marked cells are in their
/// tokens.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn every_screen_draws_the_same_roles_in_dark_and_light() {
    let dark = Theme::default();
    let light = Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard);
    let mut wrong = Vec::new();
    for screen in Screen::ALL {
        let (dark_buffer, _) = with_theme(dark, || screen.draw());
        let (light_buffer, _) = with_theme(light, || screen.draw());
        for (at, (d, l)) in dark_buffer
            .content()
            .iter()
            .zip(light_buffer.content())
            .enumerate()
        {
            let case = format!("{} cell {at} {:?}", screen.as_str(), dark_buffer.pos_of(at));
            assert_eq!(d.modifier, l.modifier, "{case}");
            for (dark_colour, light_colour) in [(d.fg, l.fg), (d.bg, l.bg)] {
                let (dark_roles, light_roles) =
                    (roles(&dark, dark_colour), roles(&light, light_colour));
                let same = if dark_roles.is_empty() {
                    light_roles.is_empty()
                } else {
                    dark_roles.iter().any(|token| light_roles.contains(token))
                };
                assert!(
                    same,
                    "{case}: {dark_roles:?} in dark, {light_roles:?} in light"
                );
            }
        }
        for theme in [dark, light] {
            let (buffer, _) = with_theme(theme, || screen.draw());
            for (text, paint) in screen.marks() {
                let cell = cell_of(&buffer, text);
                let painted = match *paint {
                    Paint::Fg(token) => cell.fg == theme.get(token),
                    Paint::Bg(token) => cell.bg == theme.get(token),
                    Paint::Bold(token) => {
                        cell.fg == theme.get(token) && cell.modifier.contains(Modifier::BOLD)
                    }
                };
                if !painted {
                    wrong.push(format!(
                        "{} {text:?}: {paint:?}, drawn {:?} on {:?} {:?}",
                        screen.as_str(),
                        roles(&theme, cell.fg),
                        roles(&theme, cell.bg),
                        cell.modifier
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every key phrase the keymap draws, as a hint draws it (`key action`, from
/// `hint_spans`): each binding, each choice and each app key of every
/// context: the input in every state, the file picker, a question, a
/// sheet, a field and the detail view.
fn key_phrases() -> Vec<String> {
    use crate::keymap::{Action, InputState, Keymap};
    let mut keymaps: Vec<Keymap> = InputState::every().into_iter().map(Keymap::input).collect();
    keymaps.push(Keymap::file_picker());
    for esc in [Action::Deny, Action::Close] {
        for session in [false, true] {
            keymaps.push(Keymap::approval(esc, session));
        }
    }
    for esc in [Action::Keep, Action::Close] {
        keymaps.push(Keymap::confirmation(esc));
    }
    keymaps.push(Keymap::sheet(crate::panels::sheet::KEYS.to_vec()));
    keymaps.push(crate::panels::sheet::field_keymap());
    keymaps.extend([Keymap::detail(false), Keymap::detail(true)]);
    let mut phrases: Vec<String> = keymaps
        .iter()
        .flat_map(|keymap| {
            keymap
                .bindings()
                .iter()
                .chain(keymap.choices())
                .chain(keymap.app_keys())
                .map(|binding| {
                    let spans = crate::keymap::hint_spans(*binding);
                    format!(
                        "{}{}{}",
                        spans[0].content, spans[1].content, spans[2].content
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    phrases.sort();
    phrases.dedup();
    phrases
}

/// A diff's fold row, `… 21 more lines  ctrl+o expand` (§9.7): content that
/// opens that diff where it stands, not the chrome's key.
fn is_fold_row(row: &str) -> bool {
    row.trim()
        .strip_prefix("… ")
        .and_then(|rest| rest.strip_suffix(" more lines  ctrl+o expand"))
        .is_some_and(|count| !count.is_empty() && count.chars().all(|ch| ch.is_ascii_digit()))
}

/// How many times each key phrase is drawn in `rows`, a fold row left out.
/// A sheet's way out (`esc close`, `esc back`) is drawn on its title row and
/// again on its keys row (§9.12), by design, so it is not counted.
fn key_counts(rows: &[String]) -> Vec<(String, usize)> {
    key_phrases()
        .into_iter()
        .filter(|phrase| phrase != "esc close" && phrase != "esc back")
        .map(|phrase| {
            let times = rows
                .iter()
                .filter(|row| !is_fold_row(row))
                .map(|row| row.matches(&phrase).count())
                .sum();
            (phrase, times)
        })
        .collect()
}

/// A key is drawn once in a frame: of the hint row, the status row's slot,
/// the live line and the cards' keys rows, none says what another says, on
/// every screen the goldens cover. The keys come from the keymap, not from a
/// list. The exceptions are a diff's fold row (`ctrl+o expand`, content that
/// opens that diff where it stands) and a sheet's way out (`esc close`,
/// `esc back`: its title row and its keys row both say it).
#[test]
fn no_key_is_drawn_twice_on_a_screen() {
    for screen in Screen::ALL {
        let (buffer, _) = screen.draw();
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| row_at(&buffer, y))
            .collect();
        for (phrase, times) in key_counts(&rows) {
            assert!(
                times <= 1,
                "{}: `{phrase}` is drawn {times} times: {rows:#?}",
                screen.as_str()
            );
        }
    }
}

/// The same for states the goldens do not draw: a new session's hint row (the
/// slot offers nothing it draws), a turn running (the live line says
/// `esc stop`, the slot does not), a `!cmd` going between turns (the slot
/// says `esc stop`), a step to open, and the shell card and the aside card
/// both up (`esc` is the shell card's: it says `esc skip`, the aside card
/// does not say it again).
#[test]
fn no_key_is_drawn_twice_in_the_other_states() {
    let phrases_at = |app: &mut App| -> (Vec<String>, Vec<(String, usize)>) {
        let buffer = live_area_buffer(app, 120);
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| row_at(&buffer, y))
            .collect();
        let counts = key_counts(&rows);
        (rows, counts)
    };
    let count = |counts: &[(String, usize)], phrase: &str| {
        counts
            .iter()
            .find(|(key, _)| key == phrase)
            .map_or(0, |(_, times)| *times)
    };
    /// A state: its name, the app, and the key phrases drawn once in it.
    type State<'a> = (&'a str, App, Vec<(&'a str, usize)>);
    let mut states: Vec<State> = Vec::new();
    // A new session: the hint row has `? keys`, and the slot none.
    states.push(("a new session", new_session(0), vec![("? keys", 1)]));
    // A turn running on a session in use: the live line's `esc stop` alone,
    // and the slot's `? keys`.
    let mut running = on_model(0);
    running.start_stream();
    states.push((
        "a turn running",
        running,
        vec![("esc stop", 1), ("? keys", 1)],
    ));
    // A `!cmd` going between turns: the slot's `esc stop`.
    let mut command = on_model(0);
    drop(command.shell.start(
        "sleep 1".to_string(),
        PathBuf::from("."),
        Duration::from_secs(1),
    ));
    states.push(("a !cmd going", command, vec![("esc stop", 1)]));
    // A step to open: the slot's `ctrl+o expand`, the live line's `esc stop`.
    states.push((
        "a step to open",
        working(FULL),
        vec![("ctrl+o expand", 1), ("esc stop", 1)],
    ));
    // Both cards up: `esc skip` once, on the shell card's row.
    let mut cards = aside();
    cards.shell_run_finished(crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": "ls" }),
        ToolStatus::Done,
        "out",
        Some(5),
    ));
    states.push(("both cards", cards, vec![("esc skip", 1)]));
    for (name, mut app, expected) in states {
        let (rows, counts) = phrases_at(&mut app);
        for (phrase, times) in &counts {
            assert!(*times <= 1, "{name}: `{phrase}` {times} times: {rows:#?}");
        }
        for (phrase, times) in expected {
            assert_eq!(
                count(&counts, phrase),
                times,
                "{name}: `{phrase}`: {rows:#?}"
            );
        }
    }
}

/// Every screen has its status line: the last row inside the input box, or,
/// with a sheet, the palette or the file picker open, that list in its place
/// (the box has no status line then, and its bottom border is the last row);
/// or the last row drawn in the detail view, which has no box; and the
/// cursor, when shown, is on screen.
#[test]
fn every_screen_has_its_status_line_or_its_list_in_the_box() {
    for screen in Screen::ALL {
        let (buffer, cursor) = screen.draw();
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| row_at(&buffer, y))
            .collect();
        let is_status = |row: &str| {
            ["‖ Manual", "ϟ Auto", "» Bypass"]
                .iter()
                .any(|mode| row.starts_with(&format!("  {mode}   ")))
                && row.contains('%')
        };
        let last = match rows.iter().rposition(|row| row.starts_with("│ ❯")) {
            Some(prompt) => {
                let bottom = rows[prompt..]
                    .iter()
                    .position(|row| row.starts_with('╰'))
                    .map_or(rows.len(), |at| prompt + at);
                blank_sides(&rows[bottom - 1])
            }
            None => rows
                .iter()
                .rev()
                .find(|row| !row.is_empty())
                .cloned()
                .unwrap_or_default(),
        };
        if screen.lists() {
            // The list is under the box's rule, and the box's bottom border is
            // the last row drawn.
            assert!(
                rows.iter().any(|row| row.starts_with('├')),
                "{}: no rule: {rows:#?}",
                screen.as_str()
            );
            assert!(
                rows.iter()
                    .rfind(|row| !row.is_empty())
                    .is_some_and(|row| row.starts_with('╰')),
                "{}: {rows:#?}",
                screen.as_str()
            );
            assert!(
                !rows.iter().any(|row| is_status(&blank_sides(row))),
                "{}: no status line beside a list: {rows:#?}",
                screen.as_str()
            );
            assert!(!last.trim().is_empty(), "{}: {rows:#?}", screen.as_str());
        } else {
            assert!(is_status(&last), "{}: {last}", screen.as_str());
        }
        if let Some(cursor) = cursor {
            assert!(
                buffer.area.contains(cursor),
                "{}: {cursor:?}",
                screen.as_str()
            );
        }
    }
}

/// Rewrite the goldens from what the screens draw now (dark, 24-bit).
#[test]
#[ignore = "writes the golden screens; run it when a change to them is intended"]
fn bless_the_golden_screens() {
    for screen in Screen::ALL {
        let (buffer, _) = with_theme(Theme::default(), || screen.draw());
        let path = screen.golden();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text(&buffer)).unwrap();
    }
}

/// The facts each limits screen shows: what `/model` would read for an
/// engine that reported its window, one named in config with a configured
/// window, and an endpoint not yet known.
fn limits_facts(screen: Screen) -> agent::model_facts::ModelFacts {
    use agent::model::{Engine, Limit, LimitSource, ModelLimits};
    use agent::model_facts::{EngineFound, ModelFacts};
    let facts = |engine, limits: ModelLimits, knob| {
        let plan = agent::capabilities_core::budget::WindowPlan::compute(
            &limits,
            &agent::model::EngineProfile::UNKNOWN,
        );
        ModelFacts {
            engine,
            limits,
            input_budget: plan.is_bounded().then_some(plan.usable_input),
            plan,
            knob,
        }
    };
    match screen {
        Screen::LimitsDetected => facts(
            EngineFound::Detected(Engine::Omlx),
            ModelLimits::with_window(262_144, LimitSource::Engine),
            agent::providers::engine::window_knob(Engine::Omlx),
        ),
        Screen::LimitsBelowTraining => facts(
            EngineFound::Detected(Engine::Ollama),
            ModelLimits {
                training_max: Some(262_144),
                ..ModelLimits::with_window(32_768, LimitSource::Engine)
            },
            agent::providers::engine::window_knob(Engine::Ollama),
        ),
        Screen::LimitsConfigured => facts(
            EngineFound::Configured(Engine::Ollama),
            ModelLimits {
                output_cap: Some(Limit::new(4_096, LimitSource::Configured)),
                ..ModelLimits::with_window(16_384, LimitSource::Configured)
            },
            None,
        ),
        _ => facts(EngineFound::NotDetected, ModelLimits::UNKNOWN, None),
    }
}
