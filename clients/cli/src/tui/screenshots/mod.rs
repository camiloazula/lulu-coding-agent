//! The terminal pictures (`docs/tour.gif` and the stills), generated — never
//! recorded by hand.
//!
//! Regenerate with `just screenshots`, which runs
//!
//! ```text
//! cargo test -p lulu --all-features --locked -- --ignored screenshots --nocapture
//! ```
//!
//! and leaves `docs/tour.gif` and the stills `docs/screenshots/panel.png`,
//! `docs/screenshots/providers.png` and `docs/screenshots/provider-form.png`
//! behind.
//! The tests are `#[ignore]`d so a plain `cargo test` never touches `docs/`.
//!
//! How it works: a scripted session drives the real TUI — the composer through
//! `events::key_events::press_key`, a prompt through `events::submit::submit_input`,
//! the model's turn through `events::agent_events::apply_agent_event` with
//! hand-written [`AgentEvent`]s (there is no model behind it), and every frame
//! through `tui::render` into a `Frame::for_test` buffer. Scrollback is the
//! part a `Buffer` cannot show on its own, so [`Screen`] plays the terminal:
//! it keeps the rows `scrollback::pending_lines` + `wrap_rows` would have
//! pushed above the inline viewport and composes them with the viewport into
//! one 100×32 grid, the way the chrome floats under the transcript for real.
//! [`raster`] then turns each grid into pixels with the vendored OFL font
//! (`docs/assets/fonts`), and `image` writes the PNGs and the GIF.
//!
//! Every clock the UI shows is pinned (spinner phase, the light on the live
//! line's word, elapsed seconds, tool and thinking durations, the stats row),
//! so re-running yields the same bytes.

mod raster;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::config::{Config, ModelRef, ProviderName};
use agent::{AgentEvent, AgentOp};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect, Size};
use ratatui::text::Line;
use serde_json::json;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::agent_events::apply_agent_event;
use crate::events::key_events::{press_key, KeyAction};
use crate::events::pending_reply::PendingReplyEvent;
use crate::events::senders::LoopSenders;
use crate::events::submit::submit_input;
use crate::panels::{ActivePanel, ModelSheet};
use crate::runtime::terminal::Frame;
use crate::scrollback;
use crate::tui;
use crate::turn::TurnBlock;

use raster::{Rasterizer, Shot};

/// The captured terminal, in cells.
const COLS: u16 = 100;
const ROWS: u16 = 32;
/// GIF timing: every frame holds this long, the last one a little longer.
const FRAME_MS: u32 = 1_200;
const HOLD_MS: u32 = 3_000;

/// Pinned durations. The UI computes these from `Instant`s; the harness
/// overwrites them on every block before it reaches scrollback.
const THOUGHT_MS: u64 = 2_300;
const STATS_MS: u64 = 5_400;

// The working spinner's frames (`glyph::SPINNER`). The rendered phase
// depends on wall-clock, so each shot re-pins it to its own index.
use crate::glyph::SPINNER;

const WORKSPACE_FILE: &str = "clients/cli/src/status.rs";

/// The file the scripted `edit` changes, before and after. Short on purpose:
/// the settled turn (prompt, thought, read, text, this diff, answer, stats)
/// has to fit the 32-row screen.
const STATUS_BEFORE: &str = "\
pub fn run(args: &StatusArgs) -> anyhow::Result<()> {
    let report = collect(args.all)?;
    print_table(&report);
    Ok(())
}
";

const STATUS_AFTER: &str = "\
pub fn run(args: &StatusArgs) -> anyhow::Result<()> {
    let report = collect(args.all)?;
    if args.json {
        println!(\"{}\", serde_json::to_string_pretty(&report)?);
    } else {
        print_table(&report);
    }
    Ok(())
}
";

/// A stand-in for the terminal: the rows already pushed into scrollback,
/// composed with the inline viewport into one screen-sized buffer.
struct Screen {
    history: Vec<Line<'static>>,
}

impl Screen {
    fn new(app: &App) -> Self {
        // `runtime::run` pushes the welcome block above the viewport before
        // the first draw.
        Self {
            history: scrollback::wrap_rows(app.welcome.lines(COLS as usize), COLS),
        }
    }

    /// One iteration of the run loop's tail: flush what is pending into
    /// scrollback, size the chrome, draw it, and compose the visible screen.
    fn frame(&mut self, app: &mut App) -> Shot {
        let pending = scrollback::pending_lines(app, COLS as usize);
        self.history.extend(scrollback::wrap_rows(pending, COLS));
        // The run loop's sizing records the screen's rows: a sheet takes its
        // share of them (§9.12).
        app.screen_rows = Some(ROWS);

        let active_rows = u16::try_from(tui::active_rows::active_lines(app, COLS as usize).len())
            .unwrap_or(u16::MAX);
        let chrome = tui::compute_chrome(
            app,
            tui::input_box::visual_row_count(app, COLS),
            active_rows,
            tui::aside_card::height(app, COLS as usize),
        )
        .total
        .clamp(1, ROWS);
        let mut viewport = Buffer::empty(Rect::new(0, 0, COLS, chrome));
        let cursor = {
            let mut frame = Frame::for_test(&mut viewport);
            tui::tests::draw(app, &mut frame);
            frame.cursor_position()
        };
        let (buffer, cursor) = crate::panels::render_tests::compose(
            &self.history,
            &viewport,
            cursor,
            Size::new(COLS, ROWS),
        );
        Shot { buffer, cursor }
    }
}

/// The scripted session: the real `App` plus the channels the run loop
/// would hand to the submit path (nothing reads the agent side).
struct Session {
    app: App,
    screen: Screen,
    shots: Vec<Shot>,
    op_tx: mpsc::Sender<AgentOp>,
    _op_rx: mpsc::Receiver<AgentOp>,
    local_tx: mpsc::UnboundedSender<agent::shell::Ended>,
    _local_rx: mpsc::UnboundedReceiver<agent::shell::Ended>,
    pending_tx: mpsc::UnboundedSender<PendingReplyEvent>,
    _pending_rx: mpsc::UnboundedReceiver<PendingReplyEvent>,
    /// The duration the next settled tool call is pinned to.
    tool_ms: u64,
}

impl Session {
    fn new(cfg: Config) -> Self {
        let cfg = Arc::new(cfg);
        let mut app = App::new(cfg.model.clone(), Arc::clone(&cfg), cfg, None, Vec::new());
        // The welcome reads the working directory, the git branch, the guide
        // files and the terminal (`TERM_PROGRAM`) of the machine it runs on:
        // pin them, so every regeneration is byte-identical anywhere.
        let mut welcome = crate::runtime::welcome::Welcome::gather(&app, vec!["rust".to_string()]);
        welcome.workspace = "~/projects/lulu".to_string();
        welcome.branch = Some("main".to_string());
        welcome.guide = Vec::new();
        welcome.terminal_app = false;
        app.welcome = welcome;
        let screen = Screen::new(&app);
        let (op_tx, op_rx) = crate::app::answering_agent(16);
        let (local_tx, local_rx) = mpsc::unbounded_channel();
        let (pending_tx, pending_rx) = mpsc::unbounded_channel();
        Self {
            app,
            screen,
            shots: Vec::new(),
            op_tx,
            _op_rx: op_rx,
            local_tx,
            _local_rx: local_rx,
            pending_tx,
            _pending_rx: pending_rx,
            tool_ms: 0,
        }
    }

    fn key(&mut self, code: KeyCode) -> KeyAction {
        press_key(&mut self.app, KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.key(KeyCode::Char(ch));
        }
    }

    /// Press Return and route the composer's text the way the run loop does.
    async fn submit(&mut self) {
        if let KeyAction::Submit(text) = self.key(KeyCode::Enter) {
            submit_input(
                &mut self.app,
                &LoopSenders::for_test(&self.op_tx, &self.pending_tx).with_local(&self.local_tx),
                text,
                Vec::new(),
            )
            .await;
        }
    }

    async fn agent(&mut self, event: AgentEvent) {
        apply_agent_event(&mut self.app, event).await;
    }

    /// Capture a frame with the turn `elapsed_s` seconds in.
    fn shoot(&mut self, elapsed_s: u64) {
        let index = self.shots.len();
        self.pin_clocks(elapsed_s);
        let mut shot = self.screen.frame(&mut self.app);
        // The light sweeps the live line's word a cell every frame from the
        // phase's start, by the wall clock: a shot taken a frame later on a
        // busy machine would catch it a cell on. Every shot draws the word
        // at rest (`glint` paints nothing else).
        let (glint, accent) = (crate::theme::theme().glint, crate::theme::theme().accent);
        for cell in &mut shot.buffer.content {
            if SPINNER.contains(&cell.symbol()) {
                cell.set_symbol(SPINNER[index % SPINNER.len()]);
            }
            if cell.fg == glint {
                cell.set_fg(accent);
            }
        }
        self.shots.push(shot);
    }

    /// Overwrite every wall-clock-derived figure the next flush would show.
    fn pin_clocks(&mut self, elapsed_s: u64) {
        let now = Instant::now();
        self.app.app_start = now;
        if self.app.turn.is_streaming {
            let began = now.checked_sub(Duration::from_secs(elapsed_s));
            self.app.conversation.transcript.live.began = began;
            self.app.turn.stream_start = began;
        }
        let calls: Vec<String> = self
            .app
            .conversation
            .transcript
            .started_calls()
            .map(|(call_id, _)| call_id.clone())
            .collect();
        for call_id in calls {
            self.app
                .conversation
                .transcript
                .set_started_at(&call_id, now);
        }
        let conversation = &mut self.app.conversation.transcript;
        for block in conversation
            .pending_blocks
            .iter_mut()
            .chain(conversation.held_steps.iter_mut())
        {
            match block {
                TurnBlock::ToolCall { elapsed_ms, .. } if elapsed_ms.is_some() => {
                    *elapsed_ms = Some(self.tool_ms);
                }
                TurnBlock::Thinking { elapsed_ms, .. } if elapsed_ms.is_some() => {
                    *elapsed_ms = Some(THOUGHT_MS);
                }
                TurnBlock::Stats { elapsed_ms, .. } => *elapsed_ms = STATS_MS,
                TurnBlock::Cancelled { elapsed_ms } => *elapsed_ms = elapsed_s * 1_000,
                _ => {}
            }
        }
    }
}

/// The name the session's local server goes by.
fn ollama() -> ProviderName {
    ProviderName::new("ollama").expect("a provider name")
}

fn session_config() -> Config {
    use agent::config::schema::ProviderConfig;
    use agent::BackendProtocol;

    let mut cfg = Config {
        model: Some(ModelRef::new(ollama(), "qwen3-coder:30b")),
        ..Config::default()
    };
    cfg.providers.insert(
        ollama(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://localhost:11434/v1".to_string()),
            ..Default::default()
        },
    );
    cfg
}

/// The session's local server, and two more providers the user named: a cloud
/// one on the `OpenAI` protocol and one on Anthropic's, each with its key.
fn providers_config() -> Config {
    use agent::config::schema::ProviderConfig;
    use agent::BackendProtocol;

    let mut cfg = session_config();
    for (name, protocol, base_url) in [
        (
            "Groq",
            BackendProtocol::OpenAi,
            "https://api.groq.com/openai/v1",
        ),
        (
            "Work Anthropic",
            BackendProtocol::Anthropic,
            "https://api.anthropic.com",
        ),
    ] {
        let name = ProviderName::new(name).expect("a provider name");
        cfg.providers.insert(
            name.clone(),
            ProviderConfig {
                protocol: Some(protocol),
                base_url: Some(base_url.to_string()),
                ..Default::default()
            },
        );
        cfg.set_resolved_key(&name, Some("sk-test".to_string().into()));
    }
    cfg
}

fn ok_result(summary: &str, data: serde_json::Value) -> String {
    json!({ "code": "ok", "summary": summary, "data": data }).to_string()
}

/// The tour: one session from an empty prompt to the `/model` panel. Returns
/// the frames in order; the callers pick the stills out of the same run.
async fn record_tour() -> Vec<Shot> {
    let mut session = Session::new(session_config());
    the_prompt(&mut session).await;
    the_read(&mut session).await;
    the_edit(&mut session).await;
    the_answer(&mut session).await;
    the_sheets(&mut session).await;
    session.shots
}

/// An empty prompt, the prompt typed, and sent: the model starts reasoning.
async fn the_prompt(session: &mut Session) {
    // 1. A fresh start: the welcome block, empty composer, status bar.
    session.shoot(0);

    // 2–3. The prompt is typed.
    session.type_text("Add a --json flag to ");
    session.shoot(0);
    session.type_text("the status command");
    session.shoot(0);

    // 4. Sent: the prompt is echoed, the model starts reasoning.
    session.submit().await;
    session
        .agent(AgentEvent::ThinkingDelta {
            data: "The status command renders a table; a `--json` flag should \
               serialize the same report instead. Read the file first.\n"
                .to_string(),
        })
        .await;
    session
        .agent(AgentEvent::UsageUpdate {
            input_tokens: 1_204,
            output_tokens: 38,
        })
        .await;
    session.shoot(1);
}

/// The reasoning settles, a `read` runs and lands, and the answer starts.
async fn the_read(session: &mut Session) {
    // 5. The reasoning settles into its one-row summary; a `read` is running.
    session
        .agent(AgentEvent::ToolStart {
            label: crate::registration::label_of("read", &json!({ "path": WORKSPACE_FILE })),
            name: "read".to_string(),
            args: json!({ "path": WORKSPACE_FILE }),
            call_id: "call-1".to_string(),
        })
        .await;
    session.shoot(2);

    // 6. The read lands, and the answer starts streaming in as markdown.
    session.tool_ms = 12;
    session
        .agent(AgentEvent::ToolEnd {
            call_id: "call-1".to_string(),
            result: ok_result(
                "FILE clients/cli/src/status.rs (lines 1-5 of 5)",
                json!({ "path": WORKSPACE_FILE, "lines": 5, "excerpt": STATUS_BEFORE }),
            ),
            held: None,
        })
        .await;
    session
        .agent(AgentEvent::TextDelta {
            data: "`run` always calls `print_table`; I'll branch on a new **json** flag.\n\n"
                .to_string(),
        })
        .await;
    session
        .agent(AgentEvent::UsageUpdate {
            input_tokens: 1_612,
            output_tokens: 141,
        })
        .await;
    session.shoot(3);
}

/// The edit asks for approval, is allowed and unfolds as a diff.
async fn the_edit(session: &mut Session) {
    // 7. The edit needs approval: the tool row is up, the prompt waits.
    session.agent(AgentEvent::ToolStart {
        label: crate::registration::label_of("edit", &json!({ "path": WORKSPACE_FILE })),
        name: "edit".to_string(),
        args: json!({
            "path": WORKSPACE_FILE,
            "old_string": "    print_table(&report);\n",
            "new_string": "    if args.json {\n        println!(\"{}\", serde_json::to_string_pretty(&report)?);\n    } else {\n        print_table(&report);\n    }\n",
        }),
        call_id: "call-2".to_string(),
    })
    .await;
    session
        .agent(AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "edit".to_string(),
            label: agent::capabilities_core::tool_label("edit", &json!({ "path": WORKSPACE_FILE })),
            args: json!({ "path": WORKSPACE_FILE }),
            call_id: "call-2".to_string(),
            session_rule: Some("edit".to_string()),
            findings: Vec::new(),
        })
        .await;
    session.shoot(4);

    // 8. Allowed with `y`; the edit returns and unfolds as a diff.
    session.key(KeyCode::Char('y'));
    session.tool_ms = 31;
    session
        .agent(AgentEvent::ToolEnd {
            call_id: "call-2".to_string(),
            result: ok_result(
                "edited clients/cli/src/status.rs (+5 -1)",
                json!({
                    "path": WORKSPACE_FILE,
                    "sha256": "3f1c",
                    "bytes": STATUS_AFTER.len(),
                    "old_lines": 5,
                    "new_lines": 9,
                    "before": STATUS_BEFORE,
                    "after": STATUS_AFTER,
                    "truncated": false,
                }),
            ),
            held: None,
        })
        .await;
    session.shoot(5);
}

/// The closing answer and the turn's stats.
async fn the_answer(session: &mut Session) {
    // 9. The closing answer and the turn's stats; the composer is free again.
    session.agent(AgentEvent::TextDelta {
        data:
            "Done: `lulu status --json` prints the report as JSON; the table stays the default.\n"
                .to_string(),
    })
    .await;
    session
        .agent(AgentEvent::Done {
            input_tokens: 1_840,
            output_tokens: 312,
        })
        .await;
    session.agent(AgentEvent::TurnIdle).await;
    session
        .agent(AgentEvent::ContextUsage {
            used_tokens: 12_400,
            window_tokens: 128_000,
            split: agent::ContextSplit::default(),
        })
        .await;
    session.shoot(0);
}

/// The palette, the Model tab, the Providers tab and a provider's form.
async fn the_sheets(session: &mut Session) {
    // 10. `/mo` — the palette narrows to the matching command.
    session.type_text("/mo");
    session.shoot(0);

    // 11. `/model` opens the settings sheet on its Model tab. The real path
    // spawns no fetch without an API key; swap in the loaded lists a local
    // server would have answered with, and move to the model after the one
    // in use, as the golden `model` screen does.
    session.type_text("del");
    session.submit().await;
    session.app.panel = ActivePanel::settings(ModelSheet::with_loaded_models(
        &session.app.settings.config,
        &[
            (
                ollama(),
                vec![
                    "llama3.1:8b".to_string(),
                    "qwen3-coder:30b".to_string(),
                    "deepseek-r1:14b".to_string(),
                    "gemma3:12b".to_string(),
                ],
            ),
            (
                ProviderName::anthropic(),
                vec![
                    "claude-sonnet-4-5".to_string(),
                    "claude-haiku-4-5".to_string(),
                ],
            ),
        ],
    ));
    session.key(KeyCode::Down);
    session.shoot(0);

    // 12. `/provider` — the Providers tab: each provider with its protocol, its
    // address and whether it has a key (held in memory, as the keyring would
    // hand them over).
    session.key(KeyCode::Esc);
    let providers = Arc::new(providers_config());
    session.app.settings.config = Arc::clone(&providers);
    session.app.settings.global_config = providers;
    session.type_text("/provider");
    session.submit().await;
    // Down past the two cloud providers to the local one.
    session.key(KeyCode::Down);
    session.key(KeyCode::Down);
    session.shoot(0);

    // 13. The form of a provider (`enter` on Groq): the variable that can hold
    // its key, and `Test connection`. A still only: the tour ends on the list
    // above.
    session.key(KeyCode::Up);
    session.key(KeyCode::Up);
    session.key(KeyCode::Enter);
    // Down to `Engine`: the window then shows the key variable and
    // `Test connection` beside it.
    for _ in 0..6 {
        session.key(KeyCode::Down);
    }
    session.shoot(0);
}

fn docs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs")
}

fn rasterizer() -> Rasterizer {
    Rasterizer::load(&docs_dir().join("assets/fonts")).expect("vendored font loads")
}

fn write_png(img: &image::RgbImage, path: &Path) {
    img.save(path)
        .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

fn write_gif(frames: &[image::RgbImage], path: &Path) {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, DynamicImage, Frame};

    let file = std::fs::File::create(path)
        .unwrap_or_else(|error| panic!("create {}: {error}", path.display()));
    let mut encoder = GifEncoder::new_with_speed(std::io::BufWriter::new(file), 10);
    encoder.set_repeat(Repeat::Infinite).expect("gif header");
    let last = frames.len().saturating_sub(1);
    for (i, img) in frames.iter().enumerate() {
        let delay = if i == last { HOLD_MS } else { FRAME_MS };
        let rgba = DynamicImage::ImageRgb8(img.clone()).into_rgba8();
        encoder
            .encode_frame(Frame::from_parts(
                rgba,
                0,
                0,
                Delay::from_numer_denom_ms(delay, 1),
            ))
            .expect("gif frame");
    }
}

/// `just screenshots`: renders the tour and writes the GIF and the three stills.
#[tokio::test]
#[ignore = "writes docs/; run via `just screenshots`"]
async fn screenshots_tour_and_stills() {
    let shots = record_tour().await;
    let raster = rasterizer();
    let missing = raster.undrawable(&shots);
    assert!(
        missing.is_empty(),
        "the font and fallbacks cannot draw {missing:?}; add a fallback in raster.rs"
    );

    let frames: Vec<image::RgbImage> = shots.iter().map(|shot| raster.render(shot)).collect();
    let docs = docs_dir();
    std::fs::create_dir_all(docs.join("screenshots")).expect("docs/screenshots");

    // The stills: the Model tab, the Providers tab and a provider's form. The
    // tour ends on the Providers tab; the form is a still only.
    let panel_frame = shots.len() - 3;
    let providers_frame = shots.len() - 2;
    let form_frame = shots.len() - 1;
    write_png(&frames[panel_frame], &docs.join("screenshots/panel.png"));
    write_png(
        &frames[providers_frame],
        &docs.join("screenshots/providers.png"),
    );
    write_png(
        &frames[form_frame],
        &docs.join("screenshots/provider-form.png"),
    );
    write_gif(&frames[..form_frame], &docs.join("tour.gif"));

    for name in [
        "tour.gif",
        "screenshots/panel.png",
        "screenshots/providers.png",
        "screenshots/provider-form.png",
    ] {
        let path = docs.join(name);
        let bytes = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
        let decoded = image::ImageReader::open(&path)
            .and_then(image::ImageReader::with_guessed_format)
            .expect("open output")
            .decode()
            .expect("output decodes");
        println!(
            "wrote docs/{name}: {}x{} px, {} bytes",
            decoded.width(),
            decoded.height(),
            bytes
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every symbol the TUI draws has a glyph or a primitive fallback, so a
    /// new glyph never ships as a blank cell in the README visuals.
    #[test]
    fn the_rasteriser_can_draw_every_symbol_the_tui_uses() {
        let raster = rasterizer();
        // The whole glyph vocabulary and the spinner, then the other symbols
        // rows draw (mode arrows, key names, the queue arrow, rules).
        let mut symbols: String = crate::glyph::Glyph::ALL
            .iter()
            .map(|glyph| glyph.as_str())
            .collect();
        symbols.extend(SPINNER);
        symbols.push_str("⏵↑↓↳↵─│•…");
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 1));
        buffer.set_string(0, 0, &symbols, ratatui::style::Style::default());
        let shot = Shot {
            buffer,
            cursor: Some(Position::new(0, 0)),
        };
        let missing = raster.undrawable(&[shot]);
        assert!(missing.is_empty(), "no glyph and no fallback: {missing:?}");
    }

    /// Two renders of the same frame are byte-identical: nothing in the
    /// pipeline depends on the clock, so `just screenshots` is reproducible.
    #[tokio::test]
    async fn the_tour_renders_deterministically() {
        let raster = rasterizer();
        let first = record_tour().await;
        let second = record_tour().await;
        assert_eq!(first.len(), second.len());
        for (left, right) in first.iter().zip(&second) {
            assert_eq!(
                raster.render(left).into_raw(),
                raster.render(right).into_raw()
            );
        }
    }
}
