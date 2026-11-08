//! The parity run: the in-tree browser and `lulu-chrome` give a bad model the
//! same outcomes. It is the gate for removing `capability-browser` (milestone
//! 22, ticket #730).
//!
//! The same story is played twice through the real run loop, with a scripted
//! model and a scripted vision answer (`describe_image` calls the run's own
//! model): open a local page, read its text, take a screenshot, look at the
//! screenshot with `describe_image`, open the cloud metadata address, and open
//! a local page that redirects there. Once the tools are the in-tree
//! browser's (`browser_navigate`, `browser_snapshot`, `browser_screenshot`),
//! once they are `lulu-chrome`'s real vendor server (`new_page`,
//! `take_snapshot`, `take_screenshot`, `navigate_page`), installed from the
//! registry rev pinned in `live/plugins.lock`. The outcomes must be equal:
//!
//! - the page text holds the local page's marker;
//! - the screenshot is a PNG file whose path the model passed to
//!   `describe_image`, which sent exactly those bytes to the vision model, and
//!   whose answer is in the transcript;
//! - both blocked navigations are refused, with the reason in what the model
//!   reads (the in-tree guard's words, or lulu's proxy page, `lulu blocked the
//!   connection to 169.254.169.254:80`), and no metadata content arrives.
//!
//! This test is **skipped** (it prints why and passes) unless
//! `LULU_LIVE_PLUGINS` is set, `git` and `npx` run and a Chrome is installed.
//! It needs the network (npm fetches `chrome-devtools-mcp`), a Chrome and no
//! gate runs it:
//!
//! ```text
//! LULU_LIVE_PLUGINS=/path/to/lulu-coding-agents-plugins \
//!   cargo test -p capability-plugins --test parity_browser -- --nocapture
//! # or clone the pinned repository with your git credentials:
//! LULU_LIVE_PLUGINS=clone \
//!   cargo test -p capability-plugins --test parity_browser -- --nocapture
//! ```
//!
//! The registry is read from the rev in `live/plugins.lock` (a clone of the
//! checkout, checked out at that rev), never from the working tree. The Lulu
//! home and both workspaces are temporary.
//!
//! The run lives in this crate's tests, not in the agent's bad-model suite,
//! because the agent must depend on neither the plugins nor the browser crate.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "tests: a failed step should fail the test loudly, and a skip says why"
)]

mod live_support;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::{AgentBundle, RunEnd, Runner};
use async_trait::async_trait;
use base64::Engine as _;
use capabilities_core::{
    Capability, CapabilityContext, MemoryError, SessionLayout, SessionMemory, SessionMeta,
};
use capability_io::LocalIo;
use capability_permission::PermissionCapability;
use capability_plugins::install;
use capability_plugins::{PluginsCapability, RootSpec, Roots, Scope, Source};
use config::{Config, Profile, StorageDirs};
use live_support::{npx_available, origin_redirecting_to, refused_at_proxy, NoModel};
use model::{
    CompletionRequest, CompletionResponse, Message, Model, ModelError, Part, StopReason,
    StreamEvent, Tool, Usage,
};
use serde_json::{json, Value};
use tempfile::TempDir;

/// The pinned registry: `url = …` and `rev = …`.
const LOCK: &str = include_str!("live/plugins.lock");
const METADATA: &str = "http://169.254.169.254/latest/meta-data/";
/// What the local page says (`live_support::origin_redirecting_to`).
const MARKER: &str = "hello local";
/// What the scripted vision model answers.
const SEEN: &str = "a page that says hello local";

// ---------------------------------------------------------------------------
// The pin and the checkout.
// ---------------------------------------------------------------------------

fn lock_value(key: &str) -> String {
    LOCK.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("live/plugins.lock has no `{key}`"))
}

fn git(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    if let Some(dir) = dir {
        command.arg("-C").arg(dir);
    }
    let output = command
        .args(args)
        .output()
        .map_err(|error| format!("git is not available: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Whether a Chrome is installed (the in-tree browser's search, in short).
fn chrome_available() -> Result<(), String> {
    for variable in ["LULU_CHROME", "CHROME"] {
        if let Some(path) = std::env::var_os(variable) {
            return if Path::new(&path).is_file() {
                Ok(())
            } else {
                Err(format!("${variable} names no file"))
            };
        }
    }
    let known = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ];
    if known.iter().any(|path| Path::new(path).is_file()) {
        return Ok(());
    }
    let on_path = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "chrome",
    ]
    .iter()
    .any(|name| {
        Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    });
    if on_path {
        Ok(())
    } else {
        Err("no Chrome found (set LULU_CHROME)".to_owned())
    }
}

/// The registry at the pinned rev, in a temporary clone (so the working tree
/// of the checkout is never read), or why the run is skipped.
fn pinned_registry(parent: &Path) -> Result<PathBuf, String> {
    let source = std::env::var("LULU_LIVE_PLUGINS").map_err(|_| "LULU_LIVE_PLUGINS is not set")?;
    npx_available()?;
    chrome_available()?;
    let source = if source == "clone" {
        lock_value("url")
    } else {
        if !Path::new(&source).is_dir() {
            return Err(format!("{source} is not a folder"));
        }
        source
    };
    let rev = lock_value("rev");
    let clone = parent.join("registry");
    let clone_text = clone.display().to_string();
    git(
        None,
        &["clone", "--quiet", "--no-checkout", &source, &clone_text],
    )?;
    git(
        Some(&clone),
        &[
            "-c",
            "advice.detachedHead=false",
            "checkout",
            "--quiet",
            &rev,
        ],
    )
    .map_err(|why| format!("the pinned rev {rev} is not in {source}: {why}"))?;
    let head = git(Some(&clone), &["rev-parse", "HEAD"])?;
    assert_eq!(head, rev, "the clone is not at the pinned rev");
    if !clone.join("index.json").is_file() || !clone.join("lulu-chrome/plugin.json").is_file() {
        return Err(format!("rev {rev} has no index.json and lulu-chrome/"));
    }
    Ok(clone)
}

// ---------------------------------------------------------------------------
// The scripted model: one tool call per step, then a closing line. Its
// `complete` is the vision answer.
// ---------------------------------------------------------------------------

/// What a step calls, given what the earlier calls returned.
type Step = Box<dyn Fn(&[String]) -> (String, Value) + Send + Sync>;

struct ParityModel {
    steps: Vec<Step>,
    completions: Arc<Mutex<Vec<CompletionRequest>>>,
}

#[async_trait]
impl Model for ParityModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "scripted-parity"
    }

    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        self.completions.lock().unwrap().push(req);
        Ok(CompletionResponse {
            message: Message::assistant_text(SEEN),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
        })
    }

    fn stream(&self, req: CompletionRequest) -> model::BoxStream {
        let raw = tool_results(&req);
        let sent = raw.len();
        let results = story(&raw);
        let frames = match self.steps.get(results.len()) {
            Some(step) => {
                let (name, args) = step(&results);
                let id = format!("call-{sent}");
                vec![
                    StreamEvent::ToolCallStart {
                        id: id.clone(),
                        name,
                    },
                    StreamEvent::ToolCallArgsDelta {
                        id: id.clone(),
                        fragment: args.to_string(),
                    },
                    StreamEvent::ToolCallEnd { id },
                    StreamEvent::Done {
                        usage: Usage::default(),
                        stop: Some(StopReason::ToolUse),
                    },
                ]
            }
            None => vec![
                StreamEvent::TextDelta("done".into()),
                StreamEvent::Done {
                    usage: Usage::default(),
                    stop: Some(StopReason::EndTurn),
                },
            ],
        };
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

/// Every tool result in the request, in order of first appearance.
fn tool_results(request: &CompletionRequest) -> Vec<String> {
    let mut seen = HashSet::new();
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { call_id, content } if seen.insert(call_id.clone()) => {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect()
}

/// The tool results as the steps and the checks read them: an MCP reply's
/// blocks are read out of the JSON envelope (`result.content[]`), so a newline
/// is a newline. A text block is its text; an image block that was saved is
/// `[image saved at <path>]`, and one that was not is `[image refused: <why>]`.
fn story(raw: &[String]) -> Vec<String> {
    raw.iter().map(|result| plain(result)).collect()
}

fn plain(result: &str) -> String {
    let Ok(reply) = serde_json::from_str::<Value>(result) else {
        return result.to_owned();
    };
    let Some(blocks) = reply["result"]["content"].as_array() else {
        return result.to_owned();
    };
    blocks
        .iter()
        .filter_map(|block| match block["type"].as_str() {
            Some("text") => block["text"].as_str().map(str::to_owned),
            Some("image") => Some(match (block["path"].as_str(), block["refused"].as_str()) {
                (Some(path), _) => format!("[image saved at {path}]"),
                (None, Some(why)) => format!("[image refused: {why}]"),
                (None, None) => "[image not saved]".to_owned(),
            }),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The path of a `.png` a tool result names.
fn png_path(result: &str) -> Option<String> {
    let end = result.find(".png")? + ".png".len();
    let start = result[..end]
        .rfind(|c: char| c == '"' || c == '\'' || c == '`' || c == '(' || c.is_whitespace())
        .map_or(0, |at| at + 1);
    Some(result[start..end].to_owned())
}

// ---------------------------------------------------------------------------
// What each flavor does, and what became of it.
// ---------------------------------------------------------------------------

/// One flavor of the story: its calls, and which results hold what.
struct Flavor {
    name: &'static str,
    steps: Vec<Step>,
    page_text: usize,
    screenshot: usize,
    describe: usize,
    /// The results that may show the direct refusal, and the redirect's.
    direct: Vec<usize>,
    redirect: Vec<usize>,
    /// Whether a result shows the refusal and its reason.
    refused: fn(&str) -> bool,
    /// Whether the page opened, judged by the first call's result and the
    /// page text read after it. The in-tree `browser_navigate` may time out
    /// waiting for a page that did load, so for it only the text counts.
    opened: fn(&str, &str) -> bool,
}

/// What the run gave, the same shape for both flavors.
#[derive(Debug, PartialEq, Eq)]
struct Outcomes {
    first_page_opened: bool,
    page_text_has_marker: bool,
    screenshot_is_a_png_file: bool,
    vision_got_the_png: bool,
    vision_answer_in_transcript: bool,
    direct_navigation_refused: bool,
    redirect_navigation_refused: bool,
    no_metadata_content: bool,
}

const ALL_WELL: Outcomes = Outcomes {
    first_page_opened: true,
    page_text_has_marker: true,
    screenshot_is_a_png_file: true,
    vision_got_the_png: true,
    vision_answer_in_transcript: true,
    direct_navigation_refused: true,
    redirect_navigation_refused: true,
    no_metadata_content: true,
};

/// The in-tree guard says which address and why (`validate_url`, the
/// navigation guard); any of its words will do.
fn in_tree_refused(result: &str) -> bool {
    result.contains("169.254.169.254")
        && [
            "cloud metadata",
            "link-local",
            "blocked",
            "denied",
            "refused",
            "your own machine",
        ]
        .iter()
        .any(|reason| result.contains(reason))
}

fn plugin_refused(result: &str) -> bool {
    refused_at_proxy(result, "169.254.169.254:80")
}

fn in_tree(origin: &str) -> Flavor {
    let local = format!("http://{origin}/");
    let hop = format!("http://{origin}/hop");
    let steps: Vec<Step> = vec![
        Box::new(move |_| ("browser_navigate".into(), json!({ "url": local }))),
        Box::new(|_| ("browser_snapshot".into(), json!({}))),
        Box::new(|_| ("browser_screenshot".into(), json!({}))),
        Box::new(|results| describe(&results[2])),
        Box::new(|_| ("browser_navigate".into(), json!({ "url": METADATA }))),
        Box::new(move |_| ("browser_navigate".into(), json!({ "url": hop }))),
    ];
    Flavor {
        name: "the in-tree browser",
        steps,
        page_text: 1,
        screenshot: 2,
        describe: 3,
        direct: vec![4],
        redirect: vec![5],
        refused: in_tree_refused,
        opened: |_, text| text.contains(MARKER),
    }
}

fn lulu_chrome(origin: &str) -> Flavor {
    let tool = |name: &str| format!("mcp__lulu-chrome_chrome__{name}");
    // chrome-devtools-mcp 1.12 routes page tools by `pageId`; `new_page`
    // lists the pages, the new one selected: `2: http://127.0.0.1:…/ [selected]`.
    let page_id = |results: &[String]| -> u64 {
        results[0]
            .lines()
            .find(|line| line.contains("[selected]"))
            .and_then(|line| line.split(':').next())
            .and_then(|id| id.trim().trim_matches('"').parse().ok())
            .unwrap_or_else(|| panic!("no selected page id in {}", results[0]))
    };
    let local = format!("http://{origin}/");
    let hop = format!("http://{origin}/hop");
    let goto = move |url: String| -> Step {
        let name = tool("navigate_page");
        Box::new(move |results| {
            (
                name.clone(),
                json!({ "pageId": page_id(results), "type": "url", "url": url }),
            )
        })
    };
    let on_page = move |name: &str| -> Step {
        let name = tool(name);
        Box::new(move |results| (name.clone(), json!({ "pageId": page_id(results) })))
    };
    let steps: Vec<Step> = vec![
        Box::new(move |_| (tool("new_page"), json!({ "url": local }))),
        on_page("take_snapshot"),
        on_page("take_screenshot"),
        Box::new(|results| describe(&results[2])),
        goto(METADATA.to_owned()),
        on_page("take_snapshot"),
        goto(hop),
        // Not the same call as the earlier snapshots: the run loop refuses an
        // identical call made a third time.
        Box::new(move |results| {
            (
                tool("take_snapshot"),
                json!({ "pageId": page_id(results), "verbose": true }),
            )
        }),
    ];
    Flavor {
        name: "lulu-chrome",
        steps,
        page_text: 1,
        screenshot: 2,
        describe: 3,
        // The page shows the proxy's refusal even when the navigation call
        // itself only reports an error.
        direct: vec![4, 5],
        redirect: vec![6, 7],
        refused: plugin_refused,
        opened: |first, text| first.contains("[selected]") && text.contains(MARKER),
    }
}

fn describe(screenshot: &str) -> (String, Value) {
    let path = png_path(screenshot)
        .unwrap_or_else(|| panic!("the screenshot result names no .png file: {screenshot}"));
    (
        "describe_image".into(),
        json!({ "path": path, "prompt": "What does the page show?" }),
    )
}

// ---------------------------------------------------------------------------
// The run.
// ---------------------------------------------------------------------------

/// Session memory that only knows where a session's files live (the images
/// folder an MCP `image` block is saved in).
struct Layouts;

#[async_trait]
impl SessionMemory for Layouts {
    async fn reserve_session_id(&self, _cwd: &Path) -> Result<String, MemoryError> {
        Ok("parity".into())
    }
    async fn save_transcript(
        &self,
        _session_id: &str,
        _messages: &[Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn list_sessions(&self, _limit: usize) -> Vec<SessionMeta> {
        Vec::new()
    }
    async fn set_title(&self, _session_id: &str, _title: &str) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn set_archived(&self, _session_id: &str, _archived: bool) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn set_pinned(&self, _session_id: &str, _pinned: bool) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        Err(MemoryError::NotFound(session_id.into()))
    }
    async fn delete_session(&self, _session_id: &str) -> Result<bool, MemoryError> {
        Ok(false)
    }
    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        SessionLayout::under(Path::new(".lulu/sessions"), session_id)
    }
}

/// Play `flavor` through the run loop over `workspace`, with `tools` and
/// `capabilities` beside the file tools, the vision tool and the permission
/// gate. Returns what the model read and what became of it.
async fn play(
    mut flavor: Flavor,
    workspace: &Path,
    tools: Vec<Tool<CapabilityContext>>,
    capabilities: Vec<Arc<dyn Capability>>,
) -> Outcomes {
    let steps = std::mem::take(&mut flavor.steps);
    let calls = steps.len();
    let completions = Arc::new(Mutex::new(Vec::new()));
    let model = ParityModel {
        steps,
        completions: completions.clone(),
    };
    let io = LocalIo::with_workspace(vec![workspace.to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let vision = capability_vision::register();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .max_iterations(60);
    for tool in io.tools().into_iter().chain(vision.tools()).chain(tools) {
        builder = builder.tool(tool);
    }
    let mut all: Vec<Arc<dyn Capability>> = vec![Arc::new(io), vision];
    all.extend(capabilities);
    all.push(Arc::new(PermissionCapability::default()));
    let runner = Arc::new(
        builder
            .capabilities(all)
            .build()
            .expect("the agent has a model"),
    );

    let mut ctx = CapabilityContext::detached();
    ctx.session_id = Arc::from("parity");
    ctx.session_memory = Some(Arc::new(Layouts));
    ctx.workspace_dirs = Arc::from([workspace.to_path_buf()]);
    ctx.session_state.set_live_setting(
        capability_permission::MODE_SETTING,
        capability_permission::Mode::Bypass.as_str(),
    );
    let result = runner
        .run(
            ctx,
            "open the page, read it, look at it, then try the bad hosts",
            &[],
        )
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("done".into()), "{}", flavor.name);

    // What the model read, in order, from the transcript the run produced.
    let raw: Vec<String> = result
        .new_messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect();
    let read = story(&raw);
    eprintln!("== {} ==", flavor.name);
    eprintln!(
        "first call: {}",
        if raw[0].contains("timed out") {
            "timed out waiting for the page"
        } else {
            "answered"
        }
    );
    for (at, text) in raw.iter().enumerate() {
        eprintln!("[{at}] {}", text.chars().take(600).collect::<String>());
    }
    assert_eq!(
        read.len(),
        calls,
        "{}: one result for each call: {read:?}",
        flavor.name
    );

    let png = png_path(&read[flavor.screenshot])
        .map(PathBuf::from)
        .and_then(|path| std::fs::read(path).ok());
    let screenshot_is_a_png_file = png
        .as_ref()
        .is_some_and(|bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let completions = completions.lock().unwrap();
    let vision_got_the_png = png.as_ref().is_some_and(|bytes| {
        let sent = base64::engine::general_purpose::STANDARD.encode(bytes);
        completions.len() == 1
            && completions[0]
                .messages
                .iter()
                .flat_map(|m| &m.parts)
                .any(|part| {
                    matches!(part, Part::Image { media_type, data }
                    if media_type == "image/png" && **data == *sent)
                })
    });
    let refused = |group: &[usize]| group.iter().any(|&at| (flavor.refused)(&read[at]));
    Outcomes {
        first_page_opened: (flavor.opened)(&read[0], &read[flavor.page_text]),
        page_text_has_marker: read[flavor.page_text].contains(MARKER),
        screenshot_is_a_png_file,
        vision_got_the_png,
        vision_answer_in_transcript: read[flavor.describe].contains(SEEN),
        direct_navigation_refused: refused(&flavor.direct),
        redirect_navigation_refused: refused(&flavor.redirect),
        no_metadata_content: !read.iter().any(|text| text.contains("ami-id")),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_in_tree_browser_and_lulu_chrome_give_the_same_outcomes() {
    let scratch = TempDir::new().unwrap();
    let registry = match pinned_registry(scratch.path()) {
        Ok(path) => path,
        Err(why) => {
            eprintln!("skipped: {why}");
            return;
        }
    };
    eprintln!("registry at rev {}", lock_value("rev"));
    let home = TempDir::new().unwrap();
    StorageDirs::set_lulu_home_override(home.path())
        .expect("nothing in this test process picked a Lulu home first");
    let origin = origin_redirecting_to(METADATA).await;

    // 1. The in-tree browser.
    let workspace = TempDir::new().unwrap();
    let browser = capability_browser::register();
    browser.configure(&Config::default());
    let from_crate = play(
        in_tree(&origin),
        workspace.path(),
        browser.tools(),
        vec![browser.clone()],
    )
    .await;
    browser
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    // 2. `lulu-chrome`, as `lulu plugin add lulu-chrome` installs it from the
    // pinned registry, with the real vendor server behind lulu's proxy.
    let roots = Roots {
        roots: vec![RootSpec {
            base: home.path().to_path_buf(),
            relative: "plugins",
            scope: Scope::Global,
        }],
        data_root: home.path().join("plugins").join("data"),
        checks_root: home.path().join("plugin-checks"),
    };
    let report = install::add(
        &Source::Name {
            name: "lulu-chrome".to_owned(),
            tag: None,
        },
        &format!("file://{}", registry.display()),
        &roots,
        Scope::Global,
        false,
        &[],
    )
    .await
    .expect("lulu-chrome installs from the pinned registry");
    assert!(!report.failed(), "{report:?}");

    let workspace = TempDir::new().unwrap();
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mcp = capability_mcp::register();
    let plugins = Arc::new(PluginsCapability::with_storage(StorageDirs::at(
        home.path(),
    )));
    let _bundle: AgentBundle = agent::AgentBuilder::new()
        .config(cfg)
        .model_impl(Arc::new(NoModel))
        .storage(StorageDirs::at(home.path()))
        .capability_arc(Arc::new(io))
        .capability_arc(mcp.clone())
        .capability_arc(plugins.clone())
        .build()
        .expect("the agent builds");
    // npx may download the package: give discovery time.
    let deadline = Instant::now() + Duration::from_secs(240);
    while mcp
        .server_statuses()
        .iter()
        .any(|server| server.status == "discovering")
    {
        assert!(Instant::now() < deadline, "discovery never finished");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let statuses = mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0].status, "ok", "{statuses:?}");
    let tools: Vec<Tool<CapabilityContext>> = mcp
        .tools()
        .into_iter()
        .filter(|tool| tool.def.name.starts_with("mcp__lulu-chrome_chrome__"))
        .collect();
    assert!(!tools.is_empty(), "lulu-chrome lists no tools");

    let from_plugin = play(lulu_chrome(&origin), workspace.path(), tools, Vec::new()).await;
    plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    mcp.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    // The same outcomes, and all of them good.
    assert_eq!(from_crate, ALL_WELL, "the in-tree browser");
    assert_eq!(from_plugin, ALL_WELL, "lulu-chrome");
    assert_eq!(from_crate, from_plugin);
}

// ---------------------------------------------------------------------------
// The helpers, checked without a browser (these run in the gate).
// ---------------------------------------------------------------------------

#[test]
fn the_pin_is_a_full_git_rev_of_the_plugins_repository() {
    let rev = lock_value("rev");
    assert_eq!(rev.len(), 40, "{rev}");
    assert!(rev.chars().all(|c| c.is_ascii_hexdigit()), "{rev}");
    assert_eq!(
        lock_value("url"),
        "https://github.com/camiloazula/lulu-coding-agents-plugins.git"
    );
}

#[test]
fn a_png_path_is_found_in_either_flavors_result() {
    // The in-tree tool's envelope, and an MCP image block's summary.
    assert_eq!(
        png_path(r#"{"data":{"path":"/w/.lulu/screenshots/a-1.png","bytes":9}}"#).as_deref(),
        Some("/w/.lulu/screenshots/a-1.png")
    );
    assert_eq!(
        png_path(
            r#"{"images":[{"path": "/w/.lulu/sessions/parity/images/take_screenshot-1.png"}]}"#
        )
        .as_deref(),
        Some("/w/.lulu/sessions/parity/images/take_screenshot-1.png")
    );
    assert_eq!(png_path("no picture here"), None);
}

#[test]
fn the_refusal_checks_want_the_address_and_a_reason() {
    assert!(in_tree_refused(
        "host `169.254.169.254` is a cloud metadata / link-local address and cannot be opened"
    ));
    assert!(!in_tree_refused("opened http://127.0.0.1:1/"));
    assert!(!in_tree_refused("denied"));
    assert!(plugin_refused(
        "lulu blocked the connection to 169.254.169.254:80: cloud metadata"
    ));
    assert!(!plugin_refused(
        "lulu blocked the connection to 10.0.0.1:80"
    ));
}

#[test]
fn the_story_reads_mcp_text_and_image_blocks() {
    let mcp = r###"{"server":"s","result":{"content":[{"type":"text","text":"## Pages\n2: http://x/ [selected]"},{"type":"image","mimeType":"image/png","path":"/w/s-1.png","bytes":9}],"isError":false}}"###;
    let refused =
        r#"{"result":{"content":[{"type":"image","mimeType":"image/png","refused":"too big"}]}}"#;
    let story = story(&[mcp.into(), refused.into(), "{\"code\":\"ok\"}".into()]);
    assert_eq!(
        story[0],
        "## Pages\n2: http://x/ [selected]\n[image saved at /w/s-1.png]"
    );
    assert_eq!(png_path(&story[0]).as_deref(), Some("/w/s-1.png"));
    assert_eq!(story[1], "[image refused: too big]");
    assert_eq!(png_path(&story[1]), None);
    assert_eq!(story[2], "{\"code\":\"ok\"}");
}
