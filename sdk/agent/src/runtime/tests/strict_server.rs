//! Lulu against a strict server: one that rejects a request whose prompt plus
//! `max_tokens` exceeds its window, as the strict engines do
//! (`docs/design/engines.md`, "How engines enforce a window"). The server
//! counts tokens its own way and reports them; lulu learns from the report
//! and sizes every request to fit, so the server never sees one it rejects.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

const WINDOW: usize = 16_384;

/// What the strict server saw: every request's `max_tokens`, and how many it
/// rejected.
#[derive(Default)]
struct Seen {
    max_tokens: StdMutex<Vec<u64>>,
    rejected: AtomicUsize,
}

/// The server's own token count: the request's messages as JSON, 4 bytes a
/// token. Not lulu's estimate, so lulu has to learn the ratio.
fn server_count(body: &serde_json::Value) -> usize {
    body["messages"].to_string().len() / 4
}

async fn serve_strict(seen: Arc<Seen>) -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the strict server");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let Some(body) = read_body(&mut socket).await else {
                    return;
                };
                let prompt = server_count(&body);
                let max_tokens = body["max_tokens"].as_u64().unwrap_or(0);
                seen.max_tokens.lock().unwrap().push(max_tokens);
                let response = if prompt + max_tokens as usize > WINDOW {
                    seen.rejected.fetch_add(1, Ordering::SeqCst);
                    let error = serde_json::json!({
                        "object": "error",
                        "message": format!(
                            "This model's maximum context length is {WINDOW} tokens. However, you \
                             requested {max_tokens} output tokens and your prompt contains at \
                             least {prompt} input tokens."
                        ),
                        "type": "BadRequestError",
                        "code": 400
                    })
                    .to_string();
                    format!(
                        "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{error}",
                        error.len()
                    )
                } else {
                    let chunk = serde_json::json!({
                        "choices": [{"index": 0, "delta": {"content": "Noted."}, "finish_reason": "stop"}]
                    });
                    let usage = serde_json::json!({
                        "choices": [],
                        "usage": {"prompt_tokens": prompt, "completion_tokens": 2, "total_tokens": prompt + 2}
                    });
                    let sse = format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n");
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}",
                        sse.len()
                    )
                };
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1")
}

async fn read_body(socket: &mut tokio::net::TcpStream) -> Option<serde_json::Value> {
    let mut request = Vec::new();
    let mut buf = vec![0_u8; 16 * 1024];
    loop {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        request.extend_from_slice(&buf[..n]);
        let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
        let length: usize = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0);
        if request.len() >= end + 4 + length {
            return serde_json::from_slice(&request[end + 4..end + 4 + length]).ok();
        }
    }
}

/// A conversation that grows a few thousand tokens a turn against a strict
/// 16k server: every request lulu sends fits, `max_tokens` shrinks as the
/// window fills, and once even a minimal answer would not fit lulu stops
/// before sending.
#[tokio::test]
async fn a_strict_server_never_sees_a_request_it_rejects() {
    let seen = Arc::new(Seen::default());
    let base_url = serve_strict(Arc::clone(&seen)).await;
    let model = providers::OpenAIProvider::with_base_url(base_url, "test-key")
        .model("strict")
        .with_settings(model::ModelSettings {
            context_window: Some(WINDOW),
            ..model::ModelSettings::default()
        });
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(4)
            .build()
            .expect("test agent has a model"),
    );
    // One context for every turn: the ratio learned on the first response
    // sizes the rest.
    let ctx = CapabilityContext::detached();
    let mut history: Vec<Message> = Vec::new();
    let mut context_full = false;
    for turn in 0..20 {
        let question = format!("turn {turn}: {}", "words ".repeat(1_200));
        match runner
            .run_request(ctx.clone(), RunRequest::prompt(&question).history(&history))
            .await
        {
            Ok(result) => {
                history.push(Message::user(question));
                history.push(Message::assistant_text("Noted."));
                assert_eq!(result.end, RunEnd::Output("Noted.".into()));
            }
            Err(error) => {
                assert!(error.to_string().contains("context full"), "{error}");
                context_full = true;
                break;
            }
        }
    }

    assert_eq!(
        seen.rejected.load(Ordering::SeqCst),
        0,
        "the server rejected a request"
    );
    assert!(context_full, "the conversation outgrew the window");
    let sent = seen.max_tokens.lock().unwrap().clone();
    assert!(sent.len() >= 3, "{sent:?}");
    assert!(
        sent.windows(2).all(|pair| pair[1] <= pair[0]),
        "max_tokens never grows as the window fills: {sent:?}"
    );
    assert!(
        sent.last().is_some_and(|last| *last < sent[0]),
        "max_tokens shrank near the end: {sent:?}"
    );
}
