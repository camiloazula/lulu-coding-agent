//! The pins of the Settings sheet on gpui's test platform, on Linux as on
//! macOS: a sheet opened over a window of no session ([`sheet_at`]), drawn,
//! and read as state, never as pixels: which boxes a frame drew
//! (`boxes.rs`). What a frame lays out is the boards'.

mod boxes;

use std::path::Path;

use agent::capabilities_core::{Capability, CapabilitySetting};
use agent::config_writer::ConfigWriter;
use agent::credentials::MemoryStore;
use gpui::TestAppContext;

use super::*;
use crate::views::shell::tests::{window_of, Opened};
use crate::views::test_support::settle;

/// The settings of [`Sample`]: a switch and a text box, which none of the
/// real capabilities has, and a secret.
const SAMPLE_SETTINGS: &[CapabilitySetting] = &[
    CapabilitySetting::boolean("fast", "Fast mode", false),
    CapabilitySetting::text("folder", "Sample folder", "auto", false),
    CapabilitySetting::text("token", "Sample token", "", true),
];

/// A capability with settings and no slot, to open under its row on
/// Capabilities.
struct Sample;

impl Capability for Sample {
    fn name(&self) -> &'static str {
        "sample"
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        SAMPLE_SETTINGS
    }
}

/// What a sheet saves through, on `cfg`, with no agent behind it: the
/// registry of the app's capabilities and [`Sample`], its home in `home`.
fn backend_of(cfg: &agent::Config, home: &Path) -> SettingsBackend {
    let mut writer = ConfigWriter::new(home.join("config.yaml"));
    writer.set_credentials(Arc::new(MemoryStore::new()));
    let storage = agent::StorageDirs::at(home);
    let memory = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::McpCapability::shared();
    let shared: [Arc<dyn Capability>; 2] = [memory, mcp.clone()];
    let registry = lulu_sdk::capabilities::registry(shared);
    registry.register(|_| Arc::new(Sample));
    SettingsBackend {
        saver: Arc::new(Saver::new(cfg.clone(), cfg.clone(), writer)),
        bridge: Bridge::new().unwrap(),
        op_tx: None,
        integrations: Some(Integrations {
            registry: Arc::new(registry),
            mcp,
        }),
        workspace: None,
        home: "~/.lulu".to_string(),
    }
}

/// A Settings sheet up over a window, drawn.
struct Sheet {
    opened: Opened,
    sheet: Entity<SettingsSheet>,
    /// Where its config is written; gone with the sheet.
    _home: tempfile::TempDir,
}

/// The sheet on `section` over a window of no session, on `cfg`, after one
/// frame.
fn sheet_at(cx: &mut TestAppContext, cfg: &agent::Config, section: NavSection) -> Sheet {
    let home = tempfile::tempdir().unwrap();
    let opened = window_of(cx, &[], &[]);
    let backend = backend_of(cfg, home.path());
    let sheet = cx
        .update(|cx| open_with(backend, Show::section(section), cx))
        .expect("Settings opens on the window");
    settle(cx);
    Sheet {
        opened,
        sheet,
        _home: home,
    }
}

impl Sheet {
    /// Act on the sheet, and let the window draw what it notified.
    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut SettingsSheet, &mut Window, &mut Context<SettingsSheet>) -> R,
    ) -> R {
        let result = cx
            .update_window(self.opened.window.into(), |_, window, cx| {
                self.sheet
                    .update(cx, |settings, cx| act(settings, window, cx))
            })
            .unwrap();
        settle(cx);
        result
    }

    /// Read the sheet.
    fn read<R>(&self, cx: &mut TestAppContext, look: impl FnOnce(&SettingsSheet, &App) -> R) -> R {
        cx.update(|cx| look(self.sheet.read(cx), cx))
    }

    /// Draw a frame of the sheet as it is.
    fn draw(&self, cx: &mut TestAppContext) {
        self.update(cx, |_, _, cx| cx.notify());
    }

    /// The boxes the last frame drew.
    fn boxes(&self, cx: &mut TestAppContext) -> Vec<BoxDrawn> {
        self.read(cx, SettingsSheet::boxes_drawn)
    }

    /// The keys of the boxes the last frame drew.
    fn drawn(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.boxes(cx).into_iter().map(|drawn| drawn.id).collect()
    }

    /// Go to `section`, as a press on its name does, and draw.
    fn go(&self, cx: &mut TestAppContext, section: NavSection) {
        self.update(cx, |settings, window, cx| {
            settings.open_section(section, window, cx);
        });
    }

    /// Show `place` on the section on show, as a search or a link does.
    fn show(&self, cx: &mut TestAppContext, place: SettingsTarget) {
        self.update(cx, |settings, window, cx| {
            let section = Some(settings.section);
            settings.show(&Show { section, place }, window, cx);
        });
    }

    /// Press the element `id`, and draw.
    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        cx.update_window(self.opened.window.into(), |_, window, cx| {
            gpui_kit::test::TestWindowExt::click(window, id, cx);
        })
        .unwrap();
        settle(cx);
    }
}

/// A config that draws every page whole: two providers, one of each
/// protocol, a model chosen on the first, and two MCP servers, a command
/// that is owed a key and an address.
fn rich_config() -> agent::Config {
    use agent::config::schema::{CapabilityEntry, ProviderConfig};
    let mut cfg = agent::Config::default();
    cfg.add_provider(
        ProviderName::new("Local Ollama").unwrap(),
        ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:11434/v1".to_string()),
            ..Default::default()
        },
    );
    cfg.add_provider(
        ProviderName::new("anthropic").unwrap(),
        ProviderConfig {
            protocol: Some(agent::BackendProtocol::Anthropic),
            ..Default::default()
        },
    );
    cfg.model = Some("Local Ollama:qwen3-coder".parse().unwrap());
    let servers = serde_json::json!({
        "mine": {"transport": "stdio", "command": "my-server",
                 "secrets": [{"env": "MINE_KEY", "label": "Mine key",
                              "url": "https://example.com/keys"}]},
        "web": {"transport": "http", "url": "http://127.0.0.1:1"},
    });
    cfg.capabilities.insert(
        "mcp".to_string(),
        CapabilityEntry {
            enabled: true,
            configurations: [("servers".to_string(), servers)].into_iter().collect(),
        },
    );
    cfg
}

/// A box as a pin states it: `(key, value, placeholder, masked)`.
fn boxed(id: &str, value: &str, placeholder: &str, masked: bool) -> BoxDrawn {
    BoxDrawn {
        id: id.to_string(),
        value: value.to_string(),
        placeholder: placeholder.to_string(),
        masked,
    }
}
