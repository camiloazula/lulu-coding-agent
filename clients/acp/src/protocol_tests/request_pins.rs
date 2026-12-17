//! Each kind of message `serve_on` answers, sent once as the editor's raw
//! JSON, pinned whole before its handlers are cut into a function each:
//! what each request is answered, an error's code and words included, and
//! that a request or notification it does not know leaves the connection
//! serving.

use agent_client_protocol::UntypedMessage;

use super::*;

/// A session saved before the requests, for `session/list` and
/// `session/load` to find.
const OLD: &str = "20250101-000000-old";

/// What `method` with `params` was answered: its result as JSON, or the
/// error's code, words and data.
async fn answer(
    cx: &ConnectionTo<Agent>,
    method: &str,
    params: serde_json::Value,
) -> Result<String> {
    let result = cx
        .send_request(UntypedMessage::new(method, params)?)
        .block_task()
        .await;
    Ok(match result {
        Ok(mut value) => {
            // A saved session's time is the clock's.
            if let Some(sessions) = value
                .get_mut("sessions")
                .and_then(serde_json::Value::as_array_mut)
            {
                for session in sessions {
                    session["updatedAt"] = json!("_");
                }
            }
            format!("{method} -> {value}\n")
        }
        Err(error) => format!(
            "{method} -> error {} {:?} {}\n",
            i32::from(error.code),
            error.message,
            error.data.unwrap_or_default()
        ),
    })
}

/// Every kind of request `serve_on` registers, once, then one it does not:
/// the answers in order, the harness's folder as `<dir>` and lulu's version
/// as `<version>`.
#[tokio::test]
async fn each_kind_of_request_is_answered_as_stated() {
    let (seen, harness) = run(
        Script::new().on("hello", Turn::says("Hi.").done()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            harness
                .store
                .save_transcript(
                    OLD,
                    &[Message::user("old")],
                    "openai:alpha",
                    &harness.dir.0.to_string_lossy(),
                )
                .await
                .map_err(|error| util::internal_error(error.to_string()))?;
            let cwd = harness.dir.0.to_string_lossy().into_owned();
            let mut seen = answer(
                &cx,
                "initialize",
                json!({ "protocolVersion": 1, "clientCapabilities": {} }),
            )
            .await?;
            let opened = cx
                .send_request(UntypedMessage::new(
                    "session/new",
                    json!({ "cwd": cwd, "mcpServers": [] }),
                )?)
                .block_task()
                .await?;
            seen = seen + "session/new -> " + &opened.to_string() + "\n";
            let session = opened["sessionId"].clone();
            seen.push_str(&answer(&cx, "session/list", json!({})).await?);
            seen.push_str(
                &answer(
                    &cx,
                    "session/load",
                    json!({ "sessionId": OLD, "cwd": cwd, "mcpServers": [] }),
                )
                .await?,
            );
            for mode in ["auto", "nonsense"] {
                seen.push_str(
                    &answer(
                        &cx,
                        "session/set_mode",
                        json!({ "sessionId": session, "modeId": mode }),
                    )
                    .await?,
                );
            }
            for (config, value) in [("effort", "high"), ("nonsense", "on")] {
                seen.push_str(
                    &answer(
                        &cx,
                        "session/set_config_option",
                        json!({ "sessionId": session, "configId": config, "value": value }),
                    )
                    .await?,
                );
            }
            seen.push_str(
                &answer(
                    &cx,
                    "session/prompt",
                    json!({ "sessionId": session, "prompt": [{ "type": "text", "text": "hello" }] }),
                )
                .await?,
            );
            // A cancel with no prompt running, and a notification lulu does
            // not know: neither is answered, and the connection serves on.
            cx.send_notification(UntypedMessage::new(
                "session/cancel",
                json!({ "sessionId": session }),
            )?)?;
            cx.send_notification(UntypedMessage::new("_lulu/unknown", json!({}))?)?;
            seen.push_str(&answer(&cx, "_lulu/unknown", json!({})).await?);
            seen.push_str(&answer(&cx, "session/list", json!({})).await?);
            Ok(seen)
        },
    )
    .await;
    let dir = serde_json::to_string(&harness.dir.0.to_string_lossy()).unwrap();
    let seen = seen
        .replace(dir.trim_matches('"'), "<dir>")
        .replace(env!("CARGO_PKG_VERSION"), "<version>");
    assert_eq!(seen, ANSWERS);
}

const ANSWERS: &str = r#"initialize -> {"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false,"embeddedContext":true},"mcpCapabilities":{"http":false,"sse":false},"sessionCapabilities":{"list":{}},"auth":{}},"authMethods":[],"agentInfo":{"name":"lulu","version":"<version>"}}
session/new -> {"sessionId":"20260101-000000-proto-test-0000","modes":{"currentModeId":"manual","availableModes":[{"id":"manual","name":"Manual","description":"Asks before anything that changes the machine or reads beyond the workspace."},{"id":"auto","name":"Auto","description":"Safe shell lines and file writes run, risky ones ask; a model screens the rest."},{"id":"bypass","name":"Bypass","description":"Never ask. Refuses lines that delete, wipe a disk or stop the system."}]},"configOptions":[{"id":"mode","name":"Permission mode","description":"What lulu may do without asking","category":"mode","type":"select","currentValue":"manual","options":[{"value":"manual","name":"Manual","description":"Asks before anything that changes the machine or reads beyond the workspace."},{"value":"auto","name":"Auto","description":"Safe shell lines and file writes run, risky ones ask; a model screens the rest."},{"value":"bypass","name":"Bypass","description":"Never ask. Refuses lines that delete, wipe a disk or stop the system."}]},{"id":"model","name":"Model","description":"The model lulu uses for this session","category":"model","type":"select","currentValue":"openai:alpha","options":[{"value":"openai:alpha","name":"openai · alpha"}]},{"id":"effort","name":"Reasoning effort","description":"How hard the model reasons before answering","category":"thought_level","type":"select","currentValue":"low","options":[{"value":"none","name":"None"},{"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"},{"value":"xhigh","name":"Xhigh"}]},{"id":"profile","name":"Profile","description":"Agent convention profile for instructions and skills","type":"select","currentValue":"agents","options":[{"value":"agents","name":"Agents"},{"value":"claude","name":"Claude"},{"value":"off","name":"Off"}]}]}
session/list -> {"sessions":[{"sessionId":"20250101-000000-old","cwd":"<dir>","title":"old","updatedAt":"_"}]}
session/load -> {"modes":{"currentModeId":"manual","availableModes":[{"id":"manual","name":"Manual","description":"Asks before anything that changes the machine or reads beyond the workspace."},{"id":"auto","name":"Auto","description":"Safe shell lines and file writes run, risky ones ask; a model screens the rest."},{"id":"bypass","name":"Bypass","description":"Never ask. Refuses lines that delete, wipe a disk or stop the system."}]},"configOptions":[{"id":"mode","name":"Permission mode","description":"What lulu may do without asking","category":"mode","type":"select","currentValue":"manual","options":[{"value":"manual","name":"Manual","description":"Asks before anything that changes the machine or reads beyond the workspace."},{"value":"auto","name":"Auto","description":"Safe shell lines and file writes run, risky ones ask; a model screens the rest."},{"value":"bypass","name":"Bypass","description":"Never ask. Refuses lines that delete, wipe a disk or stop the system."}]},{"id":"model","name":"Model","description":"The model lulu uses for this session","category":"model","type":"select","currentValue":"openai:alpha","options":[{"value":"openai:alpha","name":"openai · alpha"}]},{"id":"effort","name":"Reasoning effort","description":"How hard the model reasons before answering","category":"thought_level","type":"select","currentValue":"low","options":[{"value":"none","name":"None"},{"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"},{"value":"xhigh","name":"Xhigh"}]},{"id":"profile","name":"Profile","description":"Agent convention profile for instructions and skills","type":"select","currentValue":"agents","options":[{"value":"agents","name":"Agents"},{"value":"claude","name":"Claude"},{"value":"off","name":"Off"}]}]}
session/set_mode -> {}
session/set_mode -> error -32602 "Invalid params" "unknown permission mode `nonsense`"
session/set_config_option -> {"configOptions":[{"id":"mode","name":"Permission mode","description":"What lulu may do without asking","category":"mode","type":"select","currentValue":"auto","options":[{"value":"manual","name":"Manual","description":"Asks before anything that changes the machine or reads beyond the workspace."},{"value":"auto","name":"Auto","description":"Safe shell lines and file writes run, risky ones ask; a model screens the rest."},{"value":"bypass","name":"Bypass","description":"Never ask. Refuses lines that delete, wipe a disk or stop the system."}]},{"id":"model","name":"Model","description":"The model lulu uses for this session","category":"model","type":"select","currentValue":"openai:alpha","options":[{"value":"openai:alpha","name":"openai · alpha"}]},{"id":"effort","name":"Reasoning effort","description":"How hard the model reasons before answering","category":"thought_level","type":"select","currentValue":"high","options":[{"value":"none","name":"None"},{"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"},{"value":"xhigh","name":"Xhigh"}]},{"id":"profile","name":"Profile","description":"Agent convention profile for instructions and skills","type":"select","currentValue":"agents","options":[{"value":"agents","name":"Agents"},{"value":"claude","name":"Claude"},{"value":"off","name":"Off"}]}]}
session/set_config_option -> error -32602 "Invalid params" "unknown config option `nonsense`"
session/prompt -> {"stopReason":"end_turn"}
_lulu/unknown -> error -32601 "Method not found" null
session/list -> {"sessions":[{"sessionId":"20250101-000000-old","cwd":"<dir>","title":"old","updatedAt":"_"}]}
"#;
