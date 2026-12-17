//! The sidebar's search (`app.md` §7, §13): titles match at once, transcripts
//! through the memory capability's search once the typing pauses, both limited
//! to sessions of the open workspaces; a match opens its session at the turn
//! that holds the words. An archived session is found like any other and its
//! result says so; opening it restores it (the agent's `LoadSession`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::{SessionMeta, SEARCH_SCOPE};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, Context, Entity, Task, Window};

use super::{Env, Shell};
use crate::directory::{self, WorkspaceGroup};

/// How long the search waits after a keystroke before it reads transcripts.
const SEARCH_PAUSE: Duration = Duration::from_millis(150);
/// The most results the search lists.
const RESULTS: usize = 20;

/// A match of the search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct Hit {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    /// The folder, resolved when the hit was read (off the window's thread):
    /// what the groups are compared by.
    pub key: PathBuf,
    /// The words around the match in the transcript; none for a title.
    pub quote: Option<String>,
    /// The match in [`Self::quote`], in bytes: the capability's own, marked in
    /// the sidebar. Empty for a title.
    pub matched: std::ops::Range<usize>,
    pub when: String,
    /// The session is archived: the result says so, and opening it restores it.
    pub archived: bool,
}

/// The sidebar's search.
pub(in crate::views) struct Search {
    input: Entity<InputState>,
    /// The filter as typed.
    query: String,
    /// The newest sessions of every workspace with their folders resolved,
    /// for matching titles.
    all: Vec<(SessionMeta, PathBuf)>,
    /// Transcript matches for [`Self::query`].
    found: Vec<Hit>,
    waiting: Option<Task<()>>,
}

impl Search {
    /// An empty search over the field `input`.
    pub(super) fn new(input: Entity<InputState>) -> Self {
        Self {
            input,
            query: String::new(),
            all: Vec::new(),
            found: Vec::new(),
            waiting: None,
        }
    }

    /// The search's field.
    pub(in crate::views) fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// The filter as typed.
    pub(in crate::views) fn query(&self) -> &str {
        &self.query
    }

    /// The field takes the keyboard.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Read the newest sessions of every workspace again, to match titles.
    pub(super) fn refresh_all(&self, env: Option<&Env>, cx: &mut Context<Shell>) {
        let Some(env) = env.cloned() else {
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

    /// The search is for `query` now, and what was found for the one before
    /// is gone. Whether it holds words: then the titles match at once and the
    /// transcripts once the typing pauses ([`Self::search_transcripts`]).
    pub(super) fn set_query(&mut self, query: &str) -> bool {
        self.waiting = None;
        self.found.clear();
        self.query = query.to_string();
        !query.trim().is_empty()
    }

    /// Read the transcripts that hold `query` once the typing pauses; the
    /// hits land when the search is still for it, dated by the window's
    /// clock.
    pub(super) fn search_transcripts(
        &mut self,
        query: String,
        env: Option<&Env>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some(env) = env.cloned() else {
            return;
        };
        self.waiting = Some(cx.spawn_in(window, async move |this, cx| {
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

    /// What the search lists: sessions of the open workspaces, `groups`,
    /// whose title holds the filter, then those whose transcript does, dated
    /// from `now`.
    pub(super) fn results(
        &self,
        groups: &[WorkspaceGroup],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<Hit> {
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let in_open_workspace = |key: &Path| directory::position_of(groups, key).is_some();
        let mut hits: Vec<Hit> = self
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
        for hit in &self.found {
            if !hits.iter().any(|seen| seen.id == hit.id) && in_open_workspace(&hit.key) {
                hits.push(hit.clone());
            }
        }
        hits.truncate(RESULTS);
        hits
    }

    /// Empty the filter, and what was found for it.
    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        self.input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        self.query.clear();
        self.found.clear();
        self.waiting = None;
    }
}

impl Shell {
    /// The sidebar's search.
    pub(in crate::views) fn search(&self) -> &Search {
        &self.search
    }

    /// `⇧⌘F`: the sidebar's search takes the keyboard.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dock.show();
        self.search.refresh_all(self.env.as_ref(), cx);
        self.search.focus(window, cx);
        cx.notify();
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
                let query = self.search.input().read(cx).value().to_string();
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
    /// the typing pauses, and the selection goes.
    pub fn set_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.set_query(&query) {
            self.clear_selection(cx);
            self.search.refresh_all(self.env.as_ref(), cx);
            self.search
                .search_transcripts(query, self.env.as_ref(), window, cx);
        }
        cx.notify();
    }

    /// What the search lists ([`Search::results`]).
    pub(in crate::views) fn results(&self, _cx: &App) -> Vec<Hit> {
        self.search
            .results(&self.lists.groups, self.clock.now_utc())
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
            .map(|_| self.search.query().trim().to_string())
            .filter(|query| !query.is_empty());
        self.clear_search(window, cx);
        self.open_session(&hit.id.clone(), find, window, cx);
    }

    /// Leave the search: the filter is emptied and the keyboard goes back to
    /// the session.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.clear(window, cx);
        self.keyboard.give_back();
        cx.notify();
    }
}

/// A session's name for a list: its title, else `New session`.
fn title_of(meta: &SessionMeta) -> String {
    meta.title
        .clone()
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| "New session".to_string())
}
