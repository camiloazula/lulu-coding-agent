//! `ModelPanel`: the unified `/model` surface — provider, model, and settings
//! in one place.
//!
//! The two supported providers (Anthropic and `OpenAI`) are tabs. Each tab starts
//! with that provider's configuration summary and then shows only its live
//! model list. The globally-active model is marked with a bullet. The verbs are:
//!   - **space** on a model row → activate it (persist + hot-swap; the panel
//!     stays open and the bullet moves). This is the only activation gesture.
//!   - **enter** on a provider field (API key, base URL) edits it in place on
//!     the same row; enter again saves, esc cancels. Enter on the `OpenAI`
//!     tools row toggles it. Enter on a model opens its sampling settings.
//!   - **left/right/tab** switches provider tabs without changing the model.
//!
//! Model lists are pulled live (no cache) per provider at open time; a provider
//! with no API key shows an inline note (fill the API key row to fetch). There
//! is no search box and no `/model <name>` fast path — the two short fixed
//! lists don't need filtering.

use std::sync::{Arc, Mutex, PoisonError};

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use agent::config::{Config, ModelRef, Provider};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Tabs,
};

use super::{
    handle_arrow_navigation_skip, inset_panel_content, prefix_span, render_table_list,
    scroll_offset, split_panel, ModelSettingsPanel, PanelAction, CLOSE_ESC, MOVE,
};
use crate::format::Unset;
use crate::keymap::{Action, Binding, Key, Keymap};
use crate::theme::theme;

/// Padded label column for the provider field rows (`API key`, `Base URL`,
/// `Tools`); the edited value starts right after it.
const LABEL_W: usize = 10;

/// Index of the first selectable row on every provider tab: `rows` always
/// opens with the `Provider` section label, then the API-key field.
const FIRST_FIELD_ROW: usize = 1;

#[derive(Debug)]
enum ModelListState {
    Loading,
    /// Bare model names for this provider (no `provider:` prefix).
    Loaded(Vec<String>),
    Error(String),
}

/// One fixed provider's header row plus its live model-list fetch. The fetch
/// is aborted on drop so closing the panel cancels in-flight requests.
#[derive(Debug)]
struct ProviderEntry {
    provider: Provider,
    state: Arc<Mutex<ModelListState>>,
    fetch: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ProviderEntry {
    fn drop(&mut self) {
        if let Some(h) = self.fetch.take() {
            h.abort();
        }
    }
}

/// One provider setting, edited on its own row of the provider tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderField {
    ApiKey,
    BaseUrl,
    /// The `OpenAI` strict-tools toggle (`strict` / `native`); the Anthropic
    /// protocol has no equivalent, so the row only exists on that tab.
    Tools,
}

impl ProviderField {
    fn label(self) -> &'static str {
        match self {
            Self::ApiKey => "API key",
            Self::BaseUrl => "Base URL",
            Self::Tools => "Tools",
        }
    }
}

/// An in-place text edit of one provider field. Lives on the row itself: the
/// value column shows the buffer (masked for the key) and the terminal cursor
/// parks at its end.
#[derive(Debug)]
struct FieldEdit {
    provider: Provider,
    field: ProviderField,
    buffer: String,
}

impl FieldEdit {
    /// What the row shows while editing: the key is masked as it is typed.
    fn display(&self) -> String {
        if self.field == ProviderField::ApiKey {
            "*".repeat(crate::ui_text::display_width(&self.buffer))
        } else {
            self.buffer.clone()
        }
    }
}

/// A rendered row in the active provider tab. Provider fields and models are
/// selectable; section labels and fetch status are not.
enum Row {
    Field {
        provider: Provider,
        field: ProviderField,
        value: String,
        /// Rendered dim: a hint (`not set`, `default`) or the masked key.
        placeholder: bool,
    },
    Section(String),
    /// An empty spacer row between the provider fields and the model list.
    Blank,
    Model {
        /// The selection this row represents. Carried whole so activating or
        /// drilling into it needs no reconstruction from a rendered label.
        reference: ModelRef,
        active: bool,
    },
    Note(String),
    Error(String),
}

#[derive(Debug)]
pub(crate) struct ModelPanel {
    providers: Vec<ProviderEntry>,
    provider_idx: usize,
    idx: usize,
    /// `Some` while drilled into a model's sampling settings.
    settings: Option<ModelSettingsPanel>,
    /// `Some` while a provider field row is being edited in place.
    edit: Option<FieldEdit>,
}

impl ModelPanel {
    pub(crate) fn new(cfg: &Config) -> Self {
        let providers = Provider::ALL
            .into_iter()
            .map(|provider| {
                let state = Arc::new(Mutex::new(ModelListState::Loading));
                let fetch = spawn_models_fetch(state.clone(), provider, cfg);
                ProviderEntry {
                    provider,
                    state,
                    fetch,
                }
            })
            .collect();
        let active_provider = cfg.model.as_ref().map(|model| model.provider);
        let provider_idx = Provider::ALL
            .iter()
            .position(|provider| Some(*provider) == active_provider)
            .unwrap_or(0);
        Self {
            providers,
            provider_idx,
            idx: FIRST_FIELD_ROW,
            settings: None,
            edit: None,
        }
    }

    /// A panel whose model lists are already in, with no fetch spawned: for
    /// rendering tests (the screenshot harness) that need the loaded shape
    /// without a network or a runtime. Providers absent from `models` show
    /// their empty list; the tab opens on `cfg.model`'s provider as usual.
    #[cfg(test)]
    pub(crate) fn with_loaded_models(cfg: &Config, models: &[(Provider, Vec<String>)]) -> Self {
        let providers = Provider::ALL
            .into_iter()
            .map(|provider| {
                let loaded = models
                    .iter()
                    .find(|(p, _)| *p == provider)
                    .map(|(_, ids)| ids.clone())
                    .unwrap_or_default();
                ProviderEntry {
                    provider,
                    state: Arc::new(Mutex::new(ModelListState::Loaded(loaded))),
                    fetch: None,
                }
            })
            .collect();
        let active_provider = cfg.model.as_ref().map(|model| model.provider);
        let provider_idx = Provider::ALL
            .iter()
            .position(|provider| Some(*provider) == active_provider)
            .unwrap_or(0);
        Self {
            providers,
            provider_idx,
            idx: FIRST_FIELD_ROW,
            settings: None,
            edit: None,
        }
    }

    /// Whether esc should be handled by us rather than closing the overlay.
    /// True while a field is edited in place (esc cancels the edit) or the
    /// settings drill is open (esc backs out); false on the bare list, where
    /// esc closes the panel.
    pub(crate) fn is_editing(&self) -> bool {
        self.settings.is_some() || self.edit.is_some()
    }

    /// Forward a clipboard paste to the field being edited (no-op otherwise).
    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(edit) = self.edit.as_mut() {
            super::paste_into_buffer(&mut edit.buffer, s);
        } else if let Some(settings) = self.settings.as_mut() {
            settings.paste(s);
        }
    }

    /// Build the current tab's rows: the provider's fields first, then its
    /// model list.
    fn rows(&self, cfg: &Config) -> Vec<Row> {
        let mut out = Vec::new();
        let Some(p) = self.providers.get(self.provider_idx) else {
            return out;
        };
        let provider = p.provider;
        out.push(Row::Section("Provider".to_string()));
        let configured = cfg.api_key(provider).is_some();
        out.push(Row::Field {
            provider,
            field: ProviderField::ApiKey,
            // A stored key is shown as a fixed mask, never its value or length.
            value: if configured {
                Unset::Secret
            } else {
                Unset::NotSet
            }
            .render(),
            placeholder: true,
        });
        let base_url = cfg.provider_base_url(provider);
        out.push(Row::Field {
            provider,
            field: ProviderField::BaseUrl,
            placeholder: base_url.is_none(),
            value: base_url.unwrap_or_else(|| Unset::Default(None).render()),
        });
        if provider == Provider::OpenAi {
            let custom_endpoint = cfg.provider_base_url(provider).is_some();
            let strict = cfg
                .constrain_tools(provider)
                .unwrap_or_else(|| agent::providers::strict_tools_default(custom_endpoint));
            out.push(Row::Field {
                provider,
                field: ProviderField::Tools,
                value: if strict { "strict" } else { "native" }.to_string(),
                placeholder: false,
            });
        }
        out.push(Row::Blank);
        let guard = p.state.lock().unwrap_or_else(PoisonError::into_inner);
        // The header carries the count once the list is in; while loading or
        // on an error there is no number worth showing.
        out.push(Row::Section(match &*guard {
            ModelListState::Loaded(models) => format!("Models ({})", models.len()),
            ModelListState::Loading | ModelListState::Error(_) => "Models".to_string(),
        }));
        match &*guard {
            ModelListState::Loading => out.push(Row::Note("loading models…".to_string())),
            ModelListState::Error(msg) => out.push(Row::Error(msg.clone())),
            ModelListState::Loaded(models) if models.is_empty() => {
                out.push(Row::Note("(no models)".to_string()));
            }
            ModelListState::Loaded(models) => {
                for bare in models {
                    let reference = ModelRef::new(p.provider, bare.clone());
                    out.push(Row::Model {
                        active: cfg.is_active_model(&reference),
                        reference,
                    });
                }
            }
        }
        out
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        if let Some(settings) = &self.settings {
            settings.render(frame, area, cfg);
            return;
        }

        let (body, hints) = split_panel(area);
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(2), Constraint::Min(1)])
            .split(body);
        self.render_tabs(frame, chunks[0]);
        let rows = self.rows(cfg);
        let n = rows.len();
        let sel = self.idx.min(n.saturating_sub(1));
        let list = chunks[1];
        let edit = self.edit.as_ref();
        render_table_list(frame, list, n, sel, |i, is_sel| match &rows[i] {
            Row::Field {
                field,
                value,
                placeholder,
                ..
            } => {
                // Only section labels carry the secondary orange: labels and
                // values sit in the terminal foreground, the selected row in
                // the accent, hints dim. The row being edited shows the live
                // buffer in the accent colour, trimmed to keep the caret end
                // visible.
                let (value, value_style) = match edit.filter(|e| e.field == *field) {
                    Some(e) => (
                        super::edit::edit_field_view(&e.display(), list.width as usize, LABEL_W),
                        Style::default().fg(theme().accent),
                    ),
                    None if *placeholder => (value.clone(), Style::default().fg(theme().hint)),
                    None if is_sel => (value.clone(), Style::default().fg(theme().accent)),
                    None => (value.clone(), Style::default()),
                };
                let label_style = if is_sel {
                    Style::default()
                        .fg(theme().accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                Line::from(vec![
                    prefix_span(is_sel),
                    Span::styled(super::pad(field.label(), LABEL_W), label_style),
                    Span::styled(value, value_style),
                ])
            }
            Row::Blank => Line::from(""),
            Row::Section(label) => Line::from(Span::styled(
                format!("  {label}"),
                Style::default()
                    .fg(theme().text)
                    .add_modifier(Modifier::BOLD),
            )),
            // The active model is the one in accent bold; no marker glyph, so
            // the names sit flush under the section label. The cursor row is
            // shown by the selection mark alone.
            Row::Model { reference, active } => Line::from(vec![
                // On the active row the name already carries the accent, so
                // the cursor mark steps back to dim rather than stacking two
                // highlights.
                if *active && is_sel {
                    Span::styled(super::SELECTION_MARK, Style::default().fg(theme().hint))
                } else {
                    prefix_span(is_sel)
                },
                Span::styled(
                    reference.id.clone(),
                    if *active {
                        Style::default()
                            .fg(theme().accent)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                    },
                ),
            ]),
            Row::Note(text) => Line::from(vec![Span::styled(
                format!("    {text}"),
                Style::default().fg(theme().hint),
            )]),
            Row::Error(text) => Line::from(vec![Span::styled(
                format!("    {text}"),
                Style::default().fg(theme().err),
            )]),
        });

        // Park the real terminal cursor at the end of the value being edited,
        // on its row as scrolled by the list.
        if let Some(e) = edit {
            let offset = scroll_offset(n, list.height as usize, sel);
            if sel >= offset {
                super::set_cursor_at_field_end(frame, list, sel - offset, &e.display(), LABEL_W);
            }
        }

        self.keymap().render_hint_row(frame, hints);
    }

    /// The provider tab, a field edited in place, or the model settings
    /// sub-screen. `←` `→` switch provider, so `esc` alone closes the tab.
    pub(crate) fn keymap(&self) -> Keymap {
        if self.is_editing() {
            return self
                .settings
                .as_ref()
                .map_or_else(Keymap::field, ModelSettingsPanel::keymap);
        }
        Keymap::sheet(vec![
            MOVE,
            Binding::new(
                &[Key::LEFT, Key::RIGHT, Key::TAB, Key::SHIFT_TAB],
                Action::Provider,
            ),
            Binding::new(&[Key::SPACE], Action::UseModel),
            Binding::new(&[Key::ENTER], Action::EditOrOpen),
            CLOSE_ESC,
        ])
    }

    /// Restart one provider's model-list fetch after its settings changed: a
    /// new key or base URL can change which models are listable.
    fn refetch(&mut self, provider: Provider, cfg: &Config) {
        if let Some(entry) = self.providers.iter_mut().find(|e| e.provider == provider) {
            if let Some(old) = entry.fetch.take() {
                old.abort();
            }
            *entry.state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Loading;
            entry.fetch = spawn_models_fetch(entry.state.clone(), entry.provider, cfg);
        }
    }

    /// Commit an in-place field edit. An empty key is a no-op (never clears a
    /// stored key by accident); an empty base URL clears the override.
    fn save_field(
        &mut self,
        edit: FieldEdit,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let FieldEdit {
            provider,
            field,
            buffer,
        } = edit;
        let value = buffer.trim().to_string();
        match field {
            ProviderField::ApiKey => {
                if value.is_empty() {
                    return PanelAction::None;
                }
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.providers.entry(provider).or_default().api_key = Some(value.clone().into());
                });
            }
            ProviderField::BaseUrl => {
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.providers.entry(provider).or_default().base_url =
                        (!value.is_empty()).then(|| value.clone());
                });
            }
            ProviderField::Tools => return PanelAction::None,
        }
        self.refetch(provider, cfg);
        // Push the new credentials into the running agent so the user does
        // not have to restart to clear a 401.
        PanelAction::ReloadConfig
    }

    fn render_tabs(&self, frame: &mut Frame, area: Rect) {
        let titles = self
            .providers
            .iter()
            .map(|provider| Line::from(provider_display_name(provider.provider)))
            .collect::<Vec<_>>();
        let tabs = Tabs::new(titles)
            .select(self.provider_idx)
            .style(Style::default().fg(theme().text))
            .highlight_style(
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            )
            .divider(Span::styled(" ", Style::default().fg(theme().hint)))
            .padding("", "  ");
        frame.render_widget(tabs, inset_panel_content(area));
    }

    fn move_provider(&mut self, delta: isize) {
        let last = self.providers.len().saturating_sub(1);
        self.provider_idx = self.provider_idx.saturating_add_signed(delta).min(last);
        self.idx = FIRST_FIELD_ROW;
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        // ── model settings drill: delegate, but own the back gesture ─────────
        if let Some(settings) = &mut self.settings {
            // Esc or ← while not editing a field → back to the provider tab.
            // Both are inert mid-edit so a cursor habit cannot accidentally
            // close the editor.
            if (key.code == KeyCode::Esc || key.code == KeyCode::Left) && !settings.is_editing() {
                self.settings = None;
                return PanelAction::None;
            }
            return match settings.handle_key(key, cfg, global_cfg, writer) {
                PanelAction::Close => {
                    self.settings = None;
                    PanelAction::None
                }
                other => other,
            };
        }

        // ── a provider field being edited in place ──────────────────────────
        if self.edit.is_some() {
            match key.code {
                KeyCode::Enter => {
                    if let Some(edit) = self.edit.take() {
                        return self.save_field(edit, cfg, global_cfg, writer);
                    }
                }
                KeyCode::Esc => self.edit = None,
                _ => {
                    if let Some(edit) = self.edit.as_mut() {
                        super::handle_text_edit_input(key, &mut edit.buffer);
                    }
                }
            }
            return PanelAction::None;
        }

        // ── the provider tab ────────────────────────────────────────────────
        match key.code {
            KeyCode::Tab | KeyCode::Right => {
                self.move_provider(1);
                return PanelAction::None;
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.move_provider(-1);
                return PanelAction::None;
            }
            _ => {}
        }

        let rows = self.rows(cfg);
        let n = rows.len();
        if handle_arrow_navigation_skip(key, &mut self.idx, n, |i| {
            matches!(rows[i], Row::Field { .. } | Row::Model { .. })
        }) {
            return PanelAction::None;
        }
        let sel = self.idx.min(n.saturating_sub(1));
        match key.code {
            KeyCode::Char(' ') => {
                if let Some(Row::Model { reference, .. }) = rows.get(sel) {
                    return PanelAction::SwapModel(reference.clone());
                }
                PanelAction::None
            }
            KeyCode::Enter => match rows.get(sel) {
                Some(Row::Model { reference, .. }) => {
                    self.settings = Some(ModelSettingsPanel::new(reference.clone(), cfg));
                    PanelAction::None
                }
                Some(Row::Field {
                    provider,
                    field: ProviderField::Tools,
                    ..
                }) => {
                    // Toggle constrained tool calls and persist an explicit
                    // value; the agent rebuilds the provider on reload.
                    let provider = *provider;
                    let custom_endpoint = cfg.provider_base_url(provider).is_some();
                    let on = !cfg
                        .constrain_tools(provider)
                        .unwrap_or_else(|| agent::providers::strict_tools_default(custom_endpoint));
                    super::apply_config_change(cfg, global_cfg, writer, |c| {
                        c.providers.entry(provider).or_default().constrain_tools = Some(on);
                    });
                    PanelAction::ReloadConfig
                }
                Some(Row::Field {
                    provider, field, ..
                }) => {
                    // The key is typed fresh (never shown); the URL starts from
                    // the stored value.
                    let buffer = match field {
                        ProviderField::BaseUrl => {
                            cfg.provider_base_url(*provider).unwrap_or_default()
                        }
                        ProviderField::ApiKey | ProviderField::Tools => String::new(),
                    };
                    self.edit = Some(FieldEdit {
                        provider: *provider,
                        field: *field,
                        buffer,
                    });
                    PanelAction::None
                }
                _ => PanelAction::None,
            },
            _ => PanelAction::None,
        }
    }
}

// ── fetch helpers ───────────────────────────────────────────────────────────

fn provider_display_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Anthropic",
        Provider::OpenAi => "OpenAI",
    }
}

/// How long the panel waits for a provider's model list before reporting a
/// timeout. Interactive budget, deliberately short: the row is blocking a user
/// who is looking at it.
const MODEL_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Spawn the live model-list fetch for one provider, writing bare model names
/// into `state`. Returns `None` (and sets an Error note) when the provider has
/// no API key, so the fetch never starts.
fn spawn_models_fetch(
    state: Arc<Mutex<ModelListState>>,
    provider: Provider,
    cfg: &Config,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_models_fetch_within(state, provider, cfg, MODEL_LIST_TIMEOUT)
}

/// [`spawn_models_fetch`] with an explicit deadline, so a test can exercise the
/// timeout branch without waiting the interactive budget.
fn spawn_models_fetch_within(
    state: Arc<Mutex<ModelListState>>,
    provider: Provider,
    cfg: &Config,
    timeout: std::time::Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    if cfg.api_key(provider).is_none() {
        *state.lock().unwrap_or_else(PoisonError::into_inner) =
            ModelListState::Error("no api key — add one in the API key row above".to_string());
        return None;
    }
    let cfg = cfg.clone();
    Some(tokio::spawn(async move {
        // The panel is interactive, so it needs a deadline the transport does
        // not give it; the helper explains a timeout in terms of the endpoint.
        let next = match agent::providers::resolver::list_models(provider, &cfg, timeout).await {
            Ok(ids) => ModelListState::Loaded(ids),
            Err(message) => ModelListState::Error(message),
        };
        if let Ok(mut g) = state.lock() {
            *g = next;
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> ModelPanel {
        ModelPanel {
            providers: vec![
                ProviderEntry {
                    provider: Provider::Anthropic,
                    state: Arc::new(Mutex::new(ModelListState::Loaded(vec![
                        "claude-test".to_string()
                    ]))),
                    fetch: None,
                },
                ProviderEntry {
                    provider: Provider::OpenAi,
                    state: Arc::new(Mutex::new(ModelListState::Loaded(vec![
                        "gpt-test".to_string()
                    ]))),
                    fetch: None,
                },
            ],
            provider_idx: 0,
            idx: FIRST_FIELD_ROW,
            settings: None,
            edit: None,
        }
    }

    fn field_row(panel: &ModelPanel, cfg: &Config, wanted: ProviderField) -> usize {
        panel
            .rows(cfg)
            .iter()
            .position(|row| matches!(row, Row::Field { field, .. } if *field == wanted))
            .expect("fixture has the field row")
    }

    fn press(
        panel: &mut ModelPanel,
        code: KeyCode,
        cfg: &mut Arc<Config>,
        global: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        panel.handle_key(KeyEvent::from(code), cfg, global, writer)
    }

    #[test]
    fn each_tab_starts_with_its_provider_fields_and_only_shows_its_models() {
        let cfg = Config {
            model: Some("openai:gpt-test".parse().unwrap()),
            ..Config::default()
        };
        let mut panel = panel();

        let anthropic_rows = panel.rows(&cfg);
        assert!(matches!(
            anthropic_rows.first(),
            Some(Row::Section(label)) if label == "Provider"
        ));
        assert!(anthropic_rows
            .iter()
            .any(|row| matches!(row, Row::Section(label) if label == "Models (1)")));
        assert!(matches!(
            anthropic_rows.get(1),
            Some(Row::Field {
                provider: Provider::Anthropic,
                field: ProviderField::ApiKey,
                placeholder: true,
                ..
            })
        ));
        // The tools toggle only exists on the OpenAI tab.
        assert!(!anthropic_rows.iter().any(|row| matches!(
            row,
            Row::Field {
                field: ProviderField::Tools,
                ..
            }
        )));
        assert!(anthropic_rows.iter().any(|row| matches!(
            row,
            Row::Model { reference, active: false } if reference.to_string() == "anthropic:claude-test"
        )));
        assert!(!anthropic_rows.iter().any(|row| matches!(
            row,
            Row::Model { reference, .. } if reference.to_string() == "openai:gpt-test"
        )));

        panel.move_provider(1);
        let openai_rows = panel.rows(&cfg);
        assert!(openai_rows.iter().any(|row| matches!(
            row,
            Row::Field {
                provider: Provider::OpenAi,
                field: ProviderField::Tools,
                ..
            }
        )));
        assert!(openai_rows.iter().any(|row| matches!(
            row,
            Row::Model { reference, active: true } if reference.to_string() == "openai:gpt-test"
        )));
    }

    #[test]
    fn switching_tabs_resets_focus_without_changing_active_model() {
        let mut cfg = Arc::new(Config {
            model: Some("anthropic:claude-test".parse().unwrap()),
            ..Config::default()
        });
        let mut global_cfg = cfg.clone();
        let writer = ConfigWriter::test_sink();
        let mut panel = panel();
        panel.idx = 5;

        let action = panel.handle_key(
            KeyEvent::from(KeyCode::Tab),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert!(matches!(action, PanelAction::None));
        assert_eq!(panel.provider_idx, 1);
        assert_eq!(panel.idx, FIRST_FIELD_ROW);
        assert!(matches!(
            panel.rows(&cfg).get(panel.idx),
            Some(Row::Field {
                field: ProviderField::ApiKey,
                ..
            })
        ));
        assert_eq!(cfg.model, Some("anthropic:claude-test".parse().unwrap()));
    }

    #[test]
    fn left_arrow_switches_tabs_through_active_panel_instead_of_closing() {
        let mut active = crate::panels::ActivePanel::Model(panel());
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = cfg.clone();
        let writer = ConfigWriter::test_sink();

        let action = active.handle_key(
            KeyEvent::from(KeyCode::Right),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );
        assert!(matches!(action, PanelAction::None));

        let action = active.handle_key(
            KeyEvent::from(KeyCode::Left),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert!(matches!(action, PanelAction::None));
        let crate::panels::ActivePanel::Model(model) = active else {
            panic!("model panel should remain open");
        };
        assert_eq!(model.provider_idx, 0);
    }

    #[test]
    fn space_selects_model_and_enter_opens_its_settings() {
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = cfg.clone();
        let writer = ConfigWriter::test_sink();

        let mut selecting = panel();
        selecting.idx = selecting
            .rows(&cfg)
            .iter()
            .position(|row| matches!(row, Row::Model { .. }))
            .expect("fixture has a model row");
        let action = selecting.handle_key(
            KeyEvent::from(KeyCode::Char(' ')),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );
        assert!(matches!(
            action,
            PanelAction::SwapModel(model) if model.to_string() == "anthropic:claude-test"
        ));

        let mut editing = panel();
        editing.idx = editing
            .rows(&cfg)
            .iter()
            .position(|row| matches!(row, Row::Model { .. }))
            .expect("fixture has a model row");
        let action = editing.handle_key(
            KeyEvent::from(KeyCode::Enter),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );
        assert!(matches!(action, PanelAction::None));
        assert!(editing.settings.is_some());
    }

    /// Saving a key restarts that provider's model fetch, which is a spawned
    /// task; the fixture points it at a closed local port so the test stays
    /// offline and the fetch fails at once.
    #[tokio::test]
    async fn api_key_is_typed_on_its_own_row_and_saved_with_enter() {
        let mut offline = Config::default();
        offline
            .providers
            .entry(Provider::Anthropic)
            .or_default()
            .base_url = Some("http://127.0.0.1:9".to_string());
        let mut cfg = Arc::new(offline);
        let mut global = cfg.clone();
        let writer = ConfigWriter::test_sink();
        let mut panel = panel();
        panel.idx = field_row(&panel, &cfg, ProviderField::ApiKey);

        assert!(matches!(
            press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer),
            PanelAction::None
        ));
        assert!(
            panel.is_editing(),
            "enter on the key row starts an in-place edit"
        );
        for ch in "sk-1".chars() {
            press(
                &mut panel,
                KeyCode::Char(ch),
                &mut cfg,
                &mut global,
                &writer,
            );
        }
        // Masked while typing: the row never shows the key itself.
        assert_eq!(
            panel.edit.as_ref().map(FieldEdit::display).as_deref(),
            Some("****")
        );

        let action = press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer);

        assert!(matches!(action, PanelAction::ReloadConfig));
        assert!(!panel.is_editing());
        assert!(cfg.api_key(Provider::Anthropic).is_some());
        assert!(global.api_key(Provider::Anthropic).is_some());
        assert!(matches!(
            panel.rows(&cfg).get(1),
            Some(Row::Field { field: ProviderField::ApiKey, value, .. }) if *value == Unset::Secret.render()
        ));
    }

    #[test]
    fn esc_cancels_a_field_edit_without_saving_and_keeps_the_panel_open() {
        let mut cfg = Arc::new(Config::default());
        let mut global = cfg.clone();
        let writer = ConfigWriter::test_sink();
        let mut panel = panel();
        panel.idx = field_row(&panel, &cfg, ProviderField::BaseUrl);

        press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer);
        press(
            &mut panel,
            KeyCode::Char('x'),
            &mut cfg,
            &mut global,
            &writer,
        );
        let action = press(&mut panel, KeyCode::Esc, &mut cfg, &mut global, &writer);

        assert!(matches!(action, PanelAction::None));
        assert!(!panel.is_editing());
        assert!(cfg.provider_base_url(Provider::Anthropic).is_none());
    }

    #[test]
    fn base_url_edit_persists_and_an_empty_value_clears_the_override() {
        let mut cfg = Arc::new(Config::default());
        let mut global = cfg.clone();
        let writer = ConfigWriter::test_sink();
        let mut panel = panel();
        panel.idx = field_row(&panel, &cfg, ProviderField::BaseUrl);

        press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer);
        panel.paste("http://localhost:8000\n");
        assert!(matches!(
            press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer),
            PanelAction::ReloadConfig
        ));
        assert_eq!(
            cfg.provider_base_url(Provider::Anthropic).as_deref(),
            Some("http://localhost:8000")
        );

        press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer);
        for _ in 0.."http://localhost:8000".len() {
            press(
                &mut panel,
                KeyCode::Backspace,
                &mut cfg,
                &mut global,
                &writer,
            );
        }
        assert!(matches!(
            press(&mut panel, KeyCode::Enter, &mut cfg, &mut global, &writer),
            PanelAction::ReloadConfig
        ));
        assert!(cfg.provider_base_url(Provider::Anthropic).is_none());
    }

    #[test]
    fn paste_is_ignored_when_no_field_is_being_edited() {
        let mut panel = panel();
        panel.paste("sk-secret");
        assert!(panel.edit.is_none());
    }

    /// The panel is interactive, so a stalled endpoint must become a visible
    /// error rather than an indefinite "loading models…". Before the deadline
    /// existed there was none at all — and for a localhost `base_url`
    /// `list_models` also probes several native metadata paths in series through
    /// the retry wrapper, so the row could sit loading for minutes.
    #[tokio::test]
    async fn a_stalled_endpoint_becomes_a_timeout_error_not_a_permanent_loading_row() {
        // A listener that accepts and never replies. Inlined rather than shared:
        // the providers crate's equivalent helper is `#[cfg(test)]`, so it does
        // not cross the crate boundary.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind stalling listener");
        let addr = listener.local_addr().expect("listener addr");
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });

        let mut cfg = Config::default();
        {
            let entry = cfg.providers.entry(Provider::OpenAi).or_default();
            entry.api_key = Some("k".into());
            entry.base_url = Some(format!("http://{addr}"));
        }

        let state = Arc::new(Mutex::new(ModelListState::Loading));
        let handle = spawn_models_fetch_within(
            state.clone(),
            Provider::OpenAi,
            &cfg,
            std::time::Duration::from_millis(120),
        )
        .expect("an api key is configured, so the fetch starts");
        handle.await.expect("fetch task completes");

        let guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        match &*guard {
            ModelListState::Error(message) => {
                assert!(message.contains("timed out"), "{message}");
                assert!(
                    message.contains("reachable"),
                    "the message must name the unreachable endpoint: {message}"
                );
            }
            other => panic!("expected a timeout error, got {other:?}"),
        }
    }
}
