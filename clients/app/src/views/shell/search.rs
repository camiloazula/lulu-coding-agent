//! The sidebar's search (`app.md` §7, §13): titles match at once, transcripts
//! through the memory capability's search once the typing pauses, both limited
//! to sessions of the open workspaces; a match opens its session at the turn
//! that holds the words. An archived session is found like any other and its
//! result says so; opening it restores it (the agent's `LoadSession`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent::capabilities_core::SEARCH_SCOPE;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, Context, Entity, Window};

use super::{title_of, Hit, Shell, RESULTS, SEARCH_PAUSE};
use crate::directory;
use crate::keymap::Act;

impl Shell {
    /// `⇧⌘F`: the sidebar's search takes the keyboard.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The rail has no field, shown or hidden: the palette's Sessions group
        // searches.
        if self.compact() {
            self.run(Act::Palette, window, cx);
            return;
        }
        self.sidebar_hidden = false;
        self.refresh_all(cx);
        self.search
            .input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Read the newest sessions of every workspace again, to match titles.
    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let listed = env.bridge.run(async move {
            let mut all = Vec::new();
            for meta in memory.list_sessions(SEARCH_SCOPE).await {
                // The folder is resolved here, off the window's thread.
                let key = directory::resolve(Path::new(&meta.cwd));
                all.push((meta, key));
            }
            all
        });
        cx.spawn(async move |this, cx| {
            if let Ok(all) = listed.await {
                let _ = this.update(cx, |shell, cx| {
                    shell.search.all = all;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn on_search_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let query = self.search.input.read(cx).value().to_string();
                self.set_query(query, window, cx);
            }
            InputEvent::PressEnter { .. } => {
                if let Some(hit) = self.results(cx).first().cloned() {
                    self.open_hit(&hit, window, cx);
                }
            }
            _ => {}
        }
    }

    /// The search is for `query` now: titles match at once, transcripts once
    /// the typing pauses.
    pub fn set_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search.waiting = None;
        self.search.found.clear();
        self.search.query.clone_from(&query);
        if !query.trim().is_empty() {
            self.clear_selection(cx);
            self.refresh_all(cx);
            self.search_transcripts(query, window, cx);
        }
        cx.notify();
    }

    fn search_transcripts(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        self.search.waiting = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_PAUSE).await;
            let memory = Arc::clone(&env.memory);
            let wanted = query.clone();
            // Every match is asked for, and the open workspaces' are kept after:
            // the best twenty of all of them may be in folders that are closed.
            let found = env
                .bridge
                .run(async move {
                    let hits = memory.search_transcripts(&wanted, SEARCH_SCOPE).await;
                    hits.into_iter()
                        .map(|hit| {
                            let key = directory::resolve(Path::new(&hit.meta.cwd));
                            (hit, key)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let Ok(hits) = found else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                if shell.search.query != query {
                    return;
                }
                let now = shell.clock.now_utc();
                shell.search.found = hits
                    .into_iter()
                    .map(|(hit, key)| Hit {
                        when: agent::present::since(&hit.meta.timestamp, now).unwrap_or_default(),
                        title: title_of(&hit.meta),
                        cwd: PathBuf::from(&hit.meta.cwd),
                        key,
                        id: hit.meta.id,
                        quote: Some(hit.quote),
                        matched: hit.matched,
                        archived: hit.meta.archived,
                    })
                    .collect();
                cx.notify();
            });
        }));
    }

    /// What the search lists: sessions of the open workspaces whose title
    /// holds the filter, then those whose transcript does.
    pub(in crate::views) fn results(&self, _cx: &App) -> Vec<Hit> {
        let query = self.search.query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let now = self.clock.now_utc();
        let in_open_workspace = |key: &Path| directory::position_of(&self.groups, key).is_some();
        let mut hits: Vec<Hit> = self
            .search
            .all
            .iter()
            .filter(|(meta, _)| title_of(meta).to_lowercase().contains(&query))
            .filter(|(_, key)| in_open_workspace(key))
            .map(|(meta, key)| Hit {
                id: meta.id.clone(),
                title: title_of(meta),
                cwd: PathBuf::from(&meta.cwd),
                key: key.clone(),
                quote: None,
                matched: 0..0,
                when: agent::present::since(&meta.timestamp, now).unwrap_or_default(),
                archived: meta.archived,
            })
            .collect();
        for hit in &self.search.found {
            if !hits.iter().any(|seen| seen.id == hit.id) && in_open_workspace(&hit.key) {
                hits.push(hit.clone());
            }
        }
        hits.truncate(RESULTS);
        hits
    }

    /// Open a match: its session, at the turn that holds the words.
    pub(in crate::views) fn open_hit(
        &mut self,
        hit: &Hit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let find = hit
            .quote
            .as_ref()
            .map(|_| self.search.query.trim().to_string())
            .filter(|query| !query.is_empty());
        self.clear_search(window, cx);
        self.open_session(&hit.id.clone(), find, window, cx);
    }

    /// Leave the search: the filter is emptied and the keyboard goes back to
    /// the session.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        self.search.query.clear();
        self.search.found.clear();
        self.search.waiting = None;
        self.refocus = true;
        cx.notify();
    }
}
