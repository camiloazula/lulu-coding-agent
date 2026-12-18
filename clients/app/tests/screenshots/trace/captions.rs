//! The facts and the prompt: words never broken, the walk and thought boards, what was sent.

use super::*;

/// A model's id with no space in it, as local engines name their models.
const LONG_ID: &str = "mlx-community/Qwen3-30B-A3B-4bit";

/// A model's name in a script that runs on with no space, one long word.
const RUN_ON: &str = "日本語のとても長いモデルの名前はここで折り返さなければならない";

/// A turn of two requests to two models, a long id and a run-on name, the
/// first with a thought and a read: what the facts block is tried on.
fn long_names_turn() -> Vec<Beat> {
    let start = |n: u32, model: &str| AgentEvent::RequestStart {
        n,
        model: model.to_string(),
        sent: sent(),
    };
    vec![
        Beat::Events(vec![start(1, LONG_ID)]),
        wait(400),
        Beat::Events(vec![thought("The card first.")]),
        wait(1_500),
        Beat::Events(vec![called(1, 12_400, 96, 9_000, 420)]),
        Beat::Events(vec![read("a", "clients/cli/src/tui/shell.rs")]),
        wait(30),
        Beat::Events(vec![read_end("a", 212)]),
        Beat::Events(vec![start(2, RUN_ON)]),
        wait(900),
        Beat::Events(vec![text("It is in tui/shell.rs.")]),
        Beat::Events(vec![answered(2, 13_100, 148, 12_000, 380)]),
        Beat::Events(done(25_500, 244)),
    ]
}

/// The facts block never breaks a word that fits, and never leaves the
/// pane: at a 320 px pane at the largest text size and a 760 px one at the
/// smallest, on the pages of a request to a model with a long id and of one
/// to a model whose name runs on with no space, every value's box ends
/// inside the pane, and a value whose widest word is wider than its box
/// takes the row to its end (the word is wider than the row, and breaks by
/// character); two short facts share a row only in the wide pane.
pub(crate) fn the_facts_never_break_a_word(mut cx: HeadlessAppContext) {
    for (size, width) in [
        (lulu_app::theme::TextSize::MAX, 320.),
        (lulu_app::theme::TextSize::MIN, 760.),
    ] {
        cx.update(|cx| {
            let look = lulu_app::theme::look(cx).clone().with_size(size);
            lulu_app::theme::apply(look, None, cx);
        });
        let (handle, session_view) =
            trace_of(&mut cx, 1440., "which model is it?", long_names_turn());
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.set_pane_width(width, cx);
            });
        });
        for n in [1, 2] {
            let request = node_of(&mut cx, &session_view, request_node(n));
            // As a click on its card does, wherever the card is: at the
            // largest size the second is under the plane's foot.
            cx.update_window(handle.into(), |_, window, cx| {
                session_view.update(cx, |session_view, cx| {
                    session_view.press_node(request, 1, window, cx);
                });
            })
            .unwrap();
            render(&mut cx, handle);
            let (pane, facts) = (
                bounds_of(&mut cx, handle, "pane"),
                bounds_of(&mut cx, handle, "pane-facts"),
            );
            // Where a value's row ends: the block less its padding.
            let row_end = facts.right().as_f32() - 16.;
            let mut rows = Vec::new();
            let mut model = None;
            for at in 0usize.. {
                let id = ("pane-fact-value", at);
                if !has(&mut cx, handle, id) {
                    break;
                }
                let value = label_of(&mut cx, handle, id);
                let bounds = bounds_of(&mut cx, handle, id);
                let widest = cx
                    .update_window(handle.into(), |_, window, cx| {
                        let tokens = *lulu_app::theme::tokens(cx);
                        value
                            .split_whitespace()
                            .map(|word| {
                                lulu_app::theme::text_width(
                                    word,
                                    lulu_app::theme::TextRole::Meta,
                                    &tokens,
                                    window,
                                    cx,
                                )
                            })
                            .fold(0., f32::max)
                    })
                    .unwrap();
                let (left, right) = (bounds.left().as_f32(), bounds.right().as_f32());
                assert!(
                    right <= pane.right().as_f32() + 0.5,
                    "{value:?} at {width} px ends past the pane: {right} > {:?}",
                    pane.right()
                );
                assert!(
                    right - left + 0.5 >= widest || right >= row_end - 9.,
                    "{value:?} at {width} px: a word {widest} wide that fits the row, in a box {}",
                    right - left
                );
                if value == LONG_ID || value == RUN_ON {
                    model = Some((widest, right - left));
                }
                rows.push(bounds.top());
            }
            let (word, boxed) = model.expect("the model's fact");
            if width < 400. {
                assert!(
                    word > boxed,
                    "the model's name is wider than the row at 320 px, and breaks"
                );
            } else {
                assert!(word <= boxed + 0.5, "whole at 760 px");
            }
            assert!(rows.len() >= 9, "the request's facts: {rows:?}");
            let shared = rows.windows(2).any(|pair| pair[0] == pair[1]);
            assert_eq!(
                shared,
                width > 400.,
                "two to a row only with room: {rows:?}"
            );
        }
    }
}

/// Walk: the pane on the first request's page after walking there with
/// next from your message, through the Prompt node of what it was sent,
/// the request's card chosen on the plane.
pub(crate) fn walk_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let you = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::You)
    });
    let sent = node_of(&mut cx, &session_view, prompt_node);
    let first = node_of(&mut cx, &session_view, request_node(1));
    click(&mut cx, handle, card(you));
    click(&mut cx, handle, "pane-next");
    assert_eq!(
        one_selection(&mut cx, &session_view).node,
        sent,
        "what it was sent first"
    );
    assert!(has(&mut cx, handle, "pane-views"), "the Prompt node's page");
    click(&mut cx, handle, "pane-next");
    assert_eq!(one_selection(&mut cx, &session_view).node, first);
    assert_eq!(selected(&mut cx, handle, card(first)), Some(true));
    first_title_clear(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-walk", dark),
    );
}

/// A request that thought: its card marked (`sparkles` and how long it
/// thought), no card for the thought under it, its page on the Thinking tab
/// with the thought whole.
pub(crate) fn thought_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_session(&mut cx, 1440.);
    let first = node_of(&mut cx, &session_view, request_node(1));
    assert!(has(&mut cx, handle, "trace-thought"), "its card's mark");
    click(&mut cx, handle, card(first));
    assert_eq!(label_of(&mut cx, handle, ("pane-view", 1usize)), "Thinking");
    click(&mut cx, handle, ("pane-view", 1usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Thinking");
    assert_eq!(
        one_selection(&mut cx, &session_view).node,
        first,
        "still the request"
    );
    assert!(has(&mut cx, handle, ("pane-row", 0usize)), "the thought");
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-thought", dark),
    );
}

/// The facts block in a 320 px pane at the largest text size: a request's
/// facts one to a row, its model's long id broken where it must be, inside
/// the pane.
pub(crate) fn facts_narrow_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
    });
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = trace_of(&mut cx, 1440., "which model is it?", long_names_turn());
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.set_pane_width(320., cx));
    });
    let first = node_of(&mut cx, &session_view, request_node(1));
    click(&mut cx, handle, card(first));
    assert!(has(&mut cx, handle, "pane-facts"));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-facts-narrow", dark),
    );
}

/// A session of two turns this launch ran: a short one, then one whose
/// request was sent another system prompt and tool set.
fn prompt_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open(cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    for (prompt, beats) in [
        ("explain the turn reducer", short_turn()),
        ("and the trace?", updated_turn()),
    ] {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        play(cx, handle, &session_view, beats);
    }
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(cx, handle);
    (handle, session_view)
}

/// The id of the Prompt node of turn `turn` (from 0).
fn prompt_of(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    turn: usize,
) -> NodeId {
    cx.update(|cx| {
        let trace = session_view.read(cx).conversation.trace();
        trace.turns[turn]
            .nodes
            .iter()
            .find(|node| prompt_node(node))
            .expect("a Prompt node")
            .id
    })
}

/// The initial Prompt node chosen: its card on the spine between your
/// message and the request, its page on the system prompt whole (the first
/// has nothing to compare with, so no Diff).
pub(crate) fn prompt_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = trace_of(&mut cx, 1440., "explain the turn reducer", short_turn());
    let sent = node_of(&mut cx, &session_view, prompt_node);
    assert_eq!(
        label_of(&mut cx, handle, card(sent)),
        "Prompt: Initial system prompt"
    );
    click(&mut cx, handle, card(sent));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "System prompt");
    assert_eq!(
        label_of(&mut cx, handle, ("pane-view", 0usize)),
        "System prompt"
    );
    assert_eq!(selected(&mut cx, handle, ("pane-view", 0usize)), Some(true));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-prompt", dark),
    );
}

/// A later turn's Prompt node chosen, `System prompt and tools updated`,
/// the pane on its Diff: the model's line changed, the web search gone.
pub(crate) fn prompt_diff_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = prompt_session(&mut cx);
    let sent = prompt_of(&mut cx, &session_view, 1);
    assert_eq!(
        label_of(&mut cx, handle, card(sent)),
        "Prompt: System prompt and tools updated"
    );
    click(&mut cx, handle, card(sent));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Diff");
    assert!(has(&mut cx, handle, "pane-diff"));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-prompt-diff", dark),
    );
}

/// The same node on its Tools view: each tool, its description and its
/// schema.
pub(crate) fn prompt_tools_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = prompt_session(&mut cx);
    let sent = prompt_of(&mut cx, &session_view, 1);
    click(&mut cx, handle, card(sent));
    click(&mut cx, handle, ("pane-view", 2usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Tools");
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-prompt-tools", dark),
    );
    // Each tool folded to its name and the first line of its description;
    // a press opens it, and the search opens the tool a match is in.
    let rows: Vec<String> = cx.update(|cx| {
        session_view
            .read(cx)
            .pane_lines()
            .iter()
            .map(|row| row.text.clone())
            .collect()
    });
    let edit = rows.iter().position(|row| row == "edit").expect("edit");
    let expanded = |cx: &mut HeadlessAppContext, row: usize| {
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find(("pane-row", row))
                .and_then(|found| found.expanded())
        })
        .unwrap()
    };
    assert_eq!(expanded(&mut cx, 0), Some(false), "read, folded");
    assert_eq!(expanded(&mut cx, edit), Some(false));
    click(&mut cx, handle, ("pane-row", 0usize));
    assert_eq!(expanded(&mut cx, 0), Some(true), "opened by a press");
    assert_eq!(label_of(&mut cx, handle, ("pane-row", 1usize)), rows[1]);
    click(&mut cx, handle, "pane-find");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("replacing", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        expanded(&mut cx, edit),
        Some(true),
        "a match is never hidden"
    );
    // Every tool open, the view is taller than its box: the wheel scrolls
    // it inside the box.
    press_key(&mut cx, handle, "escape");
    for name in ["edit", "bash", "text_search"] {
        let at = rows.iter().position(|row| row == name).expect("a tool");
        click(&mut cx, handle, ("pane-row", at));
    }
    let body = bounds_of(&mut cx, handle, "pane-body");
    let inner = bounds_of(&mut cx, handle, "pane-content");
    assert!(
        inner.size.height > body.size.height,
        "{inner:?} in {body:?}"
    );
    let first = bounds_of(&mut cx, handle, ("pane-row", 0usize));
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::ScrollWheel(gpui_kit::ScrollWheelEvent {
                position: body.center(),
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-120.))),
                modifiers: gpui_kit::Modifiers::default(),
                touch_phase: gpui_kit::TouchPhase::Moved,
            }),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    let moved = bounds_of(&mut cx, handle, ("pane-row", 0usize));
    assert!(
        moved.origin.y < first.origin.y,
        "scrolled: {first:?} then {moved:?}, in {body:?}"
    );
    // The copy button in the box's corner holds still as it scrolls, and
    // copies the view whole, folded tools too.
    let button = bounds_of(&mut cx, handle, "pane-content-copy");
    assert!(body.contains(&button.origin), "{button:?} in {body:?}");
    click(&mut cx, handle, "pane-content-copy");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(rows.join("\n")));
}

/// What a request was sent, in the pane: a Prompt node's views each
/// searched and copied as shown; the view kept from one Prompt page to the
/// next; a request's "Sent with this request", whose rows open the Prompt
/// node through the one selection, and its context view; the walk through
/// a Prompt node; the caption says what changed, no payload.
pub(crate) fn reading_what_was_sent(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = prompt_session(&mut cx);
    let (initial, updated) = (
        prompt_of(&mut cx, &session_view, 0),
        prompt_of(&mut cx, &session_view, 1),
    );
    the_diff(&mut cx, handle, &session_view, updated);
    the_tools_view(&mut cx, handle, &session_view, initial);
    let second = a_requests_page(&mut cx, handle, &session_view, [initial, updated]);
    the_walk_through_a_prompt(&mut cx, handle, &session_view, [updated, second]);
    a_prompts_caption(&mut cx, handle, updated);
}

/// The pane's rows, as text.
fn pane_lines(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Vec<String> {
    cx.update(|cx| {
        session_view
            .read(cx)
            .pane_lines()
            .iter()
            .map(|row| row.text.clone())
            .collect()
    })
}

/// The updated Prompt node's Diff, searched and copied.
fn the_diff(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    updated: NodeId,
) {
    // The Diff, searched and copied as it is shown.
    click(cx, handle, card(updated));
    assert_eq!(one_selection(cx, session_view).node, updated);
    let facts = value_of(cx, handle, "pane-facts");
    assert!(
        facts.contains("Since: turn 1 · request 1")
            && facts.contains("Tools: 4 offered · 1 removed")
            && facts.contains("Removed: web_search"),
        "{facts}"
    );
    let diff = pane_lines(cx, session_view);
    assert!(
        diff.contains(&"− Model: deepseek-flash (cloud)".to_string()),
        "{diff:#?}"
    );
    assert!(diff.contains(&"+ Model: nemotron-3.5-lightning (local, 30B)".to_string()));
    assert!(diff.iter().any(|line| line.starts_with("− web_search")));
    click(cx, handle, "pane-find");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("nemotron", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(cx, handle, "pane-place"),
        "the search finds it in the Diff"
    );
    press_key(cx, handle, "escape");
    press_key(cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some(diff.join("\n").as_str()),
        "the view shown"
    );
}

/// The Tools view, then kept on the initial Prompt node's page.
fn the_tools_view(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    initial: NodeId,
) {
    // The Tools view: its rows are what search and copy read now.
    click(cx, handle, ("pane-view", 2usize));
    let tools = pane_lines(cx, session_view);
    assert_eq!(tools[0], "read");
    assert!(!tools.iter().any(|line| line == "web_search"), "{tools:#?}");
    press_key(cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(tools.join("\n").as_str()));
    // Kept on the next Prompt page; the first has no Diff, and the Tools
    // view stays.
    // (The first turn is above the plane's view: opened as a row of the
    // conversation opens it, through the one selection.)
    open_node(cx, handle, session_view, 0, initial);
    assert_eq!(one_selection(cx, session_view).node, initial);
    assert_eq!(value_of(cx, handle, "pane-views"), "Tools");
    assert!(pane_lines(cx, session_view)
        .iter()
        .any(|line| line == "web_search"));
    click(cx, handle, ("pane-view", 0usize));
    assert_eq!(value_of(cx, handle, "pane-views"), "System prompt");
    assert!(pane_lines(cx, session_view)
        .iter()
        .any(|line| line == "Model: deepseek-flash (cloud)"));
}

/// Each turn's request page, its rows opening the Prompt nodes; gives the
/// second turn's request.
fn a_requests_page(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    prompts: [NodeId; 2],
) -> NodeId {
    let [initial, updated] = prompts;
    // A request's page: what it was sent, a row opening its Prompt node.
    let second = cx.update(|cx| {
        let trace = session_view.read(cx).conversation.trace();
        trace.turns[1]
            .nodes
            .iter()
            .find(|node| request_node(1)(node))
            .expect("the second turn's request")
            .id
    });
    // (Below the view now, the first turn's Prompt node shown: opened as a
    // row opens it.)
    open_node(cx, handle, session_view, 1, second);
    assert!(has(cx, handle, "pane-sent"));
    assert_eq!(
        value_of(cx, handle, ("pane-sent-piece", 0usize)),
        "changed here"
    );
    assert_eq!(value_of(cx, handle, "pane-views"), "Reply");
    click(cx, handle, ("pane-view", 1usize));
    let tail = pane_lines(cx, session_view);
    assert!(tail[0].starts_with("memory · "), "{tail:#?}");
    click(cx, handle, ("pane-sent-piece", 0usize));
    assert_eq!(
        one_selection(cx, session_view).node,
        updated,
        "its Prompt node"
    );
    assert_eq!(
        pane_step(cx, session_view),
        Some(StepKey::Node {
            turn: 1,
            id: updated
        })
    );
    // The first turn's second... its only request: unchanged since? It is
    // the first: changed here, its row opening the initial node.
    let first = cx.update(|cx| {
        let trace = session_view.read(cx).conversation.trace();
        trace.turns[0]
            .nodes
            .iter()
            .find(|node| request_node(1)(node))
            .expect("the first turn's request")
            .id
    });
    open_node(cx, handle, session_view, 0, first);
    click(cx, handle, ("pane-sent-piece", 1usize));
    assert_eq!(one_selection(cx, session_view).node, initial);
    second
}

/// The walk from the second turn's message, through its Prompt node.
fn the_walk_through_a_prompt(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    stops: [NodeId; 2],
) {
    let [updated, second] = stops;
    // The walk: next from the second turn's message is its Prompt node.
    let you = cx.update(|cx| {
        let trace = session_view.read(cx).conversation.trace();
        trace.turns[1]
            .nodes
            .iter()
            .find(|node| matches!(node.kind, NodeKind::You))
            .expect("your message")
            .id
    });
    click(cx, handle, card(you));
    click(cx, handle, "pane-next");
    assert_eq!(one_selection(cx, session_view).node, updated);
    click(cx, handle, "pane-next");
    assert_eq!(one_selection(cx, session_view).node, second);
}

/// The caption on the updated Prompt node.
fn a_prompts_caption(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, updated: NodeId) {
    // The caption: what changed, in a line.
    press_key(cx, handle, "escape");
    rest_on(cx, handle, card(updated));
    let caption = label_of(cx, handle, "trace-caption");
    assert!(
        caption.starts_with("Prompt: System prompt and tools updated"),
        "{caption}"
    );
}
