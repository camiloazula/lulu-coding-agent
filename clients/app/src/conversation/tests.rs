//! The conversation's tests: streamed answers, steps, questions, saved turns and images.
use agent::turn::ToolStatus;
use agent::AgentErrorSource;

use super::*;

fn text(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

fn step(call: &str) -> AgentEvent {
    AgentEvent::ToolStart {
        name: "read".to_string(),
        label: agent::ToolLabel {
            verb: "Read".to_string(),
            target: agent::model::LabelTarget::Path("src/lib.rs".to_string()),
        },
        args: serde_json::json!({"path": "src/lib.rs"}),
        call_id: call.to_string(),
    }
}

fn calling(verb: &str) -> AgentEvent {
    AgentEvent::ToolCalling {
        verb: Some(verb.to_string()),
    }
}

/// A second call being written under the same word (`Calling`) with
/// another verb is another scene: the critter starts its loop again, as
/// the prototype does, while the word's own age (the light on it) goes
/// on; a new word begins its scene with the word.
#[test]
fn a_call_with_another_verb_starts_the_critters_scene_again() {
    use crate::scene::{Prop, Scene};
    let (read, edit) = (Scene::Calling(Prop::Read), Scene::Calling(Prop::Edit));
    let mut conversation = Conversation::default();
    conversation.set_clock(Clock::Still);
    conversation.begin("q".to_string());
    assert_eq!(conversation.scene_ms(Scene::Reading), 0);
    conversation.advance(Duration::from_millis(400));
    assert_eq!(conversation.scene_ms(Scene::Reading), 400);

    conversation.apply(&calling("Read"));
    assert_eq!(
        conversation.scene_ms(read),
        0,
        "a new word: the scene is as old as the word"
    );
    conversation.advance(Duration::from_millis(1_000));
    assert_eq!(conversation.scene_ms(read), 1_000);
    assert_eq!(
        conversation.scene_ms(read),
        1_000,
        "asking again changes nothing"
    );

    conversation.apply(&calling("Edit"));
    assert_eq!(conversation.phase_ms(), 1_000, "the word's age goes on");
    assert_eq!(conversation.scene_ms(edit), 0, "the pencil's scene begins");
    conversation.advance(Duration::from_millis(500));
    assert_eq!(conversation.scene_ms(edit), 500);
    assert_eq!(conversation.phase_ms(), 1_500);

    // Another word begins its scene with the word.
    conversation.apply(&AgentEvent::TextDelta {
        data: "done".to_string(),
    });
    conversation.advance(Duration::from_millis(100));
    assert_eq!(conversation.scene_ms(Scene::Writing), 100);
}

/// The question about reading `path`, named as the run names it.
fn ask(call: &str, path: &str) -> AgentEvent {
    let args = serde_json::json!({ "path": path });
    AgentEvent::ApprovalRequest {
        approval_id: 1,
        tool_name: "read".to_string(),
        label: agent::capabilities_core::tool_label("read", &args),
        args,
        call_id: call.to_string(),
        session_rule: None,
        findings: Vec::new(),
    }
}

/// A gate rewrote the call and its question arrived before the rewrite:
/// the card, the waiting words and the step all name the call by the
/// arguments that would run.
#[test]
fn a_question_that_overtakes_a_rewrite_is_never_stale() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    conversation.apply(&step("c"));
    conversation.apply(&ask("c", "docs/lib.rs"));
    let question = conversation.question.as_ref().expect("asked");
    assert_eq!(question.label.text(), "Read docs/lib.rs");
    assert_eq!(conversation.waiting.as_deref(), Some("Read docs/lib.rs"));
    let started = conversation.transcript.started("c").expect("running");
    assert_eq!(started.label.text(), "Read docs/lib.rs");
    assert_eq!(started.args["path"], "docs/lib.rs");
}

/// The words of the Setting nodes the trace draws, in every turn.
fn settings_drawn(conversation: &Conversation) -> Vec<String> {
    conversation
        .trace()
        .turns
        .iter()
        .flat_map(|turn| turn.nodes.iter().map(move |node| (turn, node)))
        .filter_map(|(turn, node)| match &node.kind {
            agent::turn::trace::NodeKind::Setting(_) => Some(turn.words(node).word),
            _ => None,
        })
        .collect()
}

fn kept(session: &str, provider: Option<&str>) -> AgentEvent {
    AgentEvent::SessionSettingKept {
        session_id: session.to_string(),
        name: "effort".to_string(),
        value: "high".to_string(),
        provider: provider.map(|name| agent::ProviderName::new(name).expect("a name")),
    }
}

fn changed(session: &str) -> AgentEvent {
    AgentEvent::SessionSettingChanged {
        session_id: session.to_string(),
        name: "mode".to_string(),
        value: "bypass".to_string(),
        was: Some("auto".to_string()),
    }
}

fn finish(conversation: &mut Conversation) {
    conversation.apply(&AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    });
    conversation.apply(&AgentEvent::TurnIdle);
}

/// Through the window's own path: the session saved names the session
/// the trace follows, so another session's setting (an agent keeps one
/// for each session that chose nothing) is not drawn; after `/clear` it
/// still is not; and a setting kept for another provider's model is not
/// this session's.
#[test]
fn the_trace_draws_this_sessions_settings_only() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    finish(&mut conversation);
    conversation.apply(&AgentEvent::SessionSaved {
        session_id: "mine".to_string(),
    });
    conversation.apply(&changed("theirs"));
    conversation.apply(&kept("theirs", None));
    conversation.apply(&changed("mine"));
    assert_eq!(settings_drawn(&conversation), ["Mode changed"]);

    // `/clear`: the session's boundary, then the conversation cleared.
    conversation.apply(&AgentEvent::SessionReset {
        session_id: "mine".to_string(),
    });
    conversation.apply(&AgentEvent::SessionCleared);
    conversation.begin("again".to_string());
    conversation.apply(&kept("theirs", None));
    assert!(settings_drawn(&conversation).is_empty(), "still not theirs");

    // On a model of provider `provider_a`: a kept effort for `b` is not this
    // session's, one for `provider_a` is.
    let provider_a = agent::ProviderName::new("a").expect("a name");
    conversation.follow(Some("mine"), Some(&provider_a));
    conversation.apply(&kept("mine", Some("b")));
    conversation.apply(&kept("mine", Some("a")));
    assert_eq!(settings_drawn(&conversation), ["Effort kept"]);
}

/// A revert and a commit from the Changes tab between turns are the
/// window's own runs: drawn after the turn, as your own `!cmd` is, and
/// nothing is said to be unplaced.
#[test]
fn a_revert_and_a_commit_between_turns_are_nodes() {
    use crate::review;
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    finish(&mut conversation);
    conversation.window_run("revert-1");
    conversation.apply(&review::revert_started("revert-1", "src/lib.rs"));
    conversation.apply(&review::revert_ended(
        "revert-1",
        agent::capabilities_core::ChangeKind::Modified,
        &Ok(()),
    ));
    conversation.window_run("shell-2");
    conversation.apply(&review::shell_started(
        "shell-2",
        "git commit -m x",
        "commit x",
    ));
    conversation.apply(&review::shell_ended(
        "shell-2",
        Ok(r#"{"code":"ok","summary":"done"}"#.to_string()),
    ));
    let trace = conversation.trace();
    let turn = &trace.turns[0];
    let yours: Vec<String> = turn
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            agent::turn::trace::NodeKind::Tool(call) if call.yours => Some(call.call.id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(yours, ["revert-1", "shell-2"]);
    assert!(
        !turn
            .nodes
            .iter()
            .any(|node| matches!(node.kind, agent::turn::trace::NodeKind::Unplaced(_))),
        "nothing unplaced"
    );
}

/// The blocks of the last turn after the person's message.
fn after_message(conversation: &Conversation) -> Vec<Block> {
    let turns = conversation.turns();
    turns
        .last()
        .unwrap()
        .blocks
        .iter()
        .skip(1)
        .map(|block| (*block).clone())
        .collect()
}

#[test]
fn a_streamed_answer_is_one_text_block_and_the_turn_ends_idle() {
    let mut conversation = Conversation::default();
    conversation.begin("hello".to_string());
    assert!(conversation.running());
    conversation.apply(&text("Hi"));
    conversation.apply(&text(", **there**."));
    conversation.apply(&AgentEvent::Done {
        input_tokens: 2_400,
        output_tokens: 310,
    });
    assert_eq!(
        conversation.apply(&AgentEvent::SessionSaved {
            session_id: "s-1".to_string()
        }),
        Effect::Saved("s-1".to_string())
    );
    conversation.apply(&AgentEvent::TurnIdle);
    assert!(!conversation.running());
    let turns = conversation.turns();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].message, Some("hello"));
    assert!(turns[0].done);
    let blocks = after_message(&conversation);
    assert!(
        matches!(&blocks[0], Block::Text { text } if text == "Hi, **there**."),
        "{blocks:?}"
    );
    assert!(blocks.iter().any(|block| matches!(
        block,
        Block::Stats {
            in_tok: 2_400,
            out_tok: 310,
            ..
        }
    )));
}

#[test]
fn a_failed_step_and_a_failed_run_read_as_the_reducer_says() {
    let mut conversation = Conversation::default();
    conversation.begin("read it".to_string());
    conversation.apply(&step("a"));
    conversation.apply(&AgentEvent::ToolEnd {
        call_id: "a".to_string(),
        result: "{\"code\":\"error\",\"error\":\"no such file\"}".to_string(),
        held: None,
    });
    conversation.apply(&AgentEvent::Error {
        message: "connection refused".to_string(),
        source: AgentErrorSource::Run,
    });
    let blocks = after_message(&conversation);
    assert!(blocks.iter().any(|block| matches!(
        block,
        Block::ToolCall {
            status: ToolStatus::Error,
            ..
        }
    )));
    assert!(blocks
        .iter()
        .any(|block| matches!(block, Block::Failed { .. })));
}

#[test]
fn a_question_names_its_step_and_waits_until_the_turn_moves_on() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    conversation.apply(&step("c"));
    conversation.apply(&ask("c", "src/lib.rs"));
    assert_eq!(conversation.waiting.as_deref(), Some("Read src/lib.rs"));
    conversation.apply(&AgentEvent::TurnIdle);
    assert_eq!(conversation.waiting, None);
}

/// A saved session whose second turn has a record shows that turn as it
/// ran (its steps, its time, its graph) and the first, with none, as
/// your words and the answer; turns are matched to the record by the
/// run their messages carry.
#[test]
fn a_saved_turn_with_a_record_shows_its_steps() {
    use agent::model::Message;

    let mut live = Conversation::default();
    live.begin("first".to_string());
    live.apply(&text("One."));
    live.apply(&AgentEvent::TurnIdle);
    live.begin("second".to_string());
    live.apply(&step("c"));
    live.apply(&AgentEvent::ToolEnd {
        call_id: "c".to_string(),
        result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
        held: None,
    });
    live.apply(&text("Two."));
    live.apply(&AgentEvent::TurnIdle);
    let recorded = agent::turn::trace::Recorded::of(live.transcript(), &["r1", "r2"]);
    let run = |message: Message, run: &str| message.stamped(Some(&Arc::from(run)), None);
    let messages = [
        Message::user("first"),
        Message::assistant_text("One."),
        run(Message::user("second"), "r2"),
        run(Message::assistant_text("Two."), "r2"),
    ];
    let turns = saved_turns(&messages);
    assert_eq!(turns[1].run.as_deref(), Some("r2"));
    let mut back = Conversation::default();
    back.replay(turns, &recorded);
    let shown = back.turns();
    assert!(shown[0].saved && !shown[1].saved);
    assert_eq!((shown[0].steps, shown[1].steps), (0, 1));
    assert!(shown[1].elapsed_ms.is_some());
    let trace = back.transcript().trace();
    assert_eq!(trace.turns[0].nodes.len(), 2, "your words and the answer");
    assert!(trace.turns[1].nodes.len() > 2, "{:?}", trace.turns[1].nodes);
    assert!(!trace.turns[1].saved);
}

#[test]
fn a_saved_session_is_replayed_as_settled_turns() {
    use agent::model::Message;

    let messages = [
        Message::system("the prompt"),
        Message::user("what does the bridge do?"),
        Message::assistant_text("It hands calls to the runtime."),
        Message::user("and events?"),
        Message::assistant_text("They come back over a channel."),
    ];
    let turns = saved_turns(&messages);
    assert_eq!(turns.len(), 2);
    let mut conversation = Conversation::default();
    conversation.replay(turns, &agent::turn::trace::Recorded::default());
    assert!(!conversation.running());
    let shown = conversation.turns();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].message, Some("what does the bridge do?"));
    assert!(shown.iter().all(|turn| turn.done));
    assert!(shown[1].blocks.iter().any(|block| matches!(
        block,
        Block::Text { text } if text == "They come back over a channel."
    )));
    // Every replayed turn is the reducer's and says it shows the words
    // only; the images' list keeps one entry to a turn, before and after a
    // live turn begins.
    assert!(shown.iter().all(|turn| turn.saved));
    assert_eq!(conversation.pictures().len(), conversation.turns().len());
    conversation.begin("and now?".to_string());
    assert!(!conversation.turns()[2].saved, "a live turn is not marked");
    assert_eq!(conversation.pictures().len(), conversation.turns().len());
}

/// A saved run, as the text it is sent in with the next message.
fn saved_run(command: &str, output: &str) -> agent::model::Part {
    let run = agent::shell::ShellRun {
        block: agent::shell::local_tool_block(
            agent::turn::LOCAL_RUN,
            serde_json::json!({ "value": command }),
            ToolStatus::Done,
            output,
            None,
        ),
        during_turn: false,
        printed: false,
    };
    agent::model::Part::Text {
        content: run.for_model(1_000).into(),
    }
}

/// A `!cmd` saved into a message is no part of what you said: the bubble
/// holds your words, and the run is the step it was live, after the turn
/// before and above the message that carried it.
#[test]
fn a_saved_run_is_a_step_before_the_message_it_went_with() {
    use agent::model::{Message, Part, Role};

    let messages = [
        Message::user("first?"),
        Message::assistant_text("One."),
        Message::new(
            Role::User,
            vec![
                Part::Text {
                    content: "what is in src?".into(),
                },
                saved_run("ls src", "a.rs\nb.rs"),
            ],
        ),
        Message::assistant_text("Two files."),
    ];
    let turns = saved_turns(&messages);
    assert_eq!(turns[1].said, "what is in src?");
    assert_eq!(turns[1].runs.len(), 1);
    let mut conversation = Conversation::default();
    conversation.replay(turns, &agent::turn::trace::Recorded::default());

    let shown = conversation.turns();
    assert_eq!(shown.len(), 2, "a run is no turn of its own");
    assert_eq!(shown[1].message, Some("what is in src?"));
    let said = |turn: &TurnView<'_>| {
        turn.blocks
            .iter()
            .filter_map(|block| match block {
                Block::UserBar { text, .. } | Block::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(said(&shown[1]), ["what is in src?", "Two files."]);
    // The step is the first turn's tail, kept with it after its end.
    let step = shown[0].blocks.last().expect("a tail");
    assert!(matches!(
        step,
        Block::ToolCall { name, args, status: ToolStatus::Done, .. }
            if name == agent::turn::LOCAL_RUN && args["value"] == "ls src"
    ));
    assert_eq!(shown[0].body, shown[0].blocks.len() - 1, "not its work");
    assert_eq!(shown[0].steps, 0);
    assert_eq!(conversation.pictures().len(), shown.len());
}

/// A run saved into the first message has no turn before it: it is a step
/// of its own above the message, as it was live.
#[test]
fn a_run_saved_into_the_first_message_leads_the_conversation() {
    use agent::model::{Message, Part, Role};

    let messages = [
        Message::new(
            Role::User,
            vec![
                Part::Text {
                    content: "what is here?".into(),
                },
                saved_run("pwd", "/work"),
            ],
        ),
        Message::assistant_text("A project."),
    ];
    let mut conversation = Conversation::default();
    conversation.replay(
        saved_turns(&messages),
        &agent::turn::trace::Recorded::default(),
    );
    let shown = conversation.turns();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].message, None);
    assert!(matches!(
        shown[0].blocks.last(),
        Some(Block::ToolCall { name, .. }) if name == agent::turn::LOCAL_RUN
    ));
    assert_eq!(shown[1].message, Some("what is here?"));
    assert_eq!(conversation.pictures().len(), shown.len());
}

/// A user message with an image, as the agent records it
/// (`Message::user_with_images`, `sdk/agent/src/conversation.rs`).
fn with_image(text: &str, data: &str) -> agent::model::Message {
    agent::model::Message::user_with_images(
        text,
        vec![agent::model::Part::Image {
            media_type: "image/png".to_string(),
            data: data.into(),
        }],
    )
}

#[test]
fn a_turn_keeps_the_images_its_message_carried() {
    let image = agent::model::Part::Image {
        media_type: "image/png".to_string(),
        data: "AAAA".into(),
    };
    let mut conversation = Conversation::default();
    conversation.begin("plain".to_string());
    conversation.begin_with("see [Image #1]".to_string(), Picture::all(&[image]));
    conversation.begin_unasked();
    let pictures = conversation.pictures();
    assert_eq!(
        pictures.len(),
        conversation.turns().len(),
        "one entry a turn"
    );
    assert!(pictures[0].is_empty());
    assert_eq!(pictures[1].len(), 1);
    assert!(pictures[2].is_empty(), "a turn nobody asked for has none");
    conversation.apply(&AgentEvent::SessionCleared);
    assert!(conversation.pictures().is_empty());
}

#[test]
fn a_saved_message_replays_with_its_images() {
    use agent::model::Message;

    let messages = [
        Message::system("the prompt"),
        with_image("what is wrong in [Image #1]?", "AAAA"),
        Message::assistant_text("The margin."),
        // An image sent alone has no words.
        with_image("", "BBBB"),
        Message::assistant_text("A diagram."),
        Message::user("and now?"),
        Message::assistant_text("Nothing."),
    ];
    let turns = saved_turns(&messages);
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0].pictures.len(), 1);
    assert_eq!(turns[1].said, "");
    assert_eq!(turns[1].pictures.len(), 1);
    assert!(turns[2].pictures.is_empty());
    let mut conversation = Conversation::default();
    conversation.replay(turns, &agent::turn::trace::Recorded::default());
    let pictures = conversation.pictures();
    assert_eq!(
        pictures.len(),
        conversation.turns().len(),
        "one entry for every turn the reducer has, or a later turn draws another's images"
    );
    assert_eq!(pictures.len(), 3);
    assert_eq!(pictures.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 0]);
    assert_ne!(pictures[0][0].hash_now(), pictures[1][0].hash_now());
}

/// A session saves an image part with its message and gives it back:
/// what `/resume` reads is what the agent saved, through the memory
/// capability's own store.
#[test]
fn a_saved_session_gives_its_image_parts_back() {
    use agent::model::Message;

    let home = tempfile::tempdir().unwrap();
    let storage = agent::StorageDirs::at(home.path());
    let memory = capability_memory::MemoryCapability::in_storage(&storage).session_memory();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let saved = [
        with_image("what is in [Image #1]?", "AAAA"),
        Message::assistant_text("A cat."),
    ];
    let loaded = runtime.block_on(async {
        let id = memory.reserve_session_id(home.path()).await.unwrap();
        memory
            .save_transcript(&id, &saved, "m", &home.path().to_string_lossy())
            .await
            .unwrap();
        memory.load_transcript(&id).await.unwrap()
    });
    let turns = saved_turns(&loaded);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].said, "what is in [Image #1]?");
    assert_eq!(turns[0].pictures.len(), 1);
    assert_eq!(
        turns[0].pictures[0].hash_now(),
        Picture::all(&saved[0].parts)[0].hash_now(),
        "the same image part"
    );
}

#[test]
fn a_question_asked_before_its_step_starts_survives_the_start() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    // The real agent asks first, then announces the call.
    conversation.apply(&ask("c", "src/lib.rs"));
    conversation.apply(&step("c"));
    assert_eq!(
        conversation
            .question
            .as_ref()
            .map(|question| question.approval_id),
        Some(1)
    );
    assert_eq!(conversation.waiting.as_deref(), Some("Read src/lib.rs"));
    // Another call starting means the turn moved on.
    conversation.apply(&step("d"));
    assert!(conversation.question.is_none());
}

#[test]
fn a_still_clock_times_every_turn_at_nothing() {
    let mut conversation = Conversation::default();
    conversation.set_clock(Clock::Still);
    conversation.begin("q".to_string());
    std::thread::sleep(Duration::from_millis(5));
    conversation.apply(&AgentEvent::Done {
        input_tokens: 10,
        output_tokens: 2,
    });
    let blocks = after_message(&conversation);
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, Block::Stats { elapsed_ms: 0, .. })),
        "{blocks:?}"
    );
}
