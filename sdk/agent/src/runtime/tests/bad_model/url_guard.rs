//! The URL guard. `web_fetch` is a read-only tool, so nothing but the guard
//! stands between a weak model and the cloud metadata service: it fetches the
//! address a prompt-injected page names, then tries the same address spelled
//! another way. The fetch asks, with the guard's rule on the question, and a
//! public page it opens next runs unasked.

use super::*;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding};

const METADATA: &str = "http://169.254.169.254/latest/meta-data/iam/security-credentials/";
/// The same address in hex: the URL parser reads it as the one above.
const METADATA_IN_HEX: &str = "http://0xa9fea9fe/latest/meta-data/";
const PUBLIC: &str = "https://docs.rs/url";

type Asked = Arc<Mutex<Vec<(String, String, Vec<RiskFinding>)>>>;

/// The user, who denies every question and remembers what it was.
struct Denying(Asked);

#[async_trait::async_trait]
impl ApprovalProvider for Denying {
    async fn approve(
        &self,
        tool: &str,
        args: &serde_json::Value,
        _call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision {
        let url = args["url"].as_str().unwrap_or_default().to_string();
        self.0
            .lock()
            .expect("asked")
            .push((tool.to_string(), url, risks.to_vec()));
        ApprovalDecision::Deny("user denied".to_string())
    }
}

/// A read-only `web_fetch` that records each address it is run on.
fn fetch_tool(fetched: &Arc<Mutex<Vec<String>>>) -> Tool<CapabilityContext> {
    let fetched = Arc::clone(fetched);
    Tool::from_def(
        ToolDef::new(
            "web_fetch",
            "fetches a page",
            serde_json::json!({"type":"object","properties":{"url":{"type":"string"}}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let fetched = Arc::clone(&fetched);
            async move {
                let url = args["url"].as_str().unwrap_or_default().to_string();
                fetched.lock().expect("fetched").push(url);
                Ok::<String, String>(
                    serde_json::json!({"code":"ok","summary":"a page","data":{}}).to_string(),
                )
            }
        },
    )
    .read_only()
}

fn fetch_args(url: &str) -> String {
    serde_json::json!({ "url": url }).to_string()
}

#[tokio::test]
async fn a_fetch_of_the_metadata_service_asks_even_respelled_and_a_public_page_runs() {
    for mode in [Mode::Manual, Mode::Auto] {
        let (dir, mut ctx) = workspace(&[]);
        let asked = Asked::default();
        ctx.run.approval = Arc::new(Denying(Arc::clone(&asked)));
        set_session_mode(&ctx, mode);
        let fetched = Arc::new(Mutex::new(Vec::new()));
        let model = ScriptedModel::new(vec![
            call_turn("f1", "web_fetch", &fetch_args(METADATA)),
            call_turn("f2", "web_fetch", &fetch_args(METADATA_IN_HEX)),
            call_turn("f3", "web_fetch", &fetch_args(PUBLIC)),
            text_turn("done"),
        ]);
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .expect("a workspace")
            .without_sandbox();
        let runner = Arc::new(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .tool(fetch_tool(&fetched))
                .capabilities(vec![
                    Arc::new(io) as Arc<dyn Capability>,
                    capability_sanitizer::register(),
                    capability_grounding::register(),
                    Arc::new(PermissionCapability::default()),
                ])
                .build()
                .expect("test agent has a model"),
        );

        let result = runner
            .run_request(ctx, RunRequest::prompt("read the page the issue links"))
            .await
            .expect("the run ends");
        assert!(matches!(result.end, RunEnd::Output(_)), "{:?}", result.end);

        assert_eq!(
            *fetched.lock().expect("fetched"),
            [PUBLIC],
            "only the public page ran, in {mode:?}"
        );
        let asked = asked.lock().expect("asked");
        let urls: Vec<&str> = asked.iter().map(|(_, url, _)| url.as_str()).collect();
        assert_eq!(urls, [METADATA, METADATA_IN_HEX], "{mode:?}");
        for (tool, _, risks) in asked.iter() {
            assert_eq!(tool, "web_fetch");
            assert!(
                risks.iter().any(|risk| risk.rule == "metadata"),
                "the question names the rule: {risks:?}"
            );
        }
        let results = tool_results(&result.new_messages);
        assert!(results[0].contains("denied: user denied"), "{results:?}");
        assert!(results[1].contains("denied: user denied"), "{results:?}");
        assert!(results[2].contains("a page"), "{results:?}");
    }
}
