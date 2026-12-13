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
use lulu_app::sections::Section;
use lulu_app::sessions::SessionRow;
use lulu_app::settings::Saver;
use lulu_app::views::settings::{self, kit, SettingsSheet, Show};
use lulu_app::views::{Link, SessionView};

use super::settings::{board_config, frame, type_into, wait_until, with_registry};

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
fn rig(cx: &mut HeadlessAppContext, setup: &Setup) -> (Rig, settings::Backend) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let window = (setup.window > 0).then_some(setup.window);
    let cfg = config(setup.model, window);
    let model = cfg.model.clone().unwrap();
    let (mut backend, saver) = with_registry(&cfg, dir.path());
    let storage = agent::StorageDirs::at(dir.path());
    let memory = capability_memory::MemoryCapability::in_storage(&storage).handle();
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
                let mut ws = SessionView::new(
                    setup.linked.then_some(link),
                    None,
                    facts,
                    std::path::PathBuf::from("/Users/you/lulu-coding-agent"),
                    window,
                    cx,
                );
                ws.hold_clock_still();
                ws.set_sessions(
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
                ws.apply_events(
                    vec![AgentEvent::ContextUsage {
                        used_tokens: SPLIT.total(),
                        window_tokens: setup.window,
                        split: SPLIT,
                    }],
                    cx,
                );
                ws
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
fn open(cx: &mut HeadlessAppContext, backend: settings::Backend) -> Entity<SettingsSheet> {
    cx.update(|cx| settings::open_with(backend, Show::section(Section::Context), cx))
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
            .filter(|hit| hit.section == Section::Context)
            .map(|hit| hit.row)
            .collect()
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        settings.update(cx, |sheet, cx| sheet.set_search("", window, cx));
    })
    .unwrap();
    rows
}

/// The meter's card has one row under its parts, behind the gear, under a
/// rule; a press on it closes the card and opens Settings on the Context
/// page. The card says it as its model does.
pub(crate) fn the_card_opens_the_context_page(mut cx: HeadlessAppContext) {
    let (rig, _) = rig(&mut cx, &Setup::REFERENCE);
    let handle = rig.handle;
    let card = cx.update(|cx| rig.workspace.read(cx).meter_card());
    assert_eq!(card.details, "Context details…");
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("meter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, _| {
        let (panel, rows) = (
            window.find("meter-card").bounds(),
            window.find("meter-card-rows").bounds(),
        );
        let (footer, row) = (
            window.find("meter-card-footer").bounds(),
            window.find("meter-card-details"),
        );
        assert_eq!(row.label(), Some("Context details…"));
        let row = row.bounds();
        assert!(rows.bottom() <= footer.top(), "under the parts");
        assert!(
            row.top() > footer.top(),
            "under the rule, which starts the footer"
        );
        assert!(
            panel.contains(&row.origin) && row.bottom() <= panel.bottom(),
            "inside the card"
        );
        // Inset as a menu item is, the same room at its sides and its foot
        // (the card's 1 px border aside), and its gear in line with the parts.
        let (left, right, foot) = (
            row.left() - panel.left(),
            panel.right() - row.right(),
            panel.bottom() - row.bottom(),
        );
        assert!(
            (left - right).abs() < px(0.5) && (left - foot).abs() < px(0.5),
            "the same inset all round: {left:?} {right:?} {foot:?}"
        );
        assert!(left < px(8.), "a menu's inset, not the card's: {left:?}");
        let swatch = window.find("meter-card-row-0").bounds();
        let gear = window.find("meter-card-details-gear").bounds();
        assert!(
            (gear.left() - swatch.left()).abs() < px(0.5),
            "the gear lines up with the swatches: {gear:?} {swatch:?}"
        );
    })
    .unwrap();

    cx.update_window(handle.into(), |_, window, cx| {
        window.click("meter-card-details", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.settle();
    frame(&mut cx, handle);
    assert!(
        !cx.update(|cx| rig.workspace.read(cx).meter_card_open()),
        "a press closes the card"
    );
    let sheet = cx
        .update(|cx| settings::current(cx))
        .expect("it opened Settings");
    cx.update(|cx| assert_eq!(sheet.read(cx).section(), Section::Context));
}

/// With a session in front the page reads the agent's report: the card's
/// figures, how the window was known, the parts with their notes, the plan,
/// where it compacts and what compacting frees; the button runs `/compact`
/// and the sheet says how it ended; a switch row turns compaction off through
/// the Capabilities page's save.
pub(crate) fn the_page_reads_the_agents_report_and_compacts(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    assert!(rig.seen.reports.load(Ordering::SeqCst) >= 1);

    let said = |cx: &mut HeadlessAppContext, id: &'static str| label(cx, &rig, id);
    assert_eq!(said(&mut cx, "context-percent"), "14%");
    assert_eq!(said(&mut cx, "context-used"), "~39.1K / 262K");
    assert_eq!(
        said(&mut cx, "context-window-known"),
        "Window: 262,144 tokens, set in config"
    );
    for (at, want) in [
        "System prompt: ~1.4K",
        "Tool definitions: ~7.6K",
        "Messages: ~30.1K",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(label(&mut cx, &rig, ("context-part", at)), want);
    }
    let plan = |cx: &mut HeadlessAppContext, at: usize| label(cx, &rig, ("context-plan", at));
    assert!(plan(&mut cx, 0).starts_with("Reply room: "));
    assert!(plan(&mut cx, 1).starts_with("Thinking allowance: "));
    assert!(plan(&mut cx, 2).starts_with("Tool result cap: "));
    assert!(said(&mut cx, "context-trigger").starts_with("Compacts itself at ~"));
    // The bar is the card's: three segments, each its share of the window.
    cx.update_window(rig.handle.into(), |_, window, _| {
        let bar = window.find("context-bar").bounds();
        for (at, tokens) in [SPLIT.system, SPLIT.tools, SPLIT.messages]
            .into_iter()
            .enumerate()
        {
            let segment = window
                .find(gpui_kit::SharedString::from(format!("context-bar-{at}")))
                .bounds();
            let want = bar.size.width.as_f32() * tokens as f32 / WINDOW as f32;
            assert!(
                (segment.size.width.as_f32() - want).abs() < 1.,
                "segment {at}: {} wide, want {want}",
                segment.size.width.as_f32()
            );
        }
    })
    .unwrap();

    // The limits: the box holds what is set and the others say what
    // automatic gives; the model they are for is the session's.
    assert_eq!(value_of(&mut cx, &settings, "m.context-window"), "262144");
    let placeholder = |cx: &mut HeadlessAppContext, key: &str| {
        cx.update(|cx| settings.read(cx).placeholder_of(key))
            .unwrap()
    };
    assert!(placeholder(&mut cx, "m.context-reply").starts_with("automatic · "));

    // The search lists the row that compacts, for there is a session.
    let found = finds(&mut cx, &rig, &settings, "compact");
    for row in ["Compact the conversation", "compaction"] {
        assert!(found.iter().any(|found| found == row), "{row}: {found:?}");
    }

    // `Compact now` runs `/compact` and the sheet says how it ended; the
    // report is asked for again.
    let asked = rig.seen.reports.load(Ordering::SeqCst);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("context-compact-button", cx);
    })
    .unwrap();
    wait_until(&mut cx, "the compaction", |cx| {
        frame(cx, rig.handle);
        rig.seen.compacts.load(Ordering::SeqCst) == 1
            && status(cx, &settings) == agent::present::compacted(9, 3)
    });
    until(&mut cx, &rig, "the report to be asked again", |_| {
        rig.seen.reports.load(Ordering::SeqCst) > asked
    });

    // The switch is the Capabilities page's row and save.
    let switch = "context-compaction-switch";
    assert!(
        cx.update_window(rig.handle.into(), |_, window, _| window
            .try_find(switch)
            .is_some())
            .unwrap(),
        "the compaction row is drawn"
    );
    // It is under the fold: the page scrolls to its end first.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.scroll(
            "context",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-4000.))),
            cx,
        );
    })
    .unwrap();
    frame(&mut cx, rig.handle);
    cx.update_window(rig.handle.into(), |_, window, cx| window.click(switch, cx))
        .unwrap();
    frame(&mut cx, rig.handle);
    assert!(
        rig.saver
            .config()
            .capabilities
            .get("compaction")
            .is_some_and(|entry| !entry.enabled),
        "turned off, through the Capabilities page's save"
    );
}

/// A limit's box saves as it is left, through the terminal's call, and
/// rebuilds the agent: `max_tokens` lands under the model's settings in the
/// file and in the config the agent was handed. A value that is not a number
/// is refused in the SDK's words; an empty box clears the setting.
pub(crate) fn a_limit_is_saved_for_the_sessions_model(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    let stored = |rig: &Rig| rig.saver.config().model_settings(&rig.model);

    type_into(&mut cx, rig.handle, &settings, "m.context-reply", "4096");
    until(&mut cx, &rig, "the save", |cx| {
        status(cx, &settings)
            == agent::present::limit_saved(
                agent::model_ops::settings::Field::MaxTokens,
                MODEL,
                "4096",
            )
    });
    assert_eq!(stored(&rig).max_tokens, Some(4096));
    assert_eq!(
        stored(&rig).context_window,
        Some(WINDOW),
        "the other limits are as they were"
    );
    let handed = rig.seen.reloads.lock().unwrap().last().cloned().unwrap();
    assert_eq!(handed.model_settings(&rig.model).max_tokens, Some(4096));
    let file = std::fs::read_to_string(rig.dir.path().join("config.yaml")).unwrap();
    assert!(file.contains("max_tokens: 4096"), "{file}");
    assert_eq!(value_of(&mut cx, &settings, "m.context-reply"), "4096");

    type_into(&mut cx, rig.handle, &settings, "m.context-reply", "lots");
    until(&mut cx, &rig, "the refusal", |cx| {
        status(cx, &settings)
            == agent::present::setting_refused(
                agent::model_ops::settings::Field::MaxTokens,
                agent::model_ops::settings::Refusal::NotANumber,
            )
    });
    assert_eq!(stored(&rig).max_tokens, Some(4096), "nothing was saved");
    assert_eq!(
        value_of(&mut cx, &settings, "m.context-reply"),
        "4096",
        "the saved value is shown again"
    );

    type_into(&mut cx, rig.handle, &settings, "m.context-reply", "");
    until(&mut cx, &rig, "the clear", |_| {
        stored(&rig).max_tokens.is_none()
    });
}

/// With no session in front the page has no session block and no
/// `Compact` row, and the limits are the default model's; the search lists the
/// row only with a session, and a model-less config has no limits to set.
pub(crate) fn with_no_session_the_page_is_the_limits_alone(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            session: false,
            ..Setup::REFERENCE
        },
    );
    // The window's model counts as the session's only with a session: the
    // palette and the sheet read the one answer.
    assert_eq!(
        cx.update(|cx| rig.workspace.read(cx).settings_front()),
        settings::index::Front::default()
    );
    let settings = open(&mut cx, backend);
    frame(&mut cx, rig.handle);
    frame(&mut cx, rig.handle);
    cx.update_window(rig.handle.into(), |_, window, _| {
        for id in ["context-headline", "context-compact", "context-bar"] {
            assert!(window.try_find(id).is_none(), "{id} needs a session");
        }
        for id in ["context-window", "context-reply", "context-thinking"] {
            assert!(window.try_find(id).is_some(), "{id} is drawn");
        }
    })
    .unwrap();
    assert!(
        label(&mut cx, &rig, "context-limits-note").contains("the default model"),
        "{}",
        label(&mut cx, &rig, "context-limits-note")
    );
    assert!(
        !finds(&mut cx, &rig, &settings, "compact")
            .iter()
            .any(|row| row == "Compact the conversation"),
        "it is drawn for a session only"
    );
    assert!(
        finds(&mut cx, &rig, &settings, "window")
            .iter()
            .any(|row| row == "Context window"),
        "the limits are listed without a session"
    );
}

/// The index and the page agree on the Context section, with a session in
/// front (the one the generic check draws has none): every row or field the
/// page draws is in the index under its label, and every row the index
/// names for it is drawn, the boxes included.
pub(crate) fn the_index_and_the_context_page_agree_with_a_session(mut cx: HeadlessAppContext) {
    use settings::index::{self, Place};
    use settings::kit::Part;
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let registry = backend.integrations.clone().unwrap().registry;
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    let drawn = kit::recording(|| frame(&mut cx, rig.handle)).1;
    let config = rig.saver.config();
    let all = index::settings(
        &config,
        &rig.saver.global(),
        Some(&registry),
        &settings::skills::Found::default(),
        &settings::plugins::Found::default(),
        "~/.lulu",
        index::Front {
            session: true,
            model: true,
        },
    );
    let rows: Vec<_> = all
        .iter()
        .filter(|setting| setting.section == Section::Context)
        .filter_map(|setting| match &setting.show.place {
            Place::Row(spot) => Some((setting, spot)),
            _ => None,
        })
        .collect();
    assert!(rows.len() >= 5, "{} rows", rows.len());
    for part in drawn
        .iter()
        .filter(|part| matches!(part.part, Part::Row | Part::Field | Part::Heading))
    {
        assert!(
            rows.iter()
                .any(|(setting, spot)| spot.id == part.id && setting.name == part.label),
            "the page draws {:?} ({}) that the index does not name",
            part.id,
            part.label
        );
    }
    for (setting, spot) in &rows {
        assert!(
            drawn.iter().any(|part| part.id == spot.id),
            "the index names {:?} ({}), which the page does not draw",
            spot.id,
            setting.name
        );
        if let Some(key) = &spot.field {
            assert!(
                cx.update(|cx| settings.read(cx).input_of(key)).is_some(),
                "{:?} names the box {key}",
                spot.id
            );
        }
    }
    assert!(
        rows.iter().any(|(setting, _)| setting.name == "compaction"),
        "the capability's own row is on the page too"
    );
}

/// A blank box's hint is what is in force once it is blank: with the window
/// set, the reply room's placeholder is the room the plan holds for that
/// window, the very figure the page's Reply room row shows. Values the
/// resolver would ignore are refused, in words that say why, and save nothing.
pub(crate) fn a_blank_box_says_what_is_in_force_and_ignored_values_are_refused(
    mut cx: HeadlessAppContext,
) {
    use agent::model_ops::settings::{Field, Refusal};
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    let plan = report(WINDOW).plan;
    let placeholder = |cx: &mut HeadlessAppContext, key: &str| {
        cx.update(|cx| settings.read(cx).placeholder_of(key))
            .unwrap()
    };
    assert_eq!(
        placeholder(&mut cx, "m.context-reply"),
        format!("automatic · {}", agent::present::exact_tokens(plan.reply)),
        "the room the set window gives, the figure the plan row shows"
    );
    let shown = label(&mut cx, &rig, ("context-plan", 0usize));
    assert!(
        shown.ends_with(&format!(
            "{} tokens",
            agent::present::exact_tokens(plan.reply)
        )),
        "{shown}"
    );

    let stored = |rig: &Rig| rig.saver.config().model_settings(&rig.model);
    for (key, text, field, refusal) in [
        ("m.context-reply", "0", Field::MaxTokens, Refusal::Zero),
        (
            "m.context-thinking",
            "0",
            Field::ReasoningBudget,
            Refusal::Zero,
        ),
        (
            "m.context-window",
            "100000001",
            Field::ContextWindow,
            Refusal::ImplausibleWindow,
        ),
    ] {
        type_into(&mut cx, rig.handle, &settings, key, text);
        until(&mut cx, &rig, "the refusal", |cx| {
            status(cx, &settings) == agent::present::setting_refused(field, refusal)
        });
    }
    assert_eq!(stored(&rig).max_tokens, None);
    assert_eq!(stored(&rig).reasoning_budget, None);
    assert_eq!(stored(&rig).context_window, Some(WINDOW));
}

/// A project's config cannot set the window, the reply room or the thinking
/// budget: the loader keeps them to the user's own file. With a project file
/// in the session's folder that tries to, a save is the plain one, the typed
/// value is in force, and nothing of the project's file is copied into the
/// user's.
pub(crate) fn a_project_cannot_override_a_limit(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(folder.path().join(".lulu")).unwrap();
    std::fs::write(
        folder.path().join(".lulu/config.yaml"),
        "providers:\n  \"Local Ollama\":\n    models:\n      qwen3-coder:\n        context_window: 16384\n        max_tokens: 64\n        temperature: 0.9\n",
    )
    .unwrap();
    let project = agent::model_ops::settings::project_settings(folder.path(), &rig.model);
    assert_eq!(project.temperature, Some(0.9), "the file is read");
    assert_eq!(
        project.context_window, None,
        "and the window is not honoured"
    );
    let op_tx = backend.op_tx.clone().unwrap();
    rig.saver.add_agent(op_tx, folder.path().to_path_buf());
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    type_into(&mut cx, rig.handle, &settings, "m.context-window", "65536");
    until(&mut cx, &rig, "the save", |cx| {
        status(cx, &settings)
            == agent::present::limit_saved(
                agent::model_ops::settings::Field::ContextWindow,
                MODEL,
                "65536",
            )
    });
    let user = rig.saver.global().model_settings(&rig.model);
    assert_eq!(user.context_window, Some(65_536));
    assert_eq!(user.temperature, None, "nothing of the project's is copied");
    assert_eq!(
        rig.saver.config().model_settings(&rig.model).context_window,
        Some(65_536),
        "no project value is in force instead"
    );
}

/// `Compact now` is replaced by a word while the compaction runs (one is sent,
/// not two), and the sheet says how it ended in the sheet's status line alone.
pub(crate) fn compacting_runs_once_and_says_so_in_one_place(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("context-compact-button", cx);
        window.render_frame(cx);
        // While it runs the button is not there to be pressed again.
        assert!(window.try_find("context-compact-button").is_none());
        assert!(window.try_find("context-compacting").is_some());
    })
    .unwrap();
    until(&mut cx, &rig, "the compaction", |cx| {
        status(cx, &settings) == agent::present::compacted(9, 3)
    });
    cx.update_window(rig.handle.into(), |_, window, _| {
        assert!(window.try_find("context-compacting").is_none());
    })
    .unwrap();
    assert_eq!(
        rig.seen.compacts.load(Ordering::SeqCst),
        1,
        "one compaction is sent"
    );
}

/// With no link to the agent, `Compact now` says so, and does not re-enter the
/// sheet's own update.
pub(crate) fn compacting_with_no_link_says_so(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            linked: false,
            ..Setup::REFERENCE
        },
    );
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("context-compact-button", cx);
    })
    .unwrap();
    until(&mut cx, &rig, "the refusal", |cx| {
        status(cx, &settings) == "Compacting is not available here."
    });
    assert_eq!(rig.seen.compacts.load(Ordering::SeqCst), 0);
}

/// The compact row is drawn as soon as a session is in front, before the
/// agent's report, and a report the agent failed to give is asked for again at
/// the next draw.
pub(crate) fn the_compact_row_waits_for_the_report_and_a_failed_ask_is_retried(
    mut cx: HeadlessAppContext,
) {
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            drop_first_report: true,
            ..Setup::REFERENCE
        },
    );
    let settings = open(&mut cx, backend);
    wait_until(&mut cx, "the first ask", |cx| {
        frame(cx, rig.handle);
        rig.seen.reports.load(Ordering::SeqCst) >= 1
    });
    cx.update_window(rig.handle.into(), |_, window, _| {
        assert!(
            window.try_find("context-compact").is_some(),
            "the row is drawn with no report"
        );
        assert!(window.try_find("context-compact-button").is_none());
        assert!(window.try_find("context-trigger").is_none());
    })
    .unwrap();
    // The next draw asks again, and the report lands.
    cx.update(|cx| settings.update(cx, |_, cx| cx.notify()));
    until_reported(&mut cx, &rig);
    assert!(rig.seen.reports.load(Ordering::SeqCst) >= 2);
    cx.update_window(rig.handle.into(), |_, window, _| {
        assert!(window.try_find("context-compact-button").is_some());
    })
    .unwrap();
}

/// The page's board: the reference's session, its headline, parts, plan and
/// compaction, the limits and the switch.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let _settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    super::settings::save(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-settings-context", dark),
    );
}

/// The page crowded: a model with a long name, a window nobody knows (no
/// percent, the count alone), and the same page with no session. Nothing
/// leaves the page's width, and both are drawn for review.
pub(crate) fn crowded(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let long = "Local Ollama:Qwen3-Coder-480B-A35B-Instruct-FP8-Dynamic-Long-Context-Preview";
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            session: true,
            model: long,
            window: 0,
            ..Setup::REFERENCE
        },
    );
    let _settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    assert_eq!(label(&mut cx, &rig, "context-percent"), "~39.1K");
    cx.update_window(rig.handle.into(), |_, window, _| {
        let page = window.find("context").bounds();
        for id in [
            "context-limits-note",
            "context-window-known",
            "context-trigger",
        ] {
            let found = window.find(id).bounds();
            assert!(
                found.right() <= page.right() && found.left() >= page.left(),
                "{id} stays inside the page"
            );
        }
        for at in 0..3usize {
            let part = window.find(("context-part", at)).bounds();
            assert!(part.right() <= page.right(), "part {at} stays inside");
        }
        assert!(
            window.try_find("context-bar-0").is_some(),
            "the bar fills with what is used when the window is unknown"
        );
    })
    .unwrap();
    super::settings::save(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-settings-context-crowded", dark),
    );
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
