//! Pins of what a frame of the review pane writes, tab by tab: the step or
//! page drawn, the turns its facts were read from, the front file's way to
//! its line, the image's decode and the toolbars' fields. A second frame
//! with nothing changed writes nothing; a page whose node is gone is
//! cleared at the next frame; the Steps search's field is made by the frame
//! that follows `/`, not before it.

use agent::turn::trace::{NodeId, PageTab};
use agent::AgentEvent;
use gpui::TestAppContext;
use serde_json::json;

use super::{session_of, Session, Time};
use crate::pictures::{CachedPicture, PictureSize};
use crate::views::{StepKey, Tab};

/// What a frame of the pane may write, as the pane holds it after the
/// frame, and how many frames have been drawn.
#[derive(Debug, PartialEq)]
struct PaneWrites {
    drawn: Option<(StepKey, usize, Option<PageTab>)>,
    traced: Vec<(usize, usize)>,
    reveal: Option<String>,
    fields: [bool; 3],
    renders: u64,
}

fn written(session: &Session, cx: &mut TestAppContext) -> PaneWrites {
    session.read(cx, |session_view, _| PaneWrites {
        drawn: session_view.pane.drawn_at(),
        traced: session_view.pane.traced(),
        reveal: session_view.pane.file_reveal(),
        fields: session_view.pane.fields_made(),
        renders: session_view.renders(),
    })
}

/// Draw one frame with nothing changed, and what it wrote.
fn frame(session: &Session, cx: &mut TestAppContext) -> PaneWrites {
    session.update(cx, |_, _, cx| cx.notify());
    written(session, cx)
}

/// One frame more than `before`, and the rest the same.
fn once_more(before: &PaneWrites) -> PaneWrites {
    PaneWrites {
        drawn: before.drawn.clone(),
        traced: before.traced.clone(),
        reveal: before.reveal.clone(),
        fields: before.fields,
        renders: before.renders + 1,
    }
}

/// A tool call `id` of `name` starts, on `target`, with `args`.
fn call(id: &str, name: &str, verb: &str, target: &str, args: serde_json::Value) -> AgentEvent {
    AgentEvent::ToolStart {
        name: name.to_string(),
        label: agent::ToolLabel {
            verb: verb.to_string(),
            target: agent::model::LabelTarget::Text(target.to_string()),
        },
        args,
        call_id: id.to_string(),
    }
}

/// The call `id` ends with `data`.
fn ended(id: &str, data: &serde_json::Value) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({ "code": "ok", "data": data }).to_string(),
        held: None,
    }
}

/// A turn that reads a file and runs a command, and ends.
pub(super) fn two_steps(session: &Session, cx: &mut TestAppContext) {
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    session.apply(
        cx,
        vec![
            call(
                "c1",
                "read",
                "Read",
                "src/a.rs",
                json!({ "path": "src/a.rs" }),
            ),
            ended("c1", &json!({ "lines": 3 })),
            call(
                "c2",
                "bash",
                "Run",
                "cargo test",
                json!({ "command": "cargo test" }),
            ),
            ended(
                "c2",
                &json!({ "exit": 0, "output": "test result: ok\nall passed" }),
            ),
            AgentEvent::TextDelta {
                data: "Done.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 100,
                output_tokens: 10,
            },
            AgentEvent::TurnIdle,
        ],
    );
}

/// The key of the turn's `bash` call.
fn run_key() -> StepKey {
    StepKey::Call(agent::turn::trace::CallRef {
        turn: 0,
        id: "c2".to_string(),
        nth: 0,
    })
}

#[gpui::test]
fn the_steps_tab_draws_its_step_once(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Steps, window, cx);
    });
    let first = frame(&session, cx);
    let (key, _, tab) = first.drawn.clone().expect("the last step is drawn");
    assert_eq!((key, tab), (run_key(), None));
    assert_eq!(
        first
            .traced
            .iter()
            .map(|(turn, _)| *turn)
            .collect::<Vec<_>>(),
        [0],
        "its facts read the turn"
    );
    assert_eq!(first.fields, [true, false, false], "the search's field");
    let second = frame(&session, cx);
    assert_eq!(second, once_more(&first), "the turn ended: read once");
    assert_eq!(frame(&session, cx), once_more(&second));
}

#[gpui::test]
fn a_page_draws_once_and_is_cleared_when_its_node_is_gone(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    session.update(cx, |session_view, window, cx| {
        session_view.open_step(StepKey::Turn(0), window, cx);
    });
    let page = frame(&session, cx);
    assert_eq!(
        page.drawn.as_ref().map(|(key, _, _)| key.clone()),
        Some(StepKey::Turn(0))
    );
    assert_eq!(frame(&session, cx), once_more(&page));
    // A page whose node is not in its turn: what was drawn goes at the
    // frame that draws it, and not before.
    session.update(cx, |session_view, window, cx| {
        session_view.open_step(
            StepKey::Node {
                turn: 0,
                id: NodeId(999),
            },
            window,
            cx,
        );
    });
    let gone = written(&session, cx);
    assert_eq!(gone.drawn, None, "cleared by the frame the open asked for");
    assert_eq!(gone.fields, page.fields);
    assert_eq!(frame(&session, cx), once_more(&gone));
    assert_eq!(
        session.read(cx, |session_view, _| session_view.pane_lines().len()),
        0,
        "nothing of the step before stays to search or copy"
    );
}

#[gpui::test]
fn a_clear_leaves_the_steps_tab_with_nothing_drawn(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    session.update(cx, |session_view, window, cx| {
        session_view.open_step(StepKey::Turn(0), window, cx);
    });
    assert!(frame(&session, cx).drawn.is_some());
    session.apply(cx, vec![AgentEvent::SessionCleared]);
    let cleared = written(&session, cx);
    assert_eq!((&cleared.drawn, cleared.traced.len()), (&None, 0));
    assert_eq!(frame(&session, cx), once_more(&cleared));
}

#[gpui::test]
fn the_search_field_is_made_by_the_frame_after_the_tab_opens(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    // Opened without a frame between: no field yet.
    let unmade = session
        .window
        .update(cx, |session_view, window, cx| {
            session_view.open_pane(Tab::Steps, window, cx);
            session_view.pane.fields_made()
        })
        .unwrap();
    assert_eq!(unmade, [false, false, false]);
    let drawn = written(&session, cx);
    assert_eq!(drawn.fields, [true, false, false]);
    assert_eq!(frame(&session, cx), once_more(&drawn));
}

#[gpui::test]
fn the_changes_tab_makes_its_filter_and_writes_nothing_more(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| {
        session_view.set_changes(
            vec![agent::capabilities_core::ChangedFile {
                path: "src/a.rs".to_string(),
                kind: agent::capabilities_core::ChangeKind::Modified,
                added: 1,
                removed: 1,
                writes: 1,
            }],
            cx,
        );
    });
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Changes, window, cx);
    });
    session.update(cx, |session_view, _, cx| {
        session_view.set_sides(
            &agent::capabilities_core::FileSides {
                path: "src/a.rs".to_string(),
                base: Some(b"one\n".to_vec()),
                current: Some(b"two\n".to_vec()),
                outside: agent::capabilities_core::Outside::default(),
            },
            cx,
        );
    });
    assert!(session.read(cx, |session_view, _| session_view.file_expanded("src/a.rs")));
    let first = frame(&session, cx);
    assert_eq!(first.fields, [false, true, false], "the filter's field");
    assert_eq!(first.drawn, None);
    assert_eq!(frame(&session, cx), once_more(&first));
}

#[gpui::test]
fn the_file_tab_brings_its_line_into_view_a_frame_at_a_time(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let folder = session.read(cx, |session_view, _| session_view.folder().to_path_buf());
    let text = (1..=200)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(folder.join("long.txt"), text).unwrap();
    let opened = session
        .window
        .update(cx, |session_view, window, cx| {
            session_view.open_file("long.txt", Some(150), window, cx);
            session_view.pane.file_reveal()
        })
        .unwrap();
    assert_eq!(
        opened.as_deref(),
        Some("Caret(1233)"),
        "to the line's start"
    );
    // The editor scrolls only once it is laid out: the frame of the open
    // lays it out, the next moves the caret, the one after the scroll, and
    // then a frame writes nothing.
    let shown = written(&session, cx);
    assert_eq!(shown.reveal.as_deref(), Some("Caret(1233)"));
    assert_eq!(
        shown.fields,
        [false, false, true],
        "the file's search field"
    );
    let caret = frame(&session, cx);
    assert_eq!(caret.reveal.as_deref(), Some("Raise"));
    let at = session.read(cx, |session_view, cx| {
        session_view
            .pane_file_editor()
            .map(|editor| editor.read(cx).selected_range().start)
    });
    assert_eq!(at, Some(1233), "the caret at the line's start");
    let raised = frame(&session, cx);
    assert_eq!(raised.reveal, None, "in view");
    assert_eq!(frame(&session, cx), once_more(&raised));
}

/// A PNG of one colour, `side` px square.
fn square_png(side: u32) -> agent::model::Part {
    let image = image::RgbImage::from_pixel(side, side, image::Rgb([40, 120, 200]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    agent::model::Part::Image {
        media_type: "image/png".to_string(),
        data: base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            bytes.into_inner(),
        )
        .into(),
    }
}

#[gpui::test]
fn an_image_is_decoded_by_its_first_frame_and_once(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn_with_images("look", &[square_png(8)], cx);
    });
    let picture = session.read(cx, |session_view, _| {
        session_view.conversation.pictures()[0][0].clone()
    });
    session.update(cx, |session_view, window, cx| {
        session_view.open_picture(picture, window, cx);
    });
    let slot = |session: &Session, cx: &mut TestAppContext| {
        session.read(cx, |session_view, cx| {
            let picture = session_view.pane_picture()?;
            let hash = picture.known_hash()?;
            let cache = session_view.transcript.pictures().read(cx);
            cache
                .cache()
                .get(hash, PictureSize::Full)
                .map(|cached| match cached {
                    CachedPicture::Ready(decoded) => {
                        format!("{}×{}", decoded.width, decoded.height)
                    }
                    CachedPicture::Decoding => "decoding".to_string(),
                    CachedPicture::Failed(why) => why.clone(),
                })
        })
    };
    let shown = written(&session, cx);
    assert_eq!(slot(&session, cx).as_deref(), Some("8×8"));
    assert_eq!(
        shown.fields,
        [false, false, false],
        "an image has no search"
    );
    assert_eq!(frame(&session, cx), once_more(&shown));
    assert_eq!(slot(&session, cx).as_deref(), Some("8×8"));
}
