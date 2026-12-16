//! Settings › Context (`app.md` §10) and the meter card's `Context details…`
//! row (§9.19), headless. The window is a real `SessionView` over a link whose
//! agent end is a few lines of the test: it answers the context report with
//! the reference's figures, `Compact` with a count and `ReloadConfig` with the
//! model it was given, and remembers what it was asked. Everything else is
//! the real chain: the page asks the agent for its report, the boxes save
//! through the SDK's call and rebuild the agent, the button runs `/compact`.
//! The boards go to `target/screenshots/` and, for the one in `golden`, are
//! compared with their reference.

use crate::Settle as _;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent::capabilities_core::budget::WindowPlan;
use agent::capabilities_core::CompactionEstimate;
use agent::config::ModelSettings;
use agent::context_report::{SYSTEM_SEGMENT, TOOLS_SEGMENT};
use agent::model::{EngineProfile, LimitSource, ModelLimits};
use agent::{
    AgentEvent, AgentOp, Config, ContextBreakdown, ContextDetail, ContextSegment, ContextSplit,
    ModelRef, HISTORY_SEGMENT,
};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::nav_sections::NavSection;
use lulu_app::sessions::SessionRow;
use lulu_app::settings::Saver;
use lulu_app::views::settings::{self, kit, SettingsSheet, Show};
use lulu_app::views::{Link, SessionView};

use super::settings::{board_config, frame, type_into, wait_until, with_registry};

#[path = "context/compacting.rs"]
mod compacting;
#[path = "context/limits.rs"]
mod limits;
pub(crate) use compacting::*;
pub(crate) use limits::*;

const SPLIT: ContextSplit = ContextSplit {
    system: 1_400,
    tools: 7_600,
    messages: 30_100,
};
const WINDOW: usize = 262_144;
const MODEL: &str = "Local Ollama:qwen3-coder";

/// What the test's agent was asked.
#[derive(Default)]
struct Seen {
    reports: AtomicUsize,
    compacts: AtomicUsize,
    /// The config of each `ReloadConfig`.
    reloads: Mutex<Vec<Config>>,
    /// The next report is not answered (the agent failed to).
    drop_next_report: std::sync::atomic::AtomicBool,
}

/// The agent's report of the reference's request: 39.1K of the window, in
/// three parts, three turns, and two of them to fold.
fn report(window: usize) -> ContextBreakdown {
    let limits = if window == 0 {
        ModelLimits::UNKNOWN
    } else {
        ModelLimits::with_window(window, LimitSource::Configured)
    };
    ContextBreakdown {
        window_tokens: window,
        used_tokens: SPLIT.total(),
        segments: vec![
            ContextSegment {
                label: HISTORY_SEGMENT.into(),
                tokens: SPLIT.messages,
            },
            ContextSegment {
                label: TOOLS_SEGMENT.into(),
                tokens: SPLIT.tools,
            },
            ContextSegment {
                label: SYSTEM_SEGMENT.into(),
                tokens: SPLIT.system,
            },
        ],
        plan: WindowPlan::compute(&limits, &EngineProfile::UNKNOWN),
        detail: ContextDetail {
            workspace_tokens: 300,
            turns: 3,
            compaction: Some(CompactionEstimate {
                folded_messages: 9,
                folded_turns: 2,
                folded_tokens: 12_300,
                summary_tokens: 1_200,
            }),
        },
    }
}

/// The board's config with `model` chosen and its window set (or not).
fn config(model: &str, window: Option<usize>) -> Config {
    let mut cfg = board_config();
    let model: ModelRef = model.parse().unwrap();
    cfg.model = Some(model.clone());
    cfg.set_model_settings(
        &model,
        ModelSettings {
            context_window: window,
            ..ModelSettings::default()
        },
    );
    cfg
}

/// What a window is set up with.
struct Setup {
    /// A session is in front.
    session: bool,
    model: &'static str,
    /// The window the config sets, and the agent reports.
    window: usize,
    /// The window has a link to the agent.
    linked: bool,
    /// The agent does not answer the first report it is asked for.
    drop_first_report: bool,
}

impl Setup {
    const REFERENCE: Self = Self {
        session: true,
        model: MODEL,
        window: WINDOW,
        linked: true,
        drop_first_report: false,
    };
}

struct Rig {
    handle: WindowHandle<Root>,
    workspace: Entity<SessionView>,
    saver: Arc<Saver>,
    seen: Arc<Seen>,
    model: ModelRef,
    dir: tempfile::TempDir,
}

/// A window with the reference's count in its meter and a link whose agent
/// end answers as the module says. Settings is not open.
fn rig(cx: &mut HeadlessAppContext, setup: &Setup) -> (Rig, settings::SettingsBackend) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let window = (setup.window > 0).then_some(setup.window);
    let cfg = config(setup.model, window);
    let model = cfg.model.clone().unwrap();
    let (mut backend, saver) = with_registry(&cfg, dir.path());
    let storage = agent::StorageDirs::at(dir.path());
    let memory = capability_memory::MemoryCapability::in_storage(&storage).session_memory();
    let (op_tx, mut ops) = tokio::sync::mpsc::channel::<AgentOp>(16);
    let seen = Arc::new(Seen::default());
    seen.drop_next_report
        .store(setup.drop_first_report, Ordering::SeqCst);
    let answers = report(setup.window);
    let heard = seen.clone();
    // The agent's end runs on the runtime; its result is not waited for.
    drop(backend.bridge.run(async move {
        while let Some(op) = ops.recv().await {
            match op {
                AgentOp::ContextReport { reply, .. } => {
                    heard.reports.fetch_add(1, Ordering::SeqCst);
                    if heard.drop_next_report.swap(false, Ordering::SeqCst) {
                        drop(reply);
                    } else {
                        let _ = reply.send(answers.clone());
                    }
                }
                AgentOp::Compact { reply, .. } => {
                    heard.compacts.fetch_add(1, Ordering::SeqCst);
                    let _ = reply.send(Ok((9, 3)));
                }
                AgentOp::ReloadConfig { cfg, reply, .. } => {
                    let model = cfg.model.clone();
                    heard.reloads.lock().unwrap().push(cfg);
                    let _ = reply.send(Ok(model));
                }
                _ => {}
            }
        }
    }));
    let link = Link {
        bridge: backend.bridge.clone(),
        op_tx: op_tx.clone(),
        memory,
        saver: saver.clone(),
    };
    let facts = Facts::new(cfg, Some(model.clone()));
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1280.), px(820.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut session_view = SessionView::new(
                    setup.linked.then_some(link),
                    None,
                    facts,
                    std::path::PathBuf::from("/Users/you/lulu-coding-agent"),
                    window,
                    cx,
                );
                session_view.hold_clock_still();
                session_view.set_sessions(
                    vec![SessionRow {
                        tree: None,
                        id: "s-1".to_string(),
                        title: "Shell card says esc skip".to_string(),
                        when: "now".to_string(),
                        age: lulu_app::sessions::Age::Today,
                        at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::days(1),
                        pinned: None,
                    }],
                    setup.session.then(|| "s-1".to_string()),
                );
                session_view.apply_events(
                    vec![AgentEvent::ContextUsage {
                        used_tokens: SPLIT.total(),
                        window_tokens: setup.window,
                        split: SPLIT,
                    }],
                    cx,
                );
                session_view
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let workspace = entity.unwrap();
    backend.op_tx = Some(op_tx);
    backend.workspace = Some(workspace.downgrade());
    let rig = Rig {
        handle,
        workspace,
        saver,
        seen,
        model,
        dir,
    };
    (rig, backend)
}

/// Open Settings on the Context page over `rig`'s window.
fn open(cx: &mut HeadlessAppContext, backend: settings::SettingsBackend) -> Entity<SettingsSheet> {
    cx.update(|cx| settings::open_with(backend, Show::section(NavSection::Context), cx))
        .expect("Settings opens on the window")
}

/// Draw until `ready`, answering what the agent sends meanwhile.
fn until(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    what: &str,
    ready: impl Fn(&mut HeadlessAppContext) -> bool,
) {
    wait_until(cx, what, |cx| {
        frame(cx, rig.handle);
        ready(cx)
    });
}

/// Draw until the agent's report is on the page.
fn until_reported(cx: &mut HeadlessAppContext, rig: &Rig) {
    until(cx, rig, "the report on the page", |cx| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find("context-trigger").is_some()
        })
        .unwrap()
    });
}

fn label(cx: &mut HeadlessAppContext, rig: &Rig, id: impl Into<gpui_kit::ElementId>) -> String {
    super::sidebar::label_of(cx, rig.handle, id)
}

fn status(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>) -> String {
    cx.update(|cx| {
        settings
            .read(cx)
            .status()
            .map(|(_, words)| words.clone())
            .unwrap_or_default()
    })
}

fn value_of(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, id: &str) -> String {
    cx.update(|cx| {
        settings
            .read(cx)
            .input_of(id)
            .expect("the box is drawn")
            .read(cx)
            .value()
            .to_string()
    })
}

/// The rows of Context the sheet's search finds for `query`.
fn finds(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    settings: &Entity<SettingsSheet>,
    query: &str,
) -> Vec<String> {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        settings.update(cx, |sheet, cx| sheet.set_search(query, window, cx));
    })
    .unwrap();
    frame(cx, rig.handle);
    let rows = cx.update(|cx| {
        settings
            .read(cx)
            .found()
            .into_iter()
            .filter(|hit| hit.section == NavSection::Context)
            .map(|hit| hit.row)
            .collect()
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        settings.update(cx, |sheet, cx| sheet.set_search("", window, cx));
    })
    .unwrap();
    rows
}

/// Every check of this page but its boards, in one go (`cargo test -p
/// lulu-app --test screenshots -- context`).
pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    the_card_opens_the_context_page(context());
    the_page_reads_the_agents_report_and_compacts(context());
    a_limit_is_saved_for_the_sessions_model(context());
    with_no_session_the_page_is_the_limits_alone(context());
    the_index_and_the_context_page_agree_with_a_session(context());
    a_blank_box_says_what_is_in_force_and_ignored_values_are_refused(context());
    a_project_cannot_override_a_limit(context());
    compacting_runs_once_and_says_so_in_one_place(context());
    compacting_with_no_link_says_so(context());
    the_compact_row_waits_for_the_report_and_a_failed_ask_is_retried(context());
}
