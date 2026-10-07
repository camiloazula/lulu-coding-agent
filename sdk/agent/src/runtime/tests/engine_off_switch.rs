//! The retry after a reply that was only reasoning, end to end through a real
//! provider (#204): the request carries the engine's own off switch where the
//! engine's profile records one (oMLX), and today's request elsewhere.

use model::{BackendProtocol, Engine, EngineChoice};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// A reply that is only reasoning, cut off at the length limit.
const REASONING_ONLY: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hmm\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// An answer.
const ANSWER: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"alpha-marker\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// A loopback server answering its requests in order from `replies`; every
/// request body is sent on the channel.
async fn serve(
    replies: Vec<&'static str>,
) -> (String, tokio::sync::mpsc::UnboundedReceiver<Value>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("address"));
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut served = 0_usize;
        while let Ok((mut socket, _)) = listener.accept().await {
            let reply = replies[served.min(replies.len() - 1)];
            served += 1;
            let mut raw = Vec::new();
            let mut buf = [0_u8; 8192];
            let body = loop {
                let Ok(n) = socket.read(&mut buf).await else {
                    break None;
                };
                if n == 0 {
                    break None;
                }
                raw.extend_from_slice(&buf[..n]);
                let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0_usize);
                if raw.len() >= end + 4 + length {
                    break Some(raw[end + 4..end + 4 + length].to_vec());
                }
            };
            if let Some(body) = body {
                let _ = tx.send(serde_json::from_slice(&body).unwrap_or(Value::Null));
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (base_url, rx)
}

/// Run one turn at effort `high` against a server on `engine` whose first
/// reply is reasoning only, and the request bodies it saw.
async fn retry_bodies(engine: Option<Engine>) -> Vec<Value> {
    let (base_url, mut seen) = serve(vec![REASONING_ONLY, ANSWER]).await;
    if let Some(engine) = engine {
        providers::ensure_detected(
            BackendProtocol::OpenAi,
            &base_url,
            None,
            EngineChoice::Named(engine),
            false,
        )
        .await;
    }
    let model = providers::OpenAIProvider::with_base_url(base_url, "k").model("m");
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(LiveSetting::new("effort", vec!["low", "high"], "high"))
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("alpha-marker".into()));
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(body);
    }
    bodies
}

/// On oMLX the retry carries its off switch, and no effort hint; the request
/// before it carried the effort as always.
#[tokio::test]
async fn the_retry_carries_omlxs_off_switch() {
    let bodies = retry_bodies(Some(Engine::Omlx)).await;
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    assert_eq!(bodies[0]["reasoning_effort"], "high");
    assert!(bodies[0].get("chat_template_kwargs").is_none());
    assert_eq!(
        bodies[1]["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert!(bodies[1].get("reasoning_effort").is_none(), "{}", bodies[1]);
}

/// An engine with no recorded off switch gets today's retry: no effort hint
/// and nothing else.
#[tokio::test]
async fn an_engine_with_no_off_switch_gets_todays_retry() {
    for engine in [None, Some(Engine::Vllm)] {
        let bodies = retry_bodies(engine).await;
        assert_eq!(bodies.len(), 2, "{engine:?}");
        assert!(bodies[1].get("reasoning_effort").is_none(), "{engine:?}");
        assert!(
            bodies[1].get("chat_template_kwargs").is_none(),
            "{engine:?}"
        );
    }
}
