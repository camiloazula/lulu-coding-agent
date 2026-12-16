//! The composer's boards (`app.md` §11, §9.1, §9.12), headless: the Model
//! popover over the composer, the tray with a long model id, and the
//! composer with two attachments and a long paste, in bypass. Each renders
//! to `target/screenshots/` and asserts what the board shows is there.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent::model_ops::{ModelList, ModelListState};
use agent::present::ActionWords;
use agent::ProviderName;
use capability_permission::Mode;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext};
use lulu_app::facts::Facts;
use lulu_app::sessions::SessionRow;
use lulu_app::views::SessionView;

#[path = "composer/popovers.rs"]
mod popovers;
#[path = "composer/tray.rs"]
mod tray;
pub(crate) use popovers::*;
pub(crate) use tray::*;

/// A PNG of `width` × `height` whose pixels `colour` picks, written with
/// stored (uncompressed) deflate blocks so the test needs no encoder.
pub(crate) fn png(width: u32, height: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    0xEDB8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            raw.extend(colour(x, y));
        }
    }
    let (mut a, mut b) = (1_u32, 0_u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, *b"IHDR", &header);
    chunk(&mut out, *b"IDAT", &zlib);
    chunk(&mut out, *b"IEND", &[]);
    out
}

pub(crate) fn list(provider: &str, state: ModelListState) -> ModelList {
    ModelList {
        provider: ProviderName::new(provider).unwrap(),
        state: Arc::new(Mutex::new(state)),
        fetch: None,
        words: ActionWords::App,
    }
}

pub(crate) fn loaded(provider: &str, models: &[&str]) -> ModelList {
    list(
        provider,
        ModelListState::Loaded(models.iter().map(ToString::to_string).collect()),
    )
}

/// The board's providers: a local Ollama, the `openai` provider on a local
/// server (the model in use), Groq with a key that is not used, Anthropic.
pub(crate) fn board_config() -> agent::Config {
    serde_json::from_value(serde_json::json!({
        "model": {"provider": "openai", "id": "nemotron-3.5-lightning"},
        "providers": {
            "ollama": {"protocol": "openai-compatible", "base_url": "http://127.0.0.1:11434/v1"},
            "openai": {"base_url": "http://127.0.0.1:8080/v1"},
            "groq": {"protocol": "openai-compatible", "base_url": "https://api.groq.com/openai/v1"},
            "anthropic": {}
        }
    }))
    .unwrap()
}

pub(crate) fn window(
    cx: &mut HeadlessAppContext,
    facts: Facts,
    dark: bool,
) -> (gpui_kit::AnyWindowHandle, Entity<SessionView>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut session_view = SessionView::new(
                    None,
                    None,
                    facts,
                    PathBuf::from("/Users/you/lulu-coding-agent"),
                    window,
                    cx,
                );
                session_view.hold_clock_still();
                session_view.set_sessions(
                    vec![SessionRow {
                        tree: None,
                        id: "s-1".to_string(),
                        title: "Shell card says esc skip".to_string(),
                        when: "now".to_string(),
                        age: lulu_app::sessions::Age::Today,
                        at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::days(1),
                        pinned: None,
                    }],
                    Some("s-1".to_string()),
                );
                session_view
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    (handle.into(), entity.unwrap())
}

/// Move the pointer off the overlay (onto the strip, which has no hover), so
/// a board does not bake in the hover of whatever the last click left under
/// the centred panel.
pub(crate) fn park_pointer(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.hover("strip", cx))
        .unwrap();
}

pub(crate) fn save(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    out: &Path,
    name: &str,
) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx.capture_screenshot(handle).expect("Metal rendering");
    super::golden::record(&image, out, name);
}

/// Let a picture's background work finish and draw it: its hash is taken,
/// then its copy decoded, and each step draws again.
pub(crate) fn settle(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) {
    for _ in 0..3 {
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

/// Whether `part` is drawn now.
fn drawn(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    part: &'static str,
) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(part).is_some()
    })
    .unwrap()
}

/// The board's lists: Ollama's two, the server in use's two, Groq's key not
/// used, Anthropic's two.
fn board_lists(openai: ModelListState) -> Vec<ModelList> {
    vec![
        loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
        list("openai", openai),
        list(
            "groq",
            ModelListState::Error(
                agent::present::KeyNotUsed::OtherAddress
                    .line(ActionWords::App)
                    .into(),
            ),
        ),
        loaded("anthropic", &["claude-sonnet-5-5", "claude-opus-5-5"]),
    ]
}

/// The models the board's server in use lists.
fn openai_models() -> ModelListState {
    ModelListState::Loaded(
        ["gpt-oss-20b", "nemotron-3.5-lightning", "qwen3.8-35b-a3b"]
            .map(str::to_string)
            .to_vec(),
    )
}

/// Assert `part` is a menu over `fact`: above it, on its left edge, with no
/// title, keys row or scrim.
fn hangs_over(window: &gpui_kit::Window, fact: &'static str) {
    for part in ["popover-foot", "popover-title", "popover-scrim"] {
        assert!(window.try_find(part).is_none(), "a menu has no {part}");
    }
    let menu = window.find("popover").bounds();
    let fact = window.find(fact).bounds();
    assert!(menu.bottom() <= fact.top(), "above the fact");
    assert!(
        (menu.left() - fact.left()).abs() < px(1.),
        "on its left edge"
    );
}

/// The config of the Effort board: the server in use declares its levels.
fn effort_config() -> agent::Config {
    let mut config = board_config();
    config
        .providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .effort_levels = Some(
        ["none", "low", "medium", "high", "xhigh"]
            .map(str::to_string)
            .to_vec(),
    );
    config.set_effort(&ProviderName::openai(), "low");
    config
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    choosing_changes_the_tray(context());
    the_switchers_search_choose_and_mark(context());
    the_queue_and_a_question(context());
}
