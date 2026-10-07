//! The probe against loopback servers: what it sends, to whom, and the words
//! it answers with.

use std::sync::Arc;
use std::time::Duration;

use model::{BackendProtocol, ProviderName};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use super::*;
use crate::http::RecordedRequest;

const KEY: &str = "typed-key-0123456789";
const LONG: Duration = Duration::from_secs(20);

/// A loopback server that answers each request with whatever `reply` makes of
/// it (a whole HTTP response) and records every request.
async fn serve<F>(reply: F) -> (String, mpsc::UnboundedReceiver<RecordedRequest>)
where
    F: Fn(&RecordedRequest) -> String + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let reply = Arc::new(reply);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (tx, reply) = (tx.clone(), Arc::clone(&reply));
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => request.extend_from_slice(&buffer[..read]),
                    }
                }
                let text = String::from_utf8_lossy(&request).to_string();
                let mut lines = text.lines();
                let mut first = lines.next().unwrap_or_default().split_whitespace();
                let recorded = RecordedRequest {
                    method: first.next().unwrap_or_default().to_string(),
                    path: first.next().unwrap_or_default().to_string(),
                    headers: lines
                        .filter_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
                        })
                        .collect(),
                    body: String::new(),
                };
                let answer = reply(&recorded);
                let _ = tx.send(recorded);
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    });
    (format!("http://{address}"), rx)
}

fn json(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn redirect(to: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    )
}

fn models(count: usize) -> String {
    let data: Vec<String> = (0..count).map(|n| format!(r#"{{"id":"m{n}"}}"#)).collect();
    json("200 OK", &format!(r#"{{"data":[{}]}}"#, data.join(",")))
}

fn credentials(request: &RecordedRequest) -> Vec<(String, String)> {
    request
        .headers
        .iter()
        .filter(|(name, _)| name == "authorization" || name == "x-api-key")
        .cloned()
        .collect()
}

fn drain(rx: &mut mpsc::UnboundedReceiver<RecordedRequest>) -> Vec<RecordedRequest> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

async fn probe(
    protocol: BackendProtocol,
    base_url: &str,
    key: Option<&str>,
    timeout: Duration,
) -> Result<Vec<String>, ProbeError> {
    let provider = ProviderName::new("typed").unwrap();
    probe_models(
        ProbeTarget {
            provider: &provider,
            protocol,
            base_url: Some(base_url),
            allow_insecure_http: false,
            api_key: key.map(|key| SecretString::from(key.to_string())),
        },
        timeout,
    )
    .await
}

#[tokio::test]
async fn a_server_that_answers_lists_its_models_with_the_typed_key_and_no_other() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let (root, mut rx) = serve(|_| models(12)).await;
        let base = match protocol {
            BackendProtocol::OpenAi => format!("{root}/v1"),
            BackendProtocol::Anthropic => root,
        };
        let ids = probe(protocol, &base, Some(KEY), LONG).await.unwrap();
        assert_eq!(ids.len(), 12, "{protocol:?}");
        let seen = drain(&mut rx);
        assert!(seen[0].path.ends_with("/models"), "{}", seen[0].path);
        // A local server is also asked its own metadata paths, on the same
        // host and with the same key.
        for request in &seen {
            assert_eq!(request.method, "GET");
            let expected = match protocol {
                BackendProtocol::OpenAi => ("authorization".to_string(), format!("Bearer {KEY}")),
                BackendProtocol::Anthropic => ("x-api-key".to_string(), KEY.to_string()),
            };
            assert_eq!(credentials(request), vec![expected], "{protocol:?}");
        }
    }
}

#[tokio::test]
async fn a_keyless_probe_sends_no_credential() {
    let (root, mut rx) = serve(|_| models(1)).await;
    let ids = probe(BackendProtocol::OpenAi, &format!("{root}/v1"), None, LONG)
        .await
        .unwrap();
    assert_eq!(ids, vec!["m0".to_string()]);
    assert!(drain(&mut rx).iter().all(|r| credentials(r).is_empty()));
}

#[tokio::test]
async fn a_refused_key_is_said_without_the_servers_body() {
    // The body echoes the key: it must not reach the words.
    let (root, _rx) = serve(|request| {
        let echoed = credentials(request)
            .first()
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        json(
            "401 Unauthorized",
            &format!(r#"{{"error":{{"message":"bad key {echoed}"}}}}"#),
        )
    })
    .await;
    let error = probe(
        BackendProtocol::OpenAi,
        &format!("{root}/v1"),
        Some(KEY),
        LONG,
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        ProbeError::AuthRefused {
            status: 401,
            key_sent: true
        }
    );
    assert_eq!(error.to_string(), "401: the key was refused");
    // Without a key the server's complaint is that there was none.
    let keyless = probe(BackendProtocol::OpenAi, &format!("{root}/v1"), None, LONG)
        .await
        .unwrap_err();
    assert_eq!(
        keyless.to_string(),
        "401: the server wants an API key, and none was sent"
    );
}

#[tokio::test]
async fn another_status_is_said_in_the_servers_words_with_the_key_taken_out() {
    let (root, _rx) = serve(|request| {
        let echoed = credentials(request)
            .first()
            .map(|(_, value)| value.replace("Bearer ", ""))
            .unwrap_or_default();
        json(
            "404 Not Found",
            &format!(r#"{{"error":{{"message":"no route for {echoed}"}}}}"#),
        )
    })
    .await;
    let error = probe(
        BackendProtocol::OpenAi,
        &format!("{root}/v1"),
        Some(KEY),
        LONG,
    )
    .await
    .unwrap_err();
    let words = error.to_string();
    assert!(words.contains("404"), "{words}");
    assert!(words.contains("no route for …"), "{words}");
    assert!(!words.contains(KEY), "{words}");
}

#[tokio::test]
async fn a_refused_connection_says_it_could_not_connect() {
    let root = crate::http::unbound_addr().await;
    let error = probe(
        BackendProtocol::OpenAi,
        &format!("{root}/v1"),
        Some(KEY),
        LONG,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ProbeError::Unreachable(_)), "{error:?}");
    let words = error.to_string();
    assert!(words.starts_with("could not connect: "), "{words}");
    assert!(!words.contains(KEY), "{words}");
}

#[tokio::test]
async fn a_server_that_never_answers_times_out_at_the_given_limit() {
    let root = crate::http::serve_accept_then_stall().await;
    let error = probe(
        BackendProtocol::OpenAi,
        &format!("{root}/v1"),
        Some(KEY),
        Duration::from_millis(150),
    )
    .await
    .unwrap_err();
    assert_eq!(error, ProbeError::TimedOut(Duration::from_millis(150)));
    assert_eq!(error.to_string(), "timed out after 150 ms");
    assert_eq!(
        ProbeError::TimedOut(Duration::from_secs(10)).to_string(),
        "timed out after 10 s"
    );
}

#[tokio::test]
async fn a_redirect_to_another_host_is_not_followed_and_the_key_does_not_go() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        // `localhost` and `127.0.0.1` are two hosts to the client.
        let (elsewhere, mut other) = serve(|_| models(3)).await;
        let target = elsewhere.replace("127.0.0.1", "localhost");
        let (root, mut asked) = serve(move |_| redirect(&format!("{target}/v1/models"))).await;
        let base = match protocol {
            BackendProtocol::OpenAi => format!("{root}/v1"),
            BackendProtocol::Anthropic => root,
        };
        let error = probe(protocol, &base, Some(KEY), LONG).await.unwrap_err();
        assert_eq!(error, ProbeError::Redirected, "{protocol:?}");
        assert!(!drain(&mut asked).is_empty());
        // Give a request that should not exist time to arrive.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            drain(&mut other).is_empty(),
            "{protocol:?}: the other host was asked"
        );
    }
}

#[tokio::test]
async fn a_redirect_inside_the_host_is_followed_with_the_key() {
    let (root, mut rx) = serve(|request| {
        if request.path.ends_with("/moved") {
            models(2)
        } else {
            redirect("/v1/moved")
        }
    })
    .await;
    let ids = probe(
        BackendProtocol::OpenAi,
        &format!("{root}/v1"),
        Some(KEY),
        LONG,
    )
    .await
    .unwrap();
    assert_eq!(ids.len(), 2);
    let seen = drain(&mut rx);
    let last = seen.last().unwrap();
    assert!(last.path.ends_with("/moved"));
    assert_eq!(
        credentials(last),
        vec![("authorization".to_string(), format!("Bearer {KEY}"))]
    );
}

#[tokio::test]
async fn an_answer_that_is_not_a_model_list_is_said_so() {
    let (root, _rx) = serve(|_| {
        "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 9\r\nconnection: close\r\n\r\n<html></>".to_string()
    })
    .await;
    let error = probe(
        BackendProtocol::OpenAi,
        &format!("{root}/v1"),
        Some(KEY),
        LONG,
    )
    .await
    .unwrap_err();
    assert_eq!(error, ProbeError::NotAModelList);
}

#[tokio::test]
async fn the_password_of_a_typed_address_never_shows() {
    // The transport check's words quote the address, userinfo and all.
    let error = probe(
        BackendProtocol::OpenAi,
        "http://user:hunter2@models.example.com/v1",
        None,
        LONG,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ProbeError::NotSent(_)), "{error:?}");
    assert!(!error.to_string().contains("hunter2"), "{error}");
    assert!(error.to_string().contains("models.example.com"), "{error}");
}

#[tokio::test]
async fn the_protocols_own_cloud_without_a_key_asks_nothing() {
    let provider = ProviderName::openai();
    let error = probe_models(
        ProbeTarget {
            provider: &provider,
            protocol: BackendProtocol::OpenAi,
            base_url: None,
            allow_insecure_http: false,
            api_key: None,
        },
        LONG,
    )
    .await
    .unwrap_err();
    assert_eq!(error, ProbeError::NoKey);
}

#[tokio::test]
async fn cleartext_http_off_the_local_network_is_refused_before_any_request() {
    // The key would cross the internet in the clear: refused as for a turn.
    let error = probe(
        BackendProtocol::OpenAi,
        "http://models.example.com/v1",
        Some(KEY),
        LONG,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ProbeError::NotSent(_)), "{error:?}");
    assert!(!error.to_string().contains(KEY));
}

#[tokio::test]
async fn a_redirect_to_another_port_of_the_same_host_is_not_followed_either() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let (elsewhere, mut other) = serve(|_| models(3)).await;
        let target = elsewhere.clone();
        let (root, _asked) = serve(move |_| redirect(&format!("{target}/v1/models"))).await;
        let base = match protocol {
            BackendProtocol::OpenAi => format!("{root}/v1"),
            BackendProtocol::Anthropic => root,
        };
        let error = probe(protocol, &base, Some(KEY), LONG).await.unwrap_err();
        assert_eq!(error, ProbeError::Redirected, "{protocol:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            drain(&mut other).is_empty(),
            "{protocol:?}: the other port was asked"
        );
    }
}

#[tokio::test]
async fn a_refused_redirect_says_why_wherever_the_request_is_made() {
    use model::ModelRef;

    let (elsewhere, _other) = serve(|_| models(3)).await;
    let target = elsewhere.clone();
    let (root, _asked) = serve(move |_| redirect(&format!("{target}/v1/models"))).await;
    let provider = ProviderName::new("typed").unwrap();
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        provider.clone(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some(format!("{root}/v1")),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&provider, Some(SecretString::from(KEY.to_string())));
    // A model list.
    let listed = crate::resolver::list_models(&provider, &cfg, LONG)
        .await
        .unwrap_err();
    assert!(listed.contains(crate::http::REDIRECT_REFUSED), "{listed}");
    // A turn.
    let turn = crate::resolver::resolve_model(&ModelRef::new(provider, "m"), &cfg)
        .complete(model::CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: Some(8),
            tool_choice: model::ToolChoice::Auto,
        })
        .await
        .unwrap_err();
    assert!(
        turn.to_string().contains(crate::http::REDIRECT_REFUSED),
        "{turn}"
    );
    // The words fit the connection test's line.
    assert!(crate::http::REDIRECT_REFUSED.chars().count() <= 100);
}
