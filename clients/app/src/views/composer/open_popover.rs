//! A tray fact's popover while it is open: which fact it is
//! for, its sheet and the Model popover's live lists; opening one, the keys
//! and presses it answers, and what an answer does. `/status` is a popover
//! too: the agent's report (`agent::status_report`) fills it.

use agent::capabilities_core::RecoverPoisonedLock;
use agent::config::Profile;
use agent::model_ops::ModelList;
use agent::present::ActionWords;
use agent::{AgentOp, StatusReport};
use capability_permission::Mode;
use gpui_kit::{App, Context, FocusHandle, ScrollHandle, Window};

use super::add_menu::{self, Submenu};
use super::{popover, POLL};
use crate::keymap::KeyName;
use crate::popover_rows::{Answer, PopoverSheet};
use crate::tray_popovers;
use crate::views::{settings, SessionView};

/// The facts of the tray that open a popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayFact {
    Mode,
    /// The provider whose models the model menu lists.
    Provider,
    Model,
    Effort,
    Profile,
    /// `/status`: the report, read only.
    Status,
    /// `/clear` while a turn runs: asks first.
    Clear,
    /// The composer's `+`: files or photos, a folder, the slash commands
    /// and the plugins (§9.1).
    Add,
    /// The welcome's workspace button: the workspaces open in the sidebar
    /// and Open project… (`views::empty::setup`).
    Workspace,
}

/// A popover that is open.
pub(in crate::views) struct OpenPopover {
    pub(in crate::views) which: TrayFact,
    pub(in crate::views) sheet: PopoverSheet,
    /// The model lists the Model popover reads, fetched live; dropping them
    /// ends the fetches.
    lists: Vec<ModelList>,
    /// The provider the Model popover lists the models of.
    browsing: Option<agent::ProviderName>,
    pub(in crate::views) focus: FocusHandle,
    pub(in crate::views) scroll: ScrollHandle,
    /// The Add menu's Plugins submenu, while it is open.
    pub(in crate::views) sub: Option<add_menu::Sub>,
}

impl SessionView {
    /// `⇧⇥`: the next permission mode, shown in the tray at once.
    pub fn cycle_mode(&mut self, cx: &mut Context<Self>) {
        let next = self.facts.mode().next();
        self.set_mode(next, cx);
    }

    // -- popovers -------------------------------------------------------

    /// Open `which`'s popover over the session; it has the keyboard.
    pub fn open_popover(&mut self, which: TrayFact, window: &mut Window, cx: &mut Context<Self>) {
        let browsing = self.facts.provider().cloned();
        self.open_popover_on(which, browsing, Vec::new(), window, cx);
    }

    /// Open the Model popover on `provider`'s models, as choosing it on the
    /// provider menu does.
    pub fn open_models_of(
        &mut self,
        provider: agent::ProviderName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_popover_on(TrayFact::Model, Some(provider), Vec::new(), window, cx);
    }

    /// Open `which`'s popover, the Model popover on `browsing_provider`'s models;
    /// `lists` are fetches already under way (the provider menu's), else the
    /// provider and model popovers start their own.
    fn open_popover_on(
        &mut self,
        which: TrayFact,
        browsing_provider: Option<agent::ProviderName>,
        lists: Vec<ModelList>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_meter_card(cx);
        self.close_lightbox_keeping_focus(cx);
        self.drop_files(cx);
        let sheet = match which {
            TrayFact::Mode => tray_popovers::mode(self.facts.mode()),
            TrayFact::Profile => tray_popovers::profile(self.facts.profile()),
            TrayFact::Effort => tray_popovers::effort(&self.facts),
            TrayFact::Provider => {
                tray_popovers::provider(self.facts.config(), self.facts.provider(), |provider| {
                    self.facts.provider_problem(provider)
                })
            }
            TrayFact::Model => tray_popovers::model(
                self.facts.config(),
                self.facts.model_ref(),
                browsing_provider.as_ref(),
                &[],
                browsing_provider
                    .as_ref()
                    .and_then(|provider| self.facts.provider_problem(provider))
                    .as_ref(),
            ),
            TrayFact::Status => tray_popovers::status_loading(),
            TrayFact::Clear => tray_popovers::clear_ask(),
            TrayFact::Add => tray_popovers::add(),
            TrayFact::Workspace => tray_popovers::workspaces(
                &self.welcome.setup().menu_rows(),
                self.welcome.setup().at,
            ),
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.composer.open = Some(OpenPopover {
            which,
            sheet,
            lists: Vec::new(),
            browsing: browsing_provider,
            focus,
            scroll: ScrollHandle::new(),
            sub: None,
        });
        if matches!(which, TrayFact::Model | TrayFact::Provider) {
            if lists.is_empty() {
                self.start_model_lists(cx);
            } else {
                self.show_model_lists(lists, cx);
            }
        }
        cx.notify();
    }

    /// Close the popover and give the keyboard back to the text.
    pub(in crate::views) fn close_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.open.take().is_some() {
            self.composer
                .editor
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }
    }

    /// Close the popover when the text already has the keyboard.
    pub(in crate::views) fn close_popover_keeping_focus(&mut self, cx: &mut Context<Self>) {
        self.close_meter_card(cx);
        self.close_lightbox_keeping_focus(cx);
        if self.drop_files(cx) {
            cx.notify();
        }
        if self.composer.open.take().is_some() {
            cx.notify();
        }
    }

    /// The Model popover's lists: one live fetch per provider, started on the
    /// agent's runtime, read again while any is still loading.
    fn start_model_lists(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let config = self.facts.config().clone();
        let started = link.bridge.run(async move {
            config
                .provider_names()
                .into_iter()
                .map(|provider| ModelList::start(provider, &config, ActionWords::App))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let Ok(lists) = started.await else {
                return;
            };
            let _ = this.update(cx, |session_view, cx| {
                session_view.show_model_lists(lists, cx);
            });
        })
        .detach();
    }

    /// The provider and model popovers read `lists` (fetches in flight or
    /// done), and again while any is loading. A window with no agent hands
    /// them lists it made.
    pub fn show_model_lists(&mut self, lists: Vec<ModelList>, cx: &mut Context<Self>) {
        let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| matches!(open.which, TrayFact::Model | TrayFact::Provider))
        else {
            return;
        };
        open.lists = lists;
        if !self.refresh_model_rows(cx) {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            match this.update(cx, SessionView::refresh_model_rows) {
                Ok(true) => {}
                _ => break,
            }
        })
        .detach();
    }

    /// Note what each list answered as its provider's health (the tray marks
    /// a provider whose list failed), and rebuild the open popover's rows
    /// from the lists; whether any is still loading (the caller reads again).
    fn refresh_model_rows(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| matches!(open.which, TrayFact::Model | TrayFact::Provider))
        else {
            return false;
        };
        let mut loading = false;
        for list in &open.lists {
            let state = list.state.lock().recover_poisoned();
            match &*state {
                agent::model_ops::ModelListState::Loading => loading = true,
                answered => self
                    .facts
                    .heard_from(list.provider.clone(), answered.problem().cloned()),
            }
        }
        let facts = &self.facts;
        let sheet = if open.which == TrayFact::Provider {
            tray_popovers::provider(facts.config(), facts.provider(), |provider| {
                facts.provider_problem(provider)
            })
        } else {
            let problem = open
                .browsing
                .as_ref()
                .and_then(|provider| facts.provider_problem(provider));
            tray_popovers::model(
                facts.config(),
                facts.model_ref(),
                open.browsing.as_ref(),
                &open.lists,
                problem.as_ref(),
            )
        };
        open.sheet.set_rows(sheet.rows().to_vec());
        cx.notify();
        loading
    }

    /// Ask the server of the provider in use for its models once, so the
    /// tray can mark a provider that does not answer before any popover is
    /// opened. Only a provider with an address of its own is asked unbidden
    /// (a local server, most often): the official clouds are checked by
    /// their config alone until a popover lists them. A window with no agent
    /// asks nothing.
    pub(in crate::views) fn check_provider(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let Some(provider) = self.facts.provider().cloned() else {
            return;
        };
        if self.facts.config().provider_base_url(&provider).is_none() {
            return;
        }
        let config = self.facts.config().clone();
        let started = link
            .bridge
            .run(async move { ModelList::start(provider, &config, ActionWords::App) });
        cx.spawn(async move |this, cx| {
            let Ok(list) = started.await else {
                return;
            };
            loop {
                let answered = {
                    let state = list.state.lock().recover_poisoned();
                    match &*state {
                        agent::model_ops::ModelListState::Loading => None,
                        answered => Some(answered.problem().cloned()),
                    }
                };
                if let Some(problem) = answered {
                    let provider = list.provider.clone();
                    let _ = this.update(cx, |session_view, cx| {
                        session_view.facts.heard_from(provider, problem);
                        cx.notify();
                    });
                    return;
                }
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |_, _| ()).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// A key while a popover has the keyboard.
    pub(in crate::views) fn popover_key(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        // `→` on a row of the Add menu that has a submenu opens it, as
        // `enter` does.
        let submenu = open
            .sheet
            .shown_focus()
            .and_then(|row| Submenu::of_row(&row.id))
            .filter(|_| open.which == TrayFact::Add && KeyName::Right.is(&event.keystroke));
        if let Some(kind) = submenu {
            cx.stop_propagation();
            self.open_submenu(kind, true, window, cx);
            return;
        }
        let answer = popover::answer_of(&mut open.sheet, event);
        // A submenu the pointer opened goes once the keys leave its row.
        let kept = open.sub.as_ref().is_some_and(|sub| {
            open.sheet
                .shown_focus()
                .is_some_and(|row| row.id == sub.kind.row())
        });
        if !kept {
            open.sub = None;
        }
        cx.stop_propagation();
        cx.notify();
        self.answer_popover(answer, window, cx);
    }

    /// A press on a row of the popover: choose it, or follow it.
    pub(in crate::views) fn click_popover_row(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        open.sheet.focus_on(id);
        let answer = open.sheet.enter();
        self.answer_popover(answer, window, cx);
    }

    /// Carry out what the popover answered.
    pub(in crate::views) fn answer_popover(
        &mut self,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(which) = self.composer.open_kind() else {
            return;
        };
        match answer {
            Answer::None => {}
            Answer::Close => self.close_popover(window, cx),
            // A provider that lists no model links to its form in Settings; the
            // corner link goes to the list.
            Answer::Follow(id) => {
                self.close_popover(window, cx);
                settings::open(
                    settings::Show {
                        section: Some(crate::nav_sections::NavSection::Providers),
                        place: tray_popovers::provider_of(&id).map_or(
                            settings::SettingsTarget::Top,
                            settings::SettingsTarget::Provider,
                        ),
                    },
                    cx,
                );
            }
            // A provider chosen opens the Model popover on its models, with
            // the fetches the provider menu started.
            Answer::Choose { id } if which == TrayFact::Provider => {
                let lists = self
                    .composer
                    .open
                    .take()
                    .map(|open| open.lists)
                    .unwrap_or_default();
                match tray_popovers::provider_of(&id) {
                    Some(provider) => {
                        self.open_popover_on(TrayFact::Model, Some(provider), lists, window, cx);
                    }
                    None => self.composer_takes_keyboard(window, cx),
                }
            }
            // Skills and Plugins open their submenu beside them, with the
            // keyboard; the Add menu stays.
            Answer::Choose { id } if which == TrayFact::Add && Submenu::of_row(&id).is_some() => {
                if let Some(kind) = Submenu::of_row(&id) {
                    self.open_submenu(kind, true, window, cx);
                }
            }
            Answer::Choose { id } if which == TrayFact::Add => {
                self.close_popover(window, cx);
                self.add_chosen(&id, window, cx);
            }
            Answer::Choose { id } if which == TrayFact::Workspace => {
                self.close_popover(window, cx);
                self.workspace_chosen(&id, window, cx);
            }
            Answer::Choose { id } => {
                self.close_popover(window, cx);
                match which {
                    TrayFact::Mode => {
                        if let Some(mode) = Mode::parse(&id) {
                            self.set_mode(mode, cx);
                        }
                    }
                    TrayFact::Profile => {
                        if let Some(profile) = Profile::parse(&id) {
                            self.set_profile(profile, cx);
                        }
                    }
                    TrayFact::Effort => match id.strip_prefix(agent::choices::THINKING_ID) {
                        Some(state) => self.set_thinking(state.to_string(), cx),
                        None => self.set_effort(id, cx),
                    },
                    TrayFact::Model => {
                        if let Some(model) = tray_popovers::model_of(&id) {
                            self.set_model(model, cx);
                        }
                    }
                    TrayFact::Clear => {
                        if id == tray_popovers::CLEAR {
                            self.clear_now(cx);
                        }
                    }
                    // Facts to read; the Add menu is answered above.
                    TrayFact::Status | TrayFact::Provider | TrayFact::Add | TrayFact::Workspace => {
                    }
                }
            }
        }
    }

    /// What the tray says instead of its facts now, if anything: what a
    /// command did (`Copied last response to clipboard (11 chars).`).
    #[must_use]
    pub fn saying(&self, cx: &App) -> Option<String> {
        self.composer.transient(self, cx)
    }

    // -- /status ----------------------------------------------------------

    /// `/status`: the popover opens on a line saying it is reading, and the
    /// agent's report fills it. The report is the SDK's, the one the
    /// terminal's sheet shows: `changed files` among the capabilities'
    /// rows, and the `Limits` group.
    pub(in crate::views) fn open_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_popover(TrayFact::Status, window, cx);
        let Some(link) = self.link.clone() else {
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::StatusSnapshot { session_id, reply })
                .await
                .map_err(|_| agent::status_report::AGENT_STOPPED)?;
            answer
                .await
                .map_err(|_| agent::status_report::AGENT_NOT_ANSWERING)
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked
                .await
                .unwrap_or(Err(agent::status_report::AGENT_STOPPED));
            let _ = this.update(cx, |session_view, cx| match outcome {
                Ok(report) => session_view.show_status_report(&report, cx),
                Err(why) => session_view.fill_status(tray_popovers::status_unavailable(why), cx),
            });
        })
        .detach();
    }

    /// The agent's report arrived: the popover, if it is open, shows it; for
    /// a scripted window too, which has no agent to ask.
    pub fn show_status_report(&mut self, report: &StatusReport, cx: &mut Context<Self>) {
        self.fill_status(tray_popovers::status(report), cx);
    }

    fn fill_status(&mut self, sheet: PopoverSheet, cx: &mut Context<Self>) {
        if let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| open.which == TrayFact::Status)
        {
            open.sheet = sheet;
            cx.notify();
        }
    }

    /// What the composer holds.
    #[must_use]
    pub fn composer_text(&self, cx: &App) -> String {
        self.composer.text(cx)
    }

    /// Put `text` in the composer, as typing it would, without the keys.
    pub fn set_composer_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text(text, window, cx);
    }

    /// The tray popover that is open, for a test.
    #[must_use]
    pub fn open_popover_kind(&self) -> Option<TrayFact> {
        self.composer.open_kind()
    }

    /// The id of the row the open popover has the focus on, for a test.
    #[must_use]
    pub fn open_popover_focus(&self) -> Option<String> {
        let open = self.composer.open.as_ref()?;
        open.sheet.focused().map(|row| row.id.clone())
    }

    /// Close what is open over the conversation, as `esc` would, each in turn:
    /// the palette, the composer's `/` list, the `@` dialog (what its filter
    /// holds goes back to the text), a tray popover, the meter's card, the
    /// lightbox, and the pane's commit dialog or question. The window's sheet
    /// opens over all of them and takes the keyboard, so one left up would be
    /// stranded behind it.
    pub(in crate::views) fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_open() {
            self.close_palette(window, cx);
        }
        self.close_slash(cx);
        self.close_files(cx);
        self.close_popover_keeping_focus(cx);
        self.close_pane_dialog_keeping_focus(cx);
    }
}
