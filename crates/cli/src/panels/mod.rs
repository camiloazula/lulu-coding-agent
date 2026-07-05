//! Interactive overlay panels.
//!
//! When a slash command opens a panel (e.g. /capabilities), the panel takes
//! over the active content area. Status bar stays. Input bar is hidden — the
//! panel owns the keyboard until the user presses Esc.
//!
//! Each panel renders a list/edit body and a hint bar. Panels mutate the shared
//! runtime/global config Arcs in place and enqueue global-doc writes so changes
//! survive across runs without persisting project overlays.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use config::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

// Re-exported from the single source of truth in `theme` so panels (which
// import these via `super::`) and the rest of the UI can't drift apart.
pub(crate) use crate::theme::{ADD_COLOR, DIM_COLOR, PRIMARY, SECONDARY, THIRD};

pub(crate) mod browser;
pub(crate) mod capabilities;
pub(crate) mod capability_settings;
pub(crate) mod context;
pub(crate) mod logger;
pub(crate) mod mcp;
pub(crate) mod model;
pub(crate) mod model_settings;
pub(crate) mod permissions;
pub(crate) mod provider_edit;
pub(crate) mod session;
pub(crate) mod skills;
pub(crate) mod telemetry;
pub(crate) mod thinking;

pub(crate) use browser::BrowserPanel;
pub(crate) use capabilities::CapabilitiesPanel;
pub(crate) use capability_settings::CapabilitySettingsPanel;
pub(crate) use context::ContextPanel;
pub(crate) use logger::LoggerPanel;
pub(crate) use mcp::McpPanel;
pub(crate) use model::ModelPanel;
pub(crate) use model_settings::ModelSettingsPanel;
pub(crate) use permissions::PermissionsPanel;
pub(crate) use provider_edit::ProviderEditPanel;
pub(crate) use session::SessionPanel;
pub(crate) use skills::SkillsPanel;
pub(crate) use telemetry::TelemetryPanel;
pub(crate) use thinking::ThinkingPanel;

/// Result of a panel's key handler.
#[derive(Debug)]
pub(crate) enum PanelAction {
    /// Keep the panel open, nothing else to do.
    None,
    /// Close the panel.
    Close,
    /// Close and surface a system message to the conversation.
    CloseWithMessage(String),
    /// Load a saved session by id. The CLI dispatches `EngineOp::LoadSession`,
    /// tracks it as a pending reply, then surfaces the result without freezing
    /// the event loop.
    LoadSession(String),
    /// Activate a model: persist it and hot-swap the engine, keeping the panel
    /// open so the user stays on the list (the active marker just moves). The
    /// CLI handles the oneshot reply through pending-reply state.
    SwapModel(String),
    /// Set the active provider's reasoning effort. Applied live by the CLI (no
    /// engine round-trip) — the capability reads it at request time.
    SetThinking(String),
    /// Apply a permission mode (`default` | `bypass`). The CLI routes this
    /// through `App::apply_permission_mode` so the runtime gateway and config
    /// file update together; the panel must NOT poke the runtime itself.
    SetPermissionMode(String),
    /// Tell the engine that `app.config` was mutated and persisted — it
    /// should rebuild its agent bundle so the new `api_key` / `base_url` /
    /// capability slots take effect without a restart.
    ReloadConfig,
    /// Like `ReloadConfig`, but fire-and-forget and deferred past any
    /// in-flight turn — for capability enable/disable, where the new tool set
    /// must apply to the *upcoming* turn and never mid-run.
    RefreshConfig,
    /// Skills panel changed durable trust or reloaded the skill roots. Refresh the
    /// running agent bundle and keep the panel open.
    SkillsRefresh,
    /// Surface a system message while keeping the panel open.
    Message(String),
    /// `/mcp` Reload: re-read global MCP config, reconcile persistent sessions,
    /// refresh MCP inventory, and rebuild the agent bundle.
    McpReload,
    /// Same as `McpReload`, with a panel-originated operation result surfaced
    /// in the turn area first.
    McpReloadWithMessage(String),
    /// `/mcp` Disconnect: close all persistent MCP sessions. The next MCP tool
    /// use reconnects lazily.
    McpDisconnect,
    /// `/browser` Restart: close the running Chrome and relaunch it with the
    /// current settings (also acts as Start when nothing is running). The CLI
    /// awaits `capability_browser::restart()`; the panel stays open so its
    /// Status row reflects the result.
    BrowserRestart,
    /// `/browser` Stop: close the running Chrome. The CLI awaits
    /// `capability_browser::stop()`.
    BrowserStop,
}

/// The set of panels the CLI can have open. `ActivePanel::None` means the
/// regular streaming view is shown.
#[derive(Debug)]
pub(crate) enum ActivePanel {
    None,
    Browser(BrowserPanel),
    Capabilities(CapabilitiesPanel),
    CapabilitySettings(CapabilitySettingsPanel),
    Context(ContextPanel),
    Mcp(McpPanel),
    Model(ModelPanel),
    Permissions(PermissionsPanel),
    Session(SessionPanel),
    Skills(SkillsPanel),
    Thinking(ThinkingPanel),
    Logger(LoggerPanel),
    Telemetry(TelemetryPanel),
}

trait PanelChrome {
    fn height(&self) -> u16;
    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config);
    fn is_editing(&self) -> bool {
        false
    }
    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction;
    fn paste(&mut self, _s: &str) {}
}

impl PanelChrome for BrowserPanel {
    fn height(&self) -> u16 {
        9
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        BrowserPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        BrowserPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        BrowserPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        BrowserPanel::paste(self, s);
    }
}

impl PanelChrome for CapabilitiesPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        CapabilitiesPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        CapabilitiesPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for CapabilitySettingsPanel {
    fn height(&self) -> u16 {
        5
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        CapabilitySettingsPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        CapabilitySettingsPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        CapabilitySettingsPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        CapabilitySettingsPanel::paste(self, s);
    }
}

impl PanelChrome for ContextPanel {
    fn height(&self) -> u16 {
        11
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ContextPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        ContextPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for McpPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config, global_cfg: &Config) {
        McpPanel::render(self, frame, area, global_cfg);
    }

    fn is_editing(&self) -> bool {
        McpPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        McpPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        McpPanel::paste(self, s);
    }
}

impl PanelChrome for ModelPanel {
    fn height(&self) -> u16 {
        14
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ModelPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        ModelPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        ModelPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        ModelPanel::paste(self, s);
    }
}

impl PanelChrome for PermissionsPanel {
    fn height(&self) -> u16 {
        6
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        PermissionsPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        PermissionsPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for SessionPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        SessionPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        SessionPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for SkillsPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        SkillsPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        SkillsPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for ThinkingPanel {
    fn height(&self) -> u16 {
        8
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ThinkingPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        ThinkingPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for LoggerPanel {
    fn height(&self) -> u16 {
        9
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        LoggerPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        LoggerPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for TelemetryPanel {
    fn height(&self) -> u16 {
        7
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        TelemetryPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        TelemetryPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        TelemetryPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        TelemetryPanel::paste(self, s);
    }
}

impl ActivePanel {
    pub(crate) fn is_open(&self) -> bool {
        !matches!(self, ActivePanel::None)
    }

    fn panel(&self) -> Option<&dyn PanelChrome> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::CapabilitySettings(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Thinking(p) => Some(p),
            ActivePanel::Logger(p) => Some(p),
            ActivePanel::Telemetry(p) => Some(p),
        }
    }

    fn panel_mut(&mut self) -> Option<&mut dyn PanelChrome> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::CapabilitySettings(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Thinking(p) => Some(p),
            ActivePanel::Logger(p) => Some(p),
            ActivePanel::Telemetry(p) => Some(p),
        }
    }

    /// How many rows this panel wants in the dropdown chrome area below
    /// the input. Returns 0 when no panel is open. Numbers are tuned per
    /// panel based on its natural content (list/form + hint row).
    /// The viewport sizer in `events::resize_viewport` adds this to the
    /// rest of the chrome, so an N-row panel grows the inline viewport
    /// by N rows when opened and shrinks it back when closed.
    pub(crate) fn height(&self) -> u16 {
        self.panel().map_or(0, PanelChrome::height)
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config) {
        if let Some(panel) = self.panel() {
            panel.render(frame, area, cfg, global_cfg);
        }
    }

    /// Whether the active panel is in a text-editing sub-state. When true,
    /// `handle_key` lets Esc reach the panel (to cancel the edit) instead
    /// of closing the panel outright.
    fn is_editing(&self) -> bool {
        self.panel().is_some_and(PanelChrome::is_editing)
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        // Universal escape: every panel closes on Esc or ← ("back" at the top
        // level backs out of the panel itself) — unless the panel reports
        // is_editing(), which routes the key to the panel instead: mid
        // text-edit Esc cancels the edit (← is inert there, so cursor habits
        // can't drop typed input), and drilled panels (/model, /mcp) treat
        // both as back-to-list.
        if (key.code == KeyCode::Esc || key.code == KeyCode::Left) && !self.is_editing() {
            return PanelAction::Close;
        }
        self.panel_mut().map_or(PanelAction::None, |panel| {
            panel.handle_key(key, cfg, global_cfg, writer)
        })
    }

    /// Route a clipboard paste to the active panel's focused edit field. A
    /// no-op when the panel has no text field or isn't mid-edit — paste
    /// arrives on a separate event path from key presses (bracketed paste),
    /// so without this the text would fall through to the chat composer
    /// hidden behind the panel. The caller forwards a paste here whenever a
    /// panel is open, so it is also the swallow point for non-editing panels.
    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(panel) = self.panel_mut() {
            panel.paste(s);
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Shared chrome
// ─────────────────────────────────────────────────────────────────────────────

/// Render `↑↓ navigate  ↵ open  esc close` style hints. The given `area`
/// is the 2-row hint slot from `split_panel`; row 0 is left blank as a
/// visual separator and row 1 carries the hints, with a 2-space gutter
/// so the hints align with the panel's list items (which use `→ ` /
/// `  ` prefixes).
pub(crate) fn render_hints(frame: &mut Frame, area: Rect, hints: &[(&str, &str)]) {
    let mut spans: Vec<Span<'static>> = vec![Span::raw("  ")];
    for (i, (key, label)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled((*key).to_string(), Style::default().fg(THIRD)));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            (*label).to_string(),
            Style::default().fg(DIM_COLOR),
        ));
    }
    let bottom = Rect::new(
        area.x,
        area.y + area.height.saturating_sub(1),
        area.width,
        1,
    );
    frame.render_widget(Paragraph::new(Line::from(spans)), bottom);
}

/// Layout helper: split the panel area into [body, hints]. The bordered
/// header was removed — panels are identified by the slash command that
/// opened them, no need for an in-frame title. Hint slot is 2 rows: a
/// blank separator row above the actual hint line.
pub(crate) fn split_panel(area: Rect) -> (Rect, Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),    // body
            Constraint::Length(2), // blank + hint row
        ])
        .split(area);
    (chunks[0], chunks[1])
}

pub(crate) fn pad(s: &str, w: usize) -> String {
    let len = s.chars().count();
    match len.cmp(&w) {
        std::cmp::Ordering::Equal => s.to_string(),
        std::cmp::Ordering::Greater => {
            if w <= 1 {
                s.chars().take(w).collect()
            } else {
                format!("{}…", s.chars().take(w - 1).collect::<String>())
            }
        }
        std::cmp::Ordering::Less => {
            let mut out = s.to_string();
            out.push_str(&" ".repeat(w - len));
            out
        }
    }
}

/// Index of the first visible row in a windowed list, chosen so that
/// `selected` stays in view (centered when there's room above and below).
/// `total` is the item count, `page` the number of visible rows. Returns 0
/// when everything fits or the inputs are degenerate.
pub(crate) fn scroll_offset(total: usize, page: usize, selected: usize) -> usize {
    if page == 0 || total <= page {
        return 0;
    }
    let half = page / 2;
    if selected < half {
        0
    } else if selected >= total - half {
        total - page
    } else {
        selected - half
    }
}

/// Clone the active runtime/global configs, apply `mutate`, enqueue the global
/// doc for persistence, and swap both Arcs. The single path panels take to
/// change persisted config, so the clone → save → swap contract lives here.
pub(crate) fn apply_config_change(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
) {
    apply_config_change_with(cfg, global_cfg, writer, mutate, |_| {});
}

/// Like [`apply_config_change`], but runs `after_save` on the new config
/// after it is persisted and before the `Arc` swap — for live-apply side
/// effects (e.g. re-initialising telemetry) that must read the saved values.
pub(crate) fn apply_config_change_with(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
    after_save: impl FnOnce(&Config),
) {
    let mut new_global = (**global_cfg).clone();
    mutate(&mut new_global);
    let mut new_cfg = (**cfg).clone();
    mutate(&mut new_cfg);
    writer.save(new_global.clone());
    after_save(&new_cfg);
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
}

/// The selection-marker span for a list row: `"→ "` when selected, two
/// spaces otherwise, styled in the accent color. The single source of truth
/// for the cursor glyph every panel renders.
pub(crate) fn prefix_span(is_sel: bool) -> Span<'static> {
    Span::styled(
        if is_sel { "→ " } else { "  " },
        Style::default().fg(PRIMARY),
    )
}

/// Char width of the fixed selection prefix every edit-field row carries
/// ([`prefix_span`] renders `"→ "` / `"  "`). Owned here so the value column,
/// and the cursor column derived from it in [`set_cursor_at_field_end`], stay
/// in one place instead of being re-encoded as a magic offset per panel.
pub(crate) const EDIT_PREFIX_W: u16 = 2;

/// The (value, color) pair for a boolean toggle row: accent `on` / dim `off`.
/// Shared by the panels that render an enabled/headless-style toggle.
pub(crate) fn bool_display(on: bool) -> (String, Color) {
    if on {
        ("on".to_string(), PRIMARY)
    } else {
        ("off".to_string(), DIM_COLOR)
    }
}

/// Render a text-field value: the live edit buffer when editing (the real
/// terminal cursor is parked at its end), a dim placeholder when unset,
/// otherwise the stored value.
pub(crate) fn text_value(
    stored: &str,
    edit_buffer: Option<&String>,
    placeholder: &str,
) -> (String, Color) {
    if let Some(buf) = edit_buffer {
        (buf.clone(), PRIMARY)
    } else if stored.is_empty() {
        (placeholder.to_string(), DIM_COLOR)
    } else {
        (stored.to_string(), DIM_COLOR)
    }
}

/// Build the standard 3-span edit-field row: the [`prefix_span`] selection
/// marker, a padded bold label (accent when selected, else secondary), then
/// the value in `value_color`. The fixed [`EDIT_PREFIX_W`] prefix means the
/// value always starts at column `EDIT_PREFIX_W + label_w` — the same column
/// [`set_cursor_at_field_end`] parks the cursor at, so the two can't drift.
pub(crate) fn edit_field_line(
    label: &str,
    label_w: usize,
    is_sel: bool,
    value: String,
    value_color: Color,
) -> Line<'static> {
    let label_color = if is_sel { PRIMARY } else { SECONDARY };
    Line::from(vec![
        prefix_span(is_sel),
        Span::styled(
            pad(label, label_w),
            Style::default()
                .fg(label_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(value, Style::default().fg(value_color)),
    ])
}

/// Park the terminal cursor at the end of an edit field's value. `area` is
/// the panel body, `row` the selected row index, `chars` the value's char
/// count, and `label_w` the padded label width. The value column is derived
/// here from the fixed [`EDIT_PREFIX_W`]-cell selection prefix plus the label
/// width, so callers no longer hardcode a magic column offset (which had to
/// stay in lockstep with [`edit_field_line`]). Shared by the edit panels.
pub(crate) fn set_cursor_at_field_end(
    frame: &mut Frame,
    area: Rect,
    row: usize,
    chars: usize,
    label_w: usize,
) {
    let col_offset = EDIT_PREFIX_W + label_w as u16;
    let cur_x = area.x + col_offset + chars as u16;
    let cur_y = area.y + row as u16;
    frame.set_cursor_position((cur_x.min(area.right().saturating_sub(1)), cur_y));
}

/// Render a TableList-style scrollable selectable list. Returns (visible, offset).
pub(crate) fn render_table_list<F>(
    frame: &mut Frame,
    area: Rect,
    items: usize,
    selected: usize,
    mut render_row: F,
) where
    F: FnMut(usize, bool) -> Line<'static>,
{
    let page = area.height as usize;
    if items == 0 || page == 0 {
        let para = Paragraph::new(Line::from(Span::styled(
            "  (nothing to show)",
            Style::default().fg(DIM_COLOR),
        )));
        frame.render_widget(para, area);
        return;
    }
    let offset = scroll_offset(items, page, selected);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for i in 0..page.min(items - offset) {
        let real = offset + i;
        let sel = real == selected;
        lines.push(render_row(real, sel));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// Apply a plain text-edit keystroke to `buf`: Backspace pops, an unmodified
/// Char appends. Returns true if the key was consumed. Like
/// [`handle_query_input`] but without the selection-index reset — for the
/// edit panels' single-field buffers. (Panels needing input validation, e.g.
/// digit-only fields, must keep their own handler.)
pub(crate) fn handle_text_edit_input(key: KeyEvent, buf: &mut String) -> bool {
    use crossterm::event::KeyModifiers;
    match key.code {
        KeyCode::Backspace => {
            buf.pop();
            true
        }
        KeyCode::Char(ch)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            buf.push(ch);
            true
        }
        _ => false,
    }
}

/// Append a clipboard paste to a single-line edit buffer, dropping control
/// characters. Bracketed paste delivers the clipboard verbatim, including any
/// trailing newline or embedded tabs; stripping them keeps a multi-line
/// clipboard from corrupting a single-line field (API key, base URL) or
/// smuggling in a literal newline that a panel would treat as a field-save.
pub(crate) fn paste_into_buffer(buf: &mut String, s: &str) {
    buf.extend(s.chars().filter(|c| !c.is_control()));
}

pub(crate) fn handle_arrow_navigation(key: KeyEvent, idx: &mut usize, n: usize) -> bool {
    if n == 0 {
        return false;
    }
    if key.code == KeyCode::Up {
        if *idx > 0 {
            *idx -= 1;
        }
        return true;
    }
    if key.code == KeyCode::Down {
        if *idx + 1 < n {
            *idx += 1;
        }
        return true;
    }
    if key.code == KeyCode::Home {
        *idx = 0;
        return true;
    }
    if key.code == KeyCode::End {
        *idx = n - 1;
        return true;
    }
    false
}

/// Like [`handle_arrow_navigation`], but skips rows for which `selectable`
/// returns false (e.g. section headers). Up/Down move to the nearest
/// selectable row in that direction; at a boundary — when there is no further
/// selectable row — `idx` stays put, so the cursor never lands on a
/// non-selectable row or scrolls off the list. Home/End jump to the first/last
/// selectable row. Returns true if `key` was a navigation key.
pub(crate) fn handle_arrow_navigation_skip(
    key: KeyEvent,
    idx: &mut usize,
    n: usize,
    selectable: impl Fn(usize) -> bool,
) -> bool {
    if n == 0 {
        return false;
    }
    match key.code {
        KeyCode::Up | KeyCode::Down => {
            let step: isize = if key.code == KeyCode::Up { -1 } else { 1 };
            let mut i = *idx as isize + step;
            while i >= 0 && i < n as isize {
                if selectable(i as usize) {
                    *idx = i as usize;
                    break;
                }
                i += step;
            }
            // No selectable row further in that direction → stay put.
            true
        }
        KeyCode::Home => {
            if let Some(i) = (0..n).find(|&i| selectable(i)) {
                *idx = i;
            }
            true
        }
        KeyCode::End => {
            if let Some(i) = (0..n).rev().find(|&i| selectable(i)) {
                *idx = i;
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn paste_into_buffer_appends_and_strips_control_chars() {
        let mut buf = String::from("sk-");
        // A clipboard with a trailing newline and an embedded tab — both must
        // be dropped so a single-line field stays single-line and no literal
        // newline reaches a panel's save handler.
        paste_into_buffer(&mut buf, "abc123\tDEF\n");
        assert_eq!(buf, "sk-abc123DEF");
        // Unicode is preserved; only control chars are filtered.
        let mut u = String::new();
        paste_into_buffer(&mut u, "café\r\n");
        assert_eq!(u, "café");
    }

    // A 5-row list whose rows 0 and 3 are non-selectable headers, so the
    // selectable rows are {1, 2, 4} — the same shape as a capabilities panel
    // with two `[slot]`/`[open]` sections.
    fn selectable(i: usize) -> bool {
        matches!(i, 1 | 2 | 4)
    }

    fn nav(code: KeyCode, idx: usize) -> usize {
        let mut idx = idx;
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        assert!(handle_arrow_navigation_skip(key, &mut idx, 5, selectable));
        idx
    }

    #[test]
    fn up_at_top_boundary_stays_on_first_selectable() {
        // The reported bug: Up from the first selectable row must NOT fall
        // onto header row 0 (where the cursor would vanish) — it stays put.
        assert_eq!(nav(KeyCode::Up, 1), 1);
    }

    #[test]
    fn down_at_bottom_boundary_stays_on_last_selectable() {
        assert_eq!(nav(KeyCode::Down, 4), 4);
    }

    #[test]
    fn down_skips_interior_header() {
        // From row 2, Down skips header 3 and lands on selectable 4.
        assert_eq!(nav(KeyCode::Down, 2), 4);
    }

    #[test]
    fn up_skips_interior_header() {
        // From row 4, Up skips header 3 and lands on selectable 2.
        assert_eq!(nav(KeyCode::Up, 4), 2);
    }

    #[test]
    fn home_and_end_skip_headers() {
        // Home → first selectable (1, not header 0); End → last selectable (4).
        assert_eq!(nav(KeyCode::Home, 4), 1);
        assert_eq!(nav(KeyCode::End, 1), 4);
    }

    #[test]
    fn empty_list_is_not_consumed() {
        let mut idx = 0;
        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        assert!(!handle_arrow_navigation_skip(key, &mut idx, 0, |_| true));
    }

    #[test]
    fn non_nav_key_is_not_consumed() {
        let mut idx = 1;
        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert!(!handle_arrow_navigation_skip(key, &mut idx, 5, selectable));
        assert_eq!(idx, 1);
    }

    #[test]
    fn scroll_offset_keeps_selection_in_view() {
        // Everything fits → no scroll.
        assert_eq!(scroll_offset(5, 8, 4), 0);
        // Degenerate page → no scroll, no panic.
        assert_eq!(scroll_offset(10, 0, 3), 0);

        // 16 items, 8-row window.
        assert_eq!(scroll_offset(16, 8, 0), 0, "top stays at offset 0");
        assert_eq!(scroll_offset(16, 8, 3), 0, "still within the top half");
        assert_eq!(scroll_offset(16, 8, 8), 4, "centered (selected - page/2)");

        // The bug the palette had: the last item must stay on-screen. The
        // offset clamps to total - page, keeping the selected row inside the
        // visible window [offset, offset + page).
        let off = scroll_offset(16, 8, 15);
        assert_eq!(off, 8);
        assert!(15 >= off && 15 < off + 8);
    }
}
