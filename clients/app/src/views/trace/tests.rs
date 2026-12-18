//! The Trace view's state, without a window: the view switch, a press and
//! a pan, how the plane is placed and follows, the zoom and Fit, what is
//! kept, the caption, and what each kind of node opens.

use super::*;
use agent::turn::trace::{Lanes, TurnStatus};

use crate::conversation::Conversation;
use crate::theme::TextSize;
use crate::views::pane::StepKey;

/// The view starts on the chat; the switch puts the trace on and back,
/// and the trace opens following its turn until the reader moves it.
#[test]
fn the_view_switches_and_the_plane_follows_until_it_is_moved() {
    let mut state = TraceState::new();
    assert_eq!(state.view(), CentreColumn::Chat);
    state.toggle();
    assert_eq!(state.view(), CentreColumn::Trace);
    assert!(state.is_following());
    assert_eq!(state.pan(), None, "it opens where the last turn is");
    state.pan_by(0., -120.);
    assert!(!state.is_following(), "the reader moved it");
    assert_eq!(state.pan(), Some(Pan { x: 0., y: -120. }));
    state.follow_again();
    assert!(state.is_following(), "a message sent follows again");
    state.toggle();
    assert_eq!(state.view(), CentreColumn::Chat);
    // Back to the trace: it opens again, following.
    state.pan_by(10., 10.);
    state.set_view(CentreColumn::Trace);
    assert!(state.is_following());
    assert_eq!(state.pan(), None);
}

/// A press that does not move is a click on the ground: the choice is
/// cleared. A press that moves pans, and chooses nothing.
#[test]
fn a_press_on_the_ground_pans_or_clears_the_choice() {
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    state.choose(Some(NodeId(7)));
    state.press((100., 100.), false);
    assert!(!state.drag((102., 101.)), "within the slop");
    assert!(state.release(), "a click");
    assert_eq!(state.chosen(), None);

    state.choose(Some(NodeId(7)));
    state.press((100., 100.), false);
    assert!(state.drag((130., 60.)));
    assert_eq!(state.pan(), Some(Pan { x: 30., y: -40. }));
    assert!(!state.is_following());
    assert!(!state.release(), "a pan, not a click");
    assert_eq!(state.chosen(), Some(NodeId(7)), "the choice stays");
}

/// A press on a node that moves pans the plane, and its release is no
/// click; one that does not move leaves the choice to the node's click.
#[test]
fn a_press_on_a_node_pans_when_it_moves() {
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    state.press((10., 10.), true);
    assert!(!state.is_panning());
    assert!(state.drag((10., 60.)));
    assert!(state.is_panning(), "its click is no choice");
    assert_eq!(state.pan(), Some(Pan { x: 0., y: 50. }));
    assert!(!state.release());
    state.choose(Some(NodeId(3)));
    state.press((10., 10.), true);
    assert!(!state.release(), "a click on the node, not the ground");
    assert_eq!(state.chosen(), Some(NodeId(3)), "the node's click chose");
}

fn view(width: f32, height: f32) -> geometry::Viewport {
    geometry::Viewport { width, height }
}

/// A plane of one frame from the top of the plane to `foot`.
fn plane_to(foot: f32) -> Plane {
    let rect = geometry::Rect {
        x: -150.,
        y: 0.,
        width: 300.,
        height: foot,
    };
    let mut plane = Plane {
        frames: vec![geometry::FramePlace {
            nodes: 0..1,
            ..geometry::FramePlace::bare(0, rect)
        }],
        nodes: vec![geometry::NodePlace {
            turn: 0,
            node: 0,
            id: NodeId(1),
            rect: geometry::Rect {
                x: -100.,
                y: 40.,
                width: 200.,
                height: 60.,
            },
            has_in: false,
            has_out: false,
        }],
        bounds: rect,
        ..Plane::default()
    };
    plane.reindex();
    plane
}

fn show(state: &mut TraceState, plane: Plane) {
    state.placing.set_drawn(LaidOutTrace {
        turns: Vec::new(),
        plane: Rc::new(plane),
        metrics: TraceMetrics::at(Zoom::Near, TextSize::DEFAULT),
    });
}

/// The plane opens where `opening` puts it and stays there while what
/// comes changes nothing; a node that comes out of view brings it along
/// just far enough; once the reader has moved it, it stays where they
/// left it; at a new size it is placed as it was placed.
#[test]
fn the_plane_moves_by_itself_only_for_a_node_out_of_view() {
    let metrics = TraceMetrics::at(Zoom::Near, TextSize::DEFAULT);
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    show(&mut state, plane_to(300.));
    let size = view(800., 600.);
    let opened = state.settle(size);
    assert_eq!(opened, geometry::opening(&plane_to(300.), &metrics, size));
    // An event that adds no node: nothing moves.
    state.touch();
    assert_eq!(state.settle(size), opened);
    // The turn grows, still in view: nothing moves.
    show(&mut state, plane_to(400.));
    assert_eq!(state.settle(size), opened);
    // It grows out of view: the plane comes up just so far.
    show(&mut state, plane_to(900.));
    let followed = state.settle(size);
    assert_eq!(900. + followed.y, size.height - metrics.frame.pad);
    // The reader moves it; the turn grows again: it stays where it was put.
    state.pan_by(0., 100.);
    let moved = state.pan().unwrap();
    show(&mut state, plane_to(1_200.));
    assert_eq!(state.settle(size), moved);
    // A message sent follows again.
    state.follow_again();
    show(&mut state, plane_to(1_500.));
    let again = state.settle(size);
    assert_eq!(1_500. + again.y, size.height - metrics.frame.pad);
}

/// At a new size a plane that only opened opens again; one with a node
/// chosen keeps that node where it was on screen as the column narrows.
#[test]
fn a_new_size_places_the_plane_again() {
    let metrics = TraceMetrics::at(Zoom::Near, TextSize::DEFAULT);
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    show(&mut state, plane_to(300.));
    state.settle(view(800., 600.));
    let small = view(800., 200.);
    assert_eq!(
        state.settle(small),
        geometry::clamp(
            geometry::opening(&plane_to(300.), &metrics, small),
            plane_to(300.).bounds,
            small
        ),
        "opened again at the new size"
    );
    // A node chosen: the column narrows by 240 px; the spine moves
    // 120 px left, the plane 120 px right, and the node stays.
    state.settle(view(1_200., 600.));
    state.choose(Some(NodeId(1)));
    let before = state.pan().unwrap();
    let after = state.settle(view(960., 600.));
    assert_eq!(after.x, before.x + 120.);
    let screen = |width: f32, pan: Pan| width / 2. + pan.x;
    assert_eq!(
        screen(1_200., before),
        screen(960., after),
        "it did not move"
    );
    // Narrower still, where it was is past the column's edge: it comes
    // just inside, 80 px from it.
    let narrow = state.settle(view(600., 600.));
    assert_eq!(screen(600., narrow) + 100., 600. - 80.);
}

/// A turn asked for (a search hit) comes into view, and the plane stops
/// following.
#[test]
fn a_turn_asked_for_comes_into_view() {
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    let mut plane = plane_to(300.);
    plane.frames.push(geometry::FramePlace::bare(
        1,
        geometry::Rect {
            x: -150.,
            y: 2_000.,
            width: 300.,
            height: 300.,
        },
    ));
    plane.bounds.height = 2_300.;
    show(&mut state, plane);
    state.settle(view(800., 600.));
    state.reveal(0);
    let shown = state.settle(view(800., 600.));
    assert!(
        shown.y > 0. && shown.y < 100.,
        "turn 1's top in view: {shown:?}"
    );
    assert!(!state.is_following());
}

/// A node chosen that is no longer drawn (a call folded when the sixth
/// of its reply came) gives way to the card it rides in, and a node that
/// is gone is no longer chosen.
#[test]
fn a_choice_goes_with_its_node() {
    use agent::AgentEvent;
    let mut conversation = Conversation::default();
    conversation.set_clock(crate::clock::Clock::Still);
    conversation.begin("read them".to_string());
    let read = |id: &str| AgentEvent::ToolStart {
        name: "read".to_string(),
        label: agent::ToolLabel {
            verb: "Read".to_string(),
            target: agent::model::LabelTarget::Path(format!("{id}.rs")),
        },
        args: serde_json::json!({}),
        call_id: id.to_string(),
    };
    conversation.apply(&AgentEvent::RequestStart {
        n: 1,
        model: "m".to_string(),
        sent: std::sync::Arc::new(agent::sent::RequestSent::of_system("sys")),
    });
    for id in ["a", "b", "c", "d", "e"] {
        conversation.apply(&read(id));
    }
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    state.sync(&conversation, true, TextSize::DEFAULT);
    let call = state.turns()[0]
        .nodes
        .iter()
        .find(|node| node.label == "Read a.rs")
        .map(|node| node.id)
        .unwrap();
    state.choose(Some(call));
    state.sync(&conversation, true, TextSize::DEFAULT);
    assert_eq!(state.chosen(), Some(call), "still drawn");
    conversation.apply(&read("f"));
    state.touch();
    state.sync(&conversation, true, TextSize::DEFAULT);
    let fold = state.turns()[0]
        .nodes
        .iter()
        .find(|node| matches!(node.kind, agent::turn::trace::NodeKind::Fold { .. }))
        .map(|node| node.id);
    assert_eq!(state.chosen(), fold, "its fold, which it rides in now");
    assert_eq!(state.stop(), Some(call), "the stop is still the call");
    // A node taken back goes, and its stop with it.
    state.choice.choose(Some(NodeId(u64::MAX)), Some(0));
    state.touch();
    state.sync(&conversation, true, TextSize::DEFAULT);
    assert_eq!((state.chosen(), state.stop()), (None, None));
}

/// A turn that ended is read once and kept; the one that runs is read
/// again.
#[test]
fn a_turn_that_ended_is_kept() {
    use agent::AgentEvent;
    let mut conversation = Conversation::default();
    conversation.set_clock(crate::clock::Clock::Still);
    conversation.begin("first".to_string());
    conversation.apply(&AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    });
    conversation.apply(&AgentEvent::TurnIdle);
    conversation.begin("second".to_string());
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    state.sync(&conversation, true, TextSize::DEFAULT);
    assert_eq!(state.cache.kept().len(), 1, "the first turn ended");
    let first = state.turns()[0].clone();
    state.sync(&conversation, true, TextSize::DEFAULT);
    assert!(Rc::ptr_eq(&first, &state.turns()[0]), "not read again");
    assert_eq!(state.turns().len(), 2);
}

/// A conversation of `turns` turns that ended, each a request, `reads`
/// reads and a request that answered, then one that runs when `running`.
fn session(turns: usize, reads: usize, running: bool) -> Conversation {
    use agent::AgentEvent;
    let mut conversation = Conversation::default();
    conversation.set_clock(crate::clock::Clock::Still);
    let read = |id: String| AgentEvent::ToolStart {
        name: "read".to_string(),
        label: agent::ToolLabel {
            verb: "Read".to_string(),
            target: agent::model::LabelTarget::Path(format!("{id}.rs")),
        },
        args: serde_json::json!({}),
        call_id: id,
    };
    let sent = std::sync::Arc::new(agent::sent::RequestSent::of_system("sys"));
    let request = |n: u32| AgentEvent::RequestStart {
        n,
        model: "m".to_string(),
        sent: sent.clone(),
    };
    for turn in 0..turns + usize::from(running) {
        conversation.begin(format!("turn {turn}"));
        for at in 0..reads {
            let n = u32::try_from(at).unwrap() + 1;
            conversation.apply(&request(n));
            let id = format!("t{turn}-{at}");
            conversation.apply(&read(id.clone()));
            conversation.apply(&AgentEvent::ToolEnd {
                call_id: id,
                result: r#"{"code":"ok","data":{"content":"a"}}"#.to_string(),
                held: None,
            });
        }
        if turn < turns {
            conversation.apply(&request(99));
            conversation.apply(&AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            });
            conversation.apply(&AgentEvent::TurnIdle);
        }
    }
    conversation
}

/// The state on the trace of `conversation`, drawn once in `size`.
fn drawn(conversation: &Conversation, size: geometry::Viewport) -> TraceState {
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    state.placing.seen_cell().set(Some(size));
    state.sync(conversation, conversation.running(), TextSize::DEFAULT);
    state.settle(size);
    state
}

/// Draw `state` again at `size`, as a frame does.
fn frame(state: &mut TraceState, conversation: &Conversation, size: geometry::Viewport) -> Pan {
    state.sync(conversation, conversation.running(), TextSize::DEFAULT);
    state.settle(size)
}

/// A step of zoom keeps the turn at the view's middle there, from Near
/// to Mid to Far and back; a node chosen stays in view at Mid; the ends
/// are inert.
#[test]
fn a_step_of_zoom_keeps_the_readers_place() {
    let conversation = session(6, 4, false);
    let size = view(1_000., 700.);
    let mut state = drawn(&conversation, size);
    // The middle of the view on the fourth turn.
    let fourth = state.plane().unwrap().frames[3].rect;
    state.pan_by(
        0.,
        -(fourth.y + fourth.height / 2. - size.height / 2.) - state.pan().unwrap().y,
    );
    frame(&mut state, &conversation, size);
    let at_middle = |state: &TraceState| {
        let plane = state.plane().unwrap();
        plane.frame_at(size.height / 2. - state.pan().unwrap().y)
    };
    assert_eq!(at_middle(&state), Some(3));
    assert!(
        !state.step_zoom(Toward::Nearer, None),
        "Near is the nearest"
    );
    for zoom in [Zoom::Mid, Zoom::Far] {
        assert!(state.step_zoom(Toward::Farther, None));
        frame(&mut state, &conversation, size);
        assert_eq!(state.zoom(), zoom);
        assert_eq!(at_middle(&state), Some(3), "{zoom:?}");
    }
    assert!(
        !state.step_zoom(Toward::Farther, None),
        "Far is the farthest"
    );
    // A node of the first turn chosen: back at Mid it is in view.
    let first = state.turns()[0].nodes[1].id;
    state.choose(Some(first));
    assert_eq!(state.marked_turn(), Some(0), "its turn is marked at Far");
    frame(&mut state, &conversation, size);
    assert_eq!(state.chosen(), Some(first), "kept at Far");
    state.step_zoom(Toward::Nearer, None);
    frame(&mut state, &conversation, size);
    let rect = state.plane().unwrap().rect_of(first).unwrap();
    let pan = state.pan().unwrap();
    assert!(rect.y + pan.y >= 0. && rect.bottom() + pan.y <= size.height);
}

/// Fit takes the turn of the node chosen (else the one at the middle) to
/// Near when it fits, else Mid, and puts it in the middle; at Far a click
/// chooses a turn and Fit takes that one.
#[test]
fn fit_takes_the_turn_to_the_nearest_step_it_fits() {
    let conversation = session(3, 2, false);
    let size = view(1_200., 900.);
    let mut state = drawn(&conversation, size);
    state.step_zoom(Toward::Farther, None);
    state.step_zoom(Toward::Farther, None);
    frame(&mut state, &conversation, size);
    state.choose_turn(Some(1));
    assert_eq!(state.marked_turn(), Some(1));
    state.fit(None, TextSize::DEFAULT);
    frame(&mut state, &conversation, size);
    assert_eq!(state.zoom(), Zoom::Near, "a short turn fits at Near");
    let frame_rect = state.plane().unwrap().frames[1].rect;
    let top = frame_rect.y + state.pan().unwrap().y;
    assert!((top - (size.height - frame_rect.height - top)).abs() <= 1.);
    // A long turn in a short view: Mid.
    let long = session(1, 30, false);
    let mut state = drawn(&long, view(1_200., 500.));
    state.fit(None, TextSize::DEFAULT);
    frame(&mut state, &long, view(1_200., 500.));
    assert_eq!(state.zoom(), Zoom::Mid);
}

/// The `Follow` chip shows while a turn runs and the plane, moved away,
/// has its newest out of view; a press brings the newest in and follows.
#[test]
fn the_follow_chip_brings_the_newest_back() {
    let conversation = session(4, 6, true);
    let size = view(1_000., 600.);
    let mut state = drawn(&conversation, size);
    let pan = state.pan().unwrap();
    assert!(!state.wants_follow(true, pan, size), "it follows");
    state.pan_by(0., 100_000.);
    let pan = frame(&mut state, &conversation, size);
    assert!(state.wants_follow(true, pan, size));
    assert!(!state.wants_follow(false, pan, size), "no turn runs");
    state.follow_now();
    let pan = frame(&mut state, &conversation, size);
    assert!(state.is_following());
    assert!(!state.wants_follow(true, pan, size));
}

/// Only the frames, cards and edges on screen are built; the turns that
/// ended are read once and laid out once a step, and kept across steps.
#[test]
fn only_what_is_on_screen_is_built_and_kept_turns_stay_across_steps() {
    let conversation = session(30, 6, true);
    let size = view(1_000., 700.);
    let mut state = drawn(&conversation, size);
    let shown = state.shown().unwrap();
    let plane = state.plane().unwrap();
    assert!(
        shown.nodes.len() * 5 < plane.nodes.len(),
        "{}",
        shown.nodes.len()
    );
    assert!(shown.frames.len() <= 2);
    let first = state.turns()[0].clone();
    state.step_zoom(Toward::Farther, None);
    frame(&mut state, &conversation, size);
    state.step_zoom(Toward::Nearer, None);
    frame(&mut state, &conversation, size);
    assert!(Rc::ptr_eq(&first, &state.turns()[0]), "read once");
    assert_eq!(state.cache.steps_kept(), 2, "Near and Mid kept");
    assert_eq!(state.cache.kept().len(), 30);
}

/// A step that keeps the reader on an older turn, the newest out of
/// view, stops the plane following: at Mid a node that comes to the
/// running turn does not take them away, and at Far (where a block
/// never grows) the `Follow` chip shows.
#[test]
fn a_step_away_from_the_newest_stops_following() {
    use agent::AgentEvent;
    let mut conversation = session(8, 6, true);
    let size = view(1_000., 600.);
    let mut state = drawn(&conversation, size);
    // The reader goes to the top; a message sent would follow again,
    // and the plane stays where it is until a node comes.
    state.pan_by(0., 100_000.);
    frame(&mut state, &conversation, size);
    state.follow_again();
    frame(&mut state, &conversation, size);
    assert!(state.is_following());
    state.step_zoom(Toward::Farther, None);
    let kept = frame(&mut state, &conversation, size);
    assert_eq!(state.zoom(), Zoom::Mid);
    assert!(!state.is_following(), "the newest is out of view");
    conversation.apply(&AgentEvent::ToolStart {
        name: "read".to_string(),
        label: agent::ToolLabel {
            verb: "Read".to_string(),
            target: agent::model::LabelTarget::Path("more.rs".to_string()),
        },
        args: serde_json::json!({}),
        call_id: "more".to_string(),
    });
    state.touch();
    assert_eq!(frame(&mut state, &conversation, size), kept, "it stays");
    state.step_zoom(Toward::Farther, None);
    let pan = frame(&mut state, &conversation, size);
    assert_eq!(state.zoom(), Zoom::Far);
    assert!(state.wants_follow(true, pan, size), "the chip shows");
    // A step that keeps the newest in view goes on following.
    let mut state = drawn(&conversation, size);
    state.follow_now();
    let pan = frame(&mut state, &conversation, size);
    let plane = state.plane().unwrap();
    assert!(state.is_following() && geometry::newest_in_view(pan, &plane, size));
    state.step_zoom(Toward::Farther, None);
    frame(&mut state, &conversation, size);
    assert!(state.is_following(), "the newest stayed in view");
}

/// The timeline's window on a session of six turns: over the fourth
/// turn's block when the fourth turn fills the view, moving on along the
/// strip as the plane moves down, and read back as the pan it came from.
#[test]
fn the_timeline_window_is_the_part_of_the_plane_in_view() {
    let conversation = session(6, 4, false);
    let size = view(1_000., 700.);
    let state = drawn(&conversation, size);
    let plane = state.plane().unwrap();
    let metrics = state.placing.drawn().unwrap().metrics;
    let lanes: Vec<Rc<Lanes>> = state
        .turns()
        .iter()
        .map(|turn| Rc::new(Lanes::of(turn)))
        .collect();
    let clocks: Vec<(u64, bool)> = lanes
        .iter()
        .map(|lane| (lane.span_ms, lane.saved))
        .collect();
    let blocks = timeline::blocks(&clocks, 600.);
    let map = timeline::Map::of(&plane, &lanes, &blocks);
    let fourth = plane.frames[3].rect;
    let pan = Pan {
        x: 0.,
        y: (size.height / 2. - (fourth.y + fourth.height / 2.)).round(),
    };
    let window = timeline::window(&map, pan, size, &metrics, 600.);
    let middle = window.x + window.width / 2.;
    let block = blocks[3];
    assert!(
        (block.x..=block.x + block.width).contains(&middle),
        "{window:?} in {block:?}"
    );
    let lower = Pan {
        x: 0.,
        y: pan.y - 200.,
    };
    assert!(timeline::window(&map, lower, size, &metrics, 600.).x > window.x);
    let back = timeline::pan_for(&map, window.x, pan, &metrics);
    assert!((back.y - pan.y).abs() < 2., "{back:?} for {pan:?}");
}

/// A cleared conversation is back on the chat with nothing chosen.
#[test]
fn a_reset_goes_back_to_the_chat() {
    let mut state = TraceState::new();
    state.set_view(CentreColumn::Trace);
    state.choose(Some(NodeId(1)));
    state.reset();
    assert_eq!(state.view(), CentreColumn::Chat);
    assert_eq!(state.chosen(), None);
    assert!(state.is_following());
}

/// The caption goes on a press, a pan, a step of zoom or a Fit, and
/// when its node is no longer drawn.
#[test]
fn a_caption_goes_on_a_press_a_pan_or_a_zoom() {
    let acts: [fn(&mut TraceState); 4] = [
        |state| state.press((1., 1.), false),
        |state| state.pan_by(0., 10.),
        |state| {
            state.step_zoom(Toward::Farther, None);
        },
        |state| state.set_view(CentreColumn::Chat),
    ];
    for act in acts {
        let mut state = TraceState::new();
        state.set_view(CentreColumn::Trace);
        state.hover.put(CaptionTarget::Node(NodeId(1)), false);
        act(&mut state);
        assert_eq!(state.caption(), None);
    }
    // A node folded away takes its caption with it.
    let conversation = session(1, 2, false);
    let mut state = drawn(&conversation, view(1_000., 700.));
    state.hover.put(CaptionTarget::Node(NodeId(9_999)), false);
    state.touch();
    frame(&mut state, &conversation, view(1_000., 700.));
    assert_eq!(state.caption(), None);
}

/// What each kind of node opens, as the pane knows it: a call its step,
/// a thought its block, the end the turn's page, and your message, a
/// request, a fold, a wait, a hook, a cut and a saved answer a page of
/// their own; a thought with no words, and a request's text, nothing (a
/// request's page is the screenshot suite's, with its facts).
#[test]
fn each_kind_opens_its_step_or_its_page() {
    use agent::turn::trace::{
        Lane, NodeCell, NodeKind, NodeStatus, StepRef, ToolFacts, TraceNode, WalkStop,
    };
    let node = |kind: NodeKind, step: Option<StepRef>| TraceNode {
        id: NodeId(7),
        kind,
        label: String::new(),
        began_ms: 0,
        elapsed_ms: 0,
        status: NodeStatus::Done,
        request: None,
        cell: NodeCell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step,
    };
    let turn = TraceTurn {
        n: 3,
        began: std::time::SystemTime::UNIX_EPOCH,
        elapsed_ms: 0,
        tokens_in: 0,
        tokens_out: 0,
        unreported: 0,
        outcome: TurnStatus::Done,
        saved: false,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    let key = |node: TraceNode| WalkStop::of(&turn, &node).map(|stop| StepKey::of_stop(&stop));
    let call_ref = agent::turn::trace::CallRef::new(2, "c");
    let call = StepRef::Call(call_ref.clone());
    let tool = |family| {
        NodeKind::Tool(ToolFacts {
            call: call_ref.clone(),
            family,
            label: agent::ToolLabel {
                verb: "Run".to_string(),
                target: agent::model::LabelTarget::None,
            },
            size: String::new(),
            waited_ms: 0,
            rewrite: None,
            held: None,
            yours: true,
        })
    };
    assert_eq!(
        key(node(
            tool(agent::present::StepSource::Shell),
            Some(call.clone())
        )),
        Some(StepKey::Call(call_ref.clone()))
    );
    // Your own run whose row is not in the conversation has a page.
    assert_eq!(
        key(node(tool(agent::present::StepSource::Shell), None)),
        Some(StepKey::Node {
            turn: 2,
            id: NodeId(7),
        })
    );
    assert_eq!(
        key(node(
            NodeKind::Draft {
                capability: "grounding".to_string()
            },
            Some(StepRef::Block { turn: 2, at: 4 })
        )),
        Some(StepKey::Block(2, 4))
    );
    assert_eq!(
        key(node(
            NodeKind::Thinking,
            Some(StepRef::Block { turn: 2, at: 4 })
        )),
        None,
        "a thought is read on its request's Thinking tab"
    );
    assert_eq!(
        key(node(NodeKind::End(TurnStatus::Done), None)),
        Some(StepKey::Turn(2))
    );
    let page = Some(StepKey::Node {
        turn: 2,
        id: NodeId(7),
    });
    assert_eq!(
        key(node(
            NodeKind::Waiting {
                held: NodeId(3),
                asked: agent::turn::trace::Asked::default()
            },
            Some(call)
        )),
        page,
        "a wait has a page of its own"
    );
    for kind in [
        NodeKind::You,
        NodeKind::Fold { calls: Vec::new() },
        NodeKind::Hook,
        NodeKind::Context(agent::turn::trace::ContextAside::Cut),
        NodeKind::Nudge(agent::turn::trace::NudgeFacts {
            kind: agent::NudgeKind::EmptyReply,
            text: None,
            calls: Vec::new(),
        }),
        NodeKind::Setting(agent::turn::trace::Change::Kept {
            setting: agent::turn::trace::SettingName::Mode,
            value: "auto".to_string(),
        }),
        NodeKind::Unplaced(Vec::new()),
        NodeKind::Text { answer: true },
    ] {
        assert_eq!(key(node(kind, None)), page);
    }
    let mut text = node(NodeKind::Text { answer: false }, None);
    text.inside = Some(NodeId(1));
    assert_eq!(key(text), None, "a request's text is read on its page");
}
