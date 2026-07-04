//! `ModelPanel`: the unified `/model` surface — provider, model, and settings
//! in one place.
//!
//! It lists the two supported providers (anthropic, openai), each with its
//! live model list beneath it, and marks the globally-active model with a
//! bullet. The two verbs are:
//!   - **space** on a model row → activate it (persist + hot-swap; the panel
//!     stays open and the bullet moves). Space on a provider row is a no-op.
//!   - **enter** → drill in: a model row opens its sampling settings, a
//!     provider row opens its api-key / base-URL editor. The drill-in is owned
//!     by this panel (a [`Drill`]); **esc** backs out of a drill to the list,
//!     or closes the list.
//!
//! Model lists are pulled live (no cache) per provider at open time; a provider
//! with no API key shows an inline note (enter on it to add a key). There is no
//! search box and no `/model <name>` fast path — the two short fixed lists
//! don't need filtering.

use std::sync::{Arc, Mutex, PoisonError};

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use config::{Config, Provider};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation_skip, prefix_span, render_hints, render_table_list, split_panel,
    ModelSettingsPanel, PanelAction, ProviderEditPanel, DIM_COLOR, PRIMARY, SECONDARY,
};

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
    name: &'static str,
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

/// A drilled-in editor owned by the panel. Reached by enter on a list row;
/// esc clears it (back to the list).
#[derive(Debug)]
enum Drill {
    Settings(ModelSettingsPanel),
    Provider(ProviderEditPanel),
}

/// A rendered list row. Provider headers and models are selectable; status
/// notes (loading / error) are not.
enum Row {
    Provider {
        name: &'static str,
        configured: bool,
    },
    Model {
        id: String,
        bare: String,
        active: bool,
    },
    Note(String),
}

#[derive(Debug)]
pub(crate) struct ModelPanel {
    providers: Vec<ProviderEntry>,
    idx: usize,
    /// `Some` while drilled into a model's settings or a provider's editor.
    drill: Option<Drill>,
}

impl ModelPanel {
    pub(crate) fn new(cfg: &Config) -> Self {
        let providers = Provider::ALL
            .into_iter()
            .map(Provider::as_str)
            .map(|name| {
                let state = Arc::new(Mutex::new(ModelListState::Loading));
                let fetch = spawn_models_fetch(state.clone(), name, cfg);
                ProviderEntry { name, state, fetch }
            })
            .collect();
        Self {
            providers,
            idx: 0,
            drill: None,
        }
    }

    /// Whether esc should be handled by us rather than closing the overlay.
    /// True whenever a drill is open (so esc cancels a field edit or backs out
    /// of the drill); false on the bare list, where esc closes the panel.
    pub(crate) fn is_editing(&self) -> bool {
        self.drill.is_some()
    }

    /// Forward a clipboard paste to the open drill's edit field (no-op when no
    /// drill is open or the drill isn't mid text-edit).
    pub(crate) fn paste(&mut self, s: &str) {
        match &mut self.drill {
            Some(Drill::Settings(p)) => p.paste(s),
            Some(Drill::Provider(p)) => p.paste(s),
            None => {}
        }
    }

    /// Build the current selectable/rendered row list. Locks each provider's
    /// fetch state briefly and clones into owned rows.
    fn rows(&self, cfg: &Config) -> Vec<Row> {
        let mut out = Vec::new();
        for p in &self.providers {
            out.push(Row::Provider {
                name: p.name,
                configured: cfg.api_key(p.name).is_some(),
            });
            let guard = p.state.lock().unwrap_or_else(PoisonError::into_inner);
            match &*guard {
                ModelListState::Loading => out.push(Row::Note("loading models…".to_string())),
                ModelListState::Error(msg) => out.push(Row::Note(msg.clone())),
                ModelListState::Loaded(models) if models.is_empty() => {
                    out.push(Row::Note("(no models)".to_string()));
                }
                ModelListState::Loaded(models) => {
                    for bare in models {
                        out.push(Row::Model {
                            id: format!("{}:{bare}", p.name),
                            bare: bare.clone(),
                            active: cfg.is_active_model(p.name, bare),
                        });
                    }
                }
            }
        }
        out
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        if let Some(drill) = &self.drill {
            match drill {
                Drill::Settings(p) => p.render(frame, area, cfg),
                Drill::Provider(p) => p.render(frame, area, cfg),
            }
            return;
        }

        let (body, hints) = split_panel(area);
        let rows = self.rows(cfg);
        let n = rows.len();
        let sel = self.idx.min(n.saturating_sub(1));
        render_table_list(frame, body, n, sel, |i, is_sel| match &rows[i] {
            Row::Provider { name, configured } => {
                let mut spans = vec![
                    prefix_span(is_sel),
                    Span::styled(
                        provider_display_name(name).to_string(),
                        Style::default()
                            .fg(if is_sel { PRIMARY } else { SECONDARY })
                            .add_modifier(Modifier::BOLD),
                    ),
                ];
                if !*configured {
                    spans.push(Span::styled(
                        "  — no api key".to_string(),
                        Style::default().fg(DIM_COLOR),
                    ));
                }
                Line::from(spans)
            }
            Row::Model { bare, active, .. } => Line::from(vec![
                prefix_span(is_sel),
                Span::styled("  ".to_string(), Style::default().fg(DIM_COLOR)),
                Span::styled(
                    if *active { "● " } else { "  " }.to_string(),
                    Style::default().fg(PRIMARY),
                ),
                Span::styled(
                    bare.clone(),
                    Style::default().fg(if is_sel { PRIMARY } else { SECONDARY }),
                ),
            ]),
            Row::Note(text) => Line::from(vec![Span::styled(
                format!("    {text}"),
                Style::default().fg(DIM_COLOR),
            )]),
        });

        render_hints(
            frame,
            hints,
            &[
                ("↑↓", "navigate"),
                ("↵/space", "select"),
                ("→", "settings"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        // ── drilled in: delegate, but own the back gesture ──────────────────
        if let Some(drill) = &mut self.drill {
            // Capture up front so we don't hold the `drill` borrow across the
            // delegated call or the post-action provider re-fetch. `provider`
            // is the edited provider's name when this is a provider drill.
            let (editing, provider): (bool, Option<String>) = match drill {
                Drill::Settings(p) => (p.is_editing(), None),
                Drill::Provider(p) => (p.is_editing(), Some(p.provider_name().to_string())),
            };
            // Esc or ← while not editing a field → back to the list (← pairs
            // with the → that drilled in; both are inert mid-edit so a cursor
            // habit can't accidentally close the editor).
            if (key.code == KeyCode::Esc || key.code == KeyCode::Left) && !editing {
                self.drill = None;
                return PanelAction::None;
            }
            let action = match drill {
                Drill::Settings(p) => p.handle_key(key, cfg, global_cfg, writer),
                Drill::Provider(p) => p.handle_key(key, cfg, global_cfg, writer),
            };
            // Saving provider settings (a new/changed key or base URL) can
            // change which models are listable — re-fetch that provider so the
            // list is fresh when we back out.
            if matches!(action, PanelAction::ReloadConfig) {
                if let Some(name) = provider {
                    if let Some(entry) = self.providers.iter_mut().find(|e| e.name == name.as_str())
                    {
                        if let Some(old) = entry.fetch.take() {
                            old.abort();
                        }
                        *entry.state.lock().unwrap_or_else(PoisonError::into_inner) =
                            ModelListState::Loading;
                        entry.fetch = spawn_models_fetch(entry.state.clone(), entry.name, cfg);
                    }
                }
            }
            return match action {
                // The drill's Save-changes row closes it → back to the list.
                // Per-field saves return ReloadConfig, which propagates so the
                // engine rebuilds while the drill stays open.
                PanelAction::Close | PanelAction::CloseWithMessage(_) => {
                    self.drill = None;
                    PanelAction::None
                }
                other => other,
            };
        }

        // ── the list ────────────────────────────────────────────────────────
        let rows = self.rows(cfg);
        let n = rows.len();
        if handle_arrow_navigation_skip(key, &mut self.idx, n, |i| !matches!(rows[i], Row::Note(_)))
        {
            return PanelAction::None;
        }
        let sel = self.idx.min(n.saturating_sub(1));
        match key.code {
            // Enter/space SELECT: activate the model in place. On a provider
            // header Enter falls through to the drill (there is nothing to
            // "select" on a header, and adding an api key is its one action —
            // this also keeps the historical "press enter to add one" gesture
            // working); space stays select-only.
            KeyCode::Char(' ') => {
                if let Some(Row::Model { id, .. }) = rows.get(sel) {
                    return PanelAction::SwapModel(id.clone());
                }
                PanelAction::None
            }
            KeyCode::Enter => {
                match rows.get(sel) {
                    Some(Row::Model { id, .. }) => {
                        return PanelAction::SwapModel(id.clone());
                    }
                    Some(Row::Provider { name, .. }) => {
                        self.drill = Some(Drill::Provider(ProviderEditPanel::new(
                            (*name).to_string(),
                            cfg,
                        )));
                    }
                    _ => {}
                }
                PanelAction::None
            }
            // → drills in to EDIT: model → per-model settings, provider →
            // api key / base url. ← (or esc) backs out of the drill.
            KeyCode::Right => {
                match rows.get(sel) {
                    Some(Row::Provider { name, .. }) => {
                        self.drill = Some(Drill::Provider(ProviderEditPanel::new(
                            (*name).to_string(),
                            cfg,
                        )));
                    }
                    Some(Row::Model { id, .. }) => {
                        self.drill =
                            Some(Drill::Settings(ModelSettingsPanel::new(id.clone(), cfg)));
                    }
                    _ => {}
                }
                PanelAction::None
            }
            _ => PanelAction::None,
        }
    }
}

// ── fetch helpers ───────────────────────────────────────────────────────────

fn resolved_base_url(provider: Provider, cfg: &Config, name: &str) -> String {
    if let Some(url) = cfg.provider_base_url(name) {
        if matches!(provider, Provider::OpenAi) {
            providers::resolver::normalize_openai_base_url(url)
        } else {
            url
        }
    } else {
        match provider {
            Provider::OpenAi => "https://api.openai.com/v1".to_string(),
            Provider::Anthropic => "https://api.anthropic.com".to_string(),
        }
    }
}

fn provider_display_name(name: &str) -> &str {
    match name {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        other => other,
    }
}

/// Spawn the live model-list fetch for one provider, writing bare model names
/// into `state`. Returns `None` (and sets an Error note) when the provider has
/// no API key, so the fetch never starts.
fn spawn_models_fetch(
    state: Arc<Mutex<ModelListState>>,
    name: &'static str,
    cfg: &Config,
) -> Option<tokio::task::JoinHandle<()>> {
    let Some(api_key) = cfg.api_key(name) else {
        *state.lock().unwrap_or_else(PoisonError::into_inner) =
            ModelListState::Error("no api key — press → to add one".to_string());
        return None;
    };
    let provider = match Provider::from_id(name) {
        Ok(provider) => provider,
        Err(error) => {
            *state.lock().unwrap_or_else(PoisonError::into_inner) =
                ModelListState::Error(error.to_string());
            return None;
        }
    };
    let base_url = resolved_base_url(provider, cfg, name);
    Some(tokio::spawn(async move {
        let result = match provider {
            Provider::OpenAi => {
                providers::OpenAIProvider::with_base_url(&base_url, api_key)
                    .list_models()
                    .await
            }
            Provider::Anthropic => {
                providers::AnthropicProvider::with_base_url(&base_url, api_key)
                    .list_models()
                    .await
            }
        };
        let next = match result {
            Ok(ids) => ModelListState::Loaded(ids),
            Err(e) => ModelListState::Error(format!("failed to list models: {e}")),
        };
        if let Ok(mut g) = state.lock() {
            *g = next;
        }
    }))
}
