//! README visuals, generated — never recorded by hand.
//!
//! Regenerate with `just screenshots`, which runs
//!
//! ```text
//! cargo test -p lulu --all-features --locked -- --ignored screenshots --nocapture
//! ```
//!
//! and leaves `docs/tour.gif`, `docs/screenshots/session.png` and
//! `docs/screenshots/panel.png` behind. The tests are `#[ignore]`d so a plain
//! `cargo test` never touches `docs/`.
//!
//! How it works: a scripted session drives the real TUI — the composer through
//! `events::keys::handle_key`, a prompt through `events::submit::handle_submit`,
//! the model's turn through `events::agent_events::handle_agent_event` with
//! hand-written [`AgentEvent`]s (there is no model behind it), and every frame
//! through `tui::render` into a `Frame::for_test` buffer. Scrollback is the
//! part a `Buffer` cannot show on its own, so [`Screen`] plays the terminal:
//! it keeps the rows `scrollback::pending_lines` + `wrap_rows` would have
//! pushed above the inline viewport and composes them with the viewport into
//! one 100×32 grid, the way the chrome floats under the transcript for real.
//! [`raster`] then turns each grid into pixels with the vendored OFL font
//! (`docs/assets/fonts`), and `image` writes the PNGs and the GIF.
//!
//! Every clock the UI shows is pinned (spinner phase, elapsed seconds, tool
//! and thinking durations, the stats row), so re-running yields the same
//! bytes.

mod raster;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::config::{Config, ModelRef, Provider};
use agent::{AgentEvent, AgentOp};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use serde_json::json;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::agent_events::handle_agent_event;
use crate::events::keys::{handle_key, KeyAction};
use crate::events::pending_reply::PendingReplyEvent;
use crate::events::submit::handle_submit;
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

/// The working spinner's frames, in `tui::render`'s order. The rendered
/// phase depends on wall-clock, so each shot re-pins it to its own index.
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

const WORKSPACE_FILE: &str = "clients/cli/src/status.rs";

/// The file the scripted `edit` changes, before and after. Short on purpose:
/// the settled turn (prompt, thought, read, text, this diff, answer, stats)
/// has to fit the 32-row screen for the `session.png` still.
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

        let active_rows =
            u16::try_from(tui::active::active_lines(app, COLS as usize).len()).unwrap_or(u16::MAX);
        let chrome = tui::compute_chrome(app, tui::input::visual_row_count(app, COLS), active_rows)
            .total
            .clamp(1, ROWS);
        let mut viewport = Buffer::empty(Rect::new(0, 0, COLS, chrome));
        let cursor = {
            let mut frame = Frame::for_test(&mut viewport);
            tui::render(app, &mut frame);
            frame.cursor_position()
        };

        // The chrome floats right under the transcript until the transcript
        // is taller than the room above it; then it pins to the bottom and
        // the oldest rows scroll off the top, as native scrollback would.
        let room = ROWS - chrome;
        let history_rows = u16::try_from(self.history.len()).unwrap_or(u16::MAX);
        let top = history_rows.min(room);
        let first = self.history.len() - usize::from(top);
        let mut screen = Buffer::empty(Rect::new(0, 0, COLS, ROWS));
        for (y, row) in self.history[first..].iter().enumerate() {
            screen.set_line(0, y as u16, row, COLS);
        }
        for y in 0..chrome {
            for x in 0..COLS {
                screen[(x, top + y)] = viewport[(x, y)].clone();
            }
        }
        Shot {
            buffer: screen,
            cursor: cursor.map(|p| Position::new(p.x, p.y + top)),
        }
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
    local_tx: mpsc::UnboundedSender<TurnBlock>,
    _local_rx: mpsc::UnboundedReceiver<TurnBlock>,
    pending_tx: mpsc::UnboundedSender<PendingReplyEvent>,
    _pending_rx: mpsc::UnboundedReceiver<PendingReplyEvent>,
    /// The duration the next settled tool call is pinned to.
    tool_ms: u64,
}

impl Session {
    fn new(cfg: Config) -> Self {
        let cfg = Arc::new(cfg);
        let mut app = App::new(cfg.model.clone(), Arc::clone(&cfg), cfg, None, Vec::new());
        app.welcome = crate::runtime::welcome::Welcome::gather(
            &app,
            vec!["rust".to_string()],
            &[],
            chrono::Utc::now(),
        );
        let screen = Screen::new(&app);
        let (op_tx, op_rx) = mpsc::channel(16);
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
        handle_key(&mut self.app, KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.key(KeyCode::Char(ch));
        }
    }

    /// Press Return and route the composer's text the way the run loop does.
    async fn submit(&mut self) {
        if let KeyAction::Submit(text) = self.key(KeyCode::Enter) {
            handle_submit(
                &mut self.app,
                &self.op_tx,
                &self.local_tx,
                &self.pending_tx,
                text,
                Vec::new(),
            )
            .await;
        }
    }

    async fn agent(&mut self, event: AgentEvent) {
        handle_agent_event(&mut self.app, event).await;
    }

    /// Capture a frame with the turn `elapsed_s` seconds in.
    fn shoot(&mut self, elapsed_s: u64) {
        let index = self.shots.len();
        self.pin_clocks(elapsed_s);
        let mut shot = self.screen.frame(&mut self.app);
        for cell in &mut shot.buffer.content {
            if SPINNER.contains(&cell.symbol()) {
                cell.set_symbol(SPINNER[index % SPINNER.len()]);
            }
        }
        self.shots.push(shot);
    }

    /// Overwrite every wall-clock-derived figure the next flush would show.
    fn pin_clocks(&mut self, elapsed_s: u64) {
        let now = Instant::now();
        self.app.app_start = now;
        if self.app.turn.is_streaming {
            self.app.turn.stream_start = now.checked_sub(Duration::from_secs(elapsed_s));
        }
        if self.app.turn.tool_started_at.is_some() {
            self.app.turn.tool_started_at = Some(now);
        }
        let conversation = &mut self.app.conversation;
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

fn session_config() -> Config {
    let mut cfg = Config {
        model: Some(ModelRef::new(Provider::OpenAi, "qwen2.5-coder:14b")),
        ..Config::default()
    };
    cfg.providers.entry(Provider::OpenAi).or_default().base_url =
        Some("http://localhost:11434/v1".to_string());
    cfg
}

fn ok_result(summary: &str, data: serde_json::Value) -> String {
    json!({ "code": "ok", "summary": summary, "data": data }).to_string()
}

/// The tour: one session from an empty prompt to the `/model` panel. Returns
/// the frames in order; the callers pick the stills out of the same run.
async fn record_tour() -> Vec<Shot> {
    let mut s = Session::new(session_config());

    // 1. A fresh start: the welcome block, empty composer, status bar.
    s.shoot(0);

    // 2–3. The prompt is typed.
    s.type_text("Add a --json flag to ");
    s.shoot(0);
    s.type_text("the status command");
    s.shoot(0);

    // 4. Sent: the prompt is echoed, the model starts reasoning.
    s.submit().await;
    s.agent(AgentEvent::ThinkingDelta {
        data: "The status command renders a table; a `--json` flag should \
               serialize the same report instead. Read the file first.\n"
            .to_string(),
    })
    .await;
    s.agent(AgentEvent::UsageUpdate {
        input_tokens: 1_204,
        output_tokens: 38,
    })
    .await;
    s.shoot(1);

    // 5. The reasoning settles into its one-row summary; a `read` is running.
    s.agent(AgentEvent::ToolStart {
        name: "read".to_string(),
        args: json!({ "path": WORKSPACE_FILE }),
        call_id: "call-1".to_string(),
    })
    .await;
    s.shoot(2);

    // 6. The read lands, and the answer starts streaming in as markdown.
    s.tool_ms = 12;
    s.agent(AgentEvent::ToolEnd {
        call_id: "call-1".to_string(),
        result: ok_result(
            "FILE clients/cli/src/status.rs (lines 1-5 of 5)",
            json!({ "path": WORKSPACE_FILE, "lines": 5, "excerpt": STATUS_BEFORE }),
        ),
    })
    .await;
    s.agent(AgentEvent::TextDelta {
        data: "`run` always calls `print_table`; I'll branch on a new **json** flag.\n\n"
            .to_string(),
    })
    .await;
    s.agent(AgentEvent::UsageUpdate {
        input_tokens: 1_612,
        output_tokens: 141,
    })
    .await;
    s.shoot(3);

    // 7. The edit needs approval: the tool row is up, the prompt waits.
    s.agent(AgentEvent::ToolStart {
        name: "edit".to_string(),
        args: json!({
            "path": WORKSPACE_FILE,
            "old_string": "    print_table(&report);\n",
            "new_string": "    if args.json {\n        println!(\"{}\", serde_json::to_string_pretty(&report)?);\n    } else {\n        print_table(&report);\n    }\n",
        }),
        call_id: "call-2".to_string(),
    })
    .await;
    s.agent(AgentEvent::ApprovalRequest {
        approval_id: 1,
        tool_name: "edit".to_string(),
        args: json!({ "path": WORKSPACE_FILE }),
        call_id: "call-2".to_string(),
        session_rule: Some("edit".to_string()),
    })
    .await;
    s.shoot(4);

    // 8. Allowed with `y`; the edit returns and unfolds as a diff.
    s.key(KeyCode::Char('y'));
    s.tool_ms = 31;
    s.agent(AgentEvent::ToolEnd {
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
    })
    .await;
    s.shoot(5);

    // 9. The closing answer and the turn's stats; the composer is free again.
    s.agent(AgentEvent::TextDelta {
        data:
            "Done: `lulu status --json` prints the report as JSON; the table stays the default.\n"
                .to_string(),
    })
    .await;
    s.agent(AgentEvent::Done {
        input_tokens: 1_840,
        output_tokens: 312,
    })
    .await;
    s.agent(AgentEvent::TurnIdle).await;
    s.agent(AgentEvent::ContextUsage {
        used_tokens: 12_400,
        window_tokens: 128_000,
    })
    .await;
    s.shoot(0);

    // 10. `/mo` — the palette narrows to the matching command.
    s.type_text("/mo");
    s.shoot(0);

    // 11. `/model` opens the configuration panel. The real path spawns no
    // fetch without an API key; swap in the loaded lists a local server
    // would have answered with, and step down to the active model.
    s.type_text("del");
    s.submit().await;
    s.app.panel = ActivePanel::settings(ModelSheet::with_loaded_models(
        &s.app.settings.config,
        &[
            (
                Provider::OpenAi,
                vec![
                    "llama3.1:8b".to_string(),
                    "qwen2.5-coder:14b".to_string(),
                    "deepseek-r1:14b".to_string(),
                    "gemma3:12b".to_string(),
                ],
            ),
            (
                Provider::Anthropic,
                vec![
                    "claude-sonnet-4-5".to_string(),
                    "claude-haiku-4-5".to_string(),
                ],
            ),
        ],
    ));
    for _ in 0..4 {
        s.key(KeyCode::Down);
    }
    s.shoot(0);

    s.shots
}

fn docs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs")
}

fn rasterizer() -> Rasterizer {
    Rasterizer::load(&docs_dir().join("assets/fonts")).expect("vendored font loads")
}

fn write_png(img: &image::RgbImage, path: &Path) {
    img.save(path)
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

fn write_gif(frames: &[image::RgbImage], path: &Path) {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, DynamicImage, Frame};

    let file =
        std::fs::File::create(path).unwrap_or_else(|e| panic!("create {}: {e}", path.display()));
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

/// `just screenshots`: renders the tour and writes the GIF and both stills.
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

    let frames: Vec<image::RgbImage> = shots.iter().map(|s| raster.render(s)).collect();
    let docs = docs_dir();
    std::fs::create_dir_all(docs.join("screenshots")).expect("docs/screenshots");

    // The stills: the settled conversation (tool call + diff) and the panel.
    let session_frame = shots.len() - 3;
    let panel_frame = shots.len() - 1;
    write_png(
        &frames[session_frame],
        &docs.join("screenshots/session.png"),
    );
    write_png(&frames[panel_frame], &docs.join("screenshots/panel.png"));
    write_gif(&frames, &docs.join("tour.gif"));

    for name in [
        "tour.gif",
        "screenshots/session.png",
        "screenshots/panel.png",
    ] {
        let path = docs.join(name);
        let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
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
        symbols.extend(crate::glyph::SPINNER);
        symbols.push_str("⏵↑↓↳↵─│•…");
        let mut buffer = Buffer::empty(Rect::new(0, 0, 40, 1));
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
        for (a, b) in first.iter().zip(&second) {
            assert_eq!(raster.render(a).into_raw(), raster.render(b).into_raw());
        }
    }
}
