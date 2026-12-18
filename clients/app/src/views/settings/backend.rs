//! What the Settings sheet saves through: the running app it reaches
//! (`Hub`, `Integrations`), the writer and the bridge (`SettingsBackend`),
//! and the sheet's saving, none of which draws: a config change handed to the
//! writer and the agent rebuilt from it, a provider operation's effect, a key
//! job run to its end, and the book of the keys servers are owed.

use std::sync::Arc;

use agent::capabilities_core::{Registry, SecretEnv, ServerSecrets};
use agent::server_keys::{find_row, key_rows, KeyBook, KeyRow};
use agent::{AgentOp, ProviderName};
use gpui_kit::{App, Context, Global, WeakEntity};

use super::kit::Tone;
use super::{jobs, Link, SessionView, SettingsSheet};
use crate::bridge::Bridge;
use crate::settings::{SaveError, Saver};

/// What the integrations pages act on: the registry the capabilities are read
/// from, and the two capabilities the app holds itself.
#[derive(Clone)]
pub struct Integrations {
    pub registry: Arc<Registry>,
    pub mcp: Arc<capability_mcp::McpCapability>,
}

impl Global for Integrations {}

/// What the Settings sheet reaches the running app through: set when a
/// conversation's session is brought to the front, read when Settings opens
/// from anywhere.
#[derive(Clone)]
pub struct Hub {
    pub link: Link,
    pub workspace: Option<WeakEntity<SessionView>>,
}

impl Global for Hub {}

/// A session came to the front: Settings may reach the app through it.
pub(in crate::views) fn register(link: &Link, workspace: WeakEntity<SessionView>, cx: &mut App) {
    cx.set_global(Hub {
        link: link.clone(),
        workspace: Some(workspace),
    });
}

/// No session is left: Settings has no agent to reach and no session to
/// follow until another comes to the front.
pub(in crate::views) fn unregister(cx: &mut App) {
    if cx.has_global::<Hub>() {
        cx.global_mut::<Hub>().workspace = None;
    }
}

/// Everything the sheet saves and reloads through.
#[derive(Clone)]
pub struct SettingsBackend {
    pub saver: Arc<Saver>,
    pub bridge: Bridge,
    /// The agent, to rebuild from the saved config. Absent in a sheet with no
    /// agent behind it (a test's).
    pub op_tx: Option<tokio::sync::mpsc::Sender<AgentOp>>,
    pub integrations: Option<Integrations>,
    /// The session in front, whose tray follows a saved change.
    pub workspace: Option<WeakEntity<SessionView>>,
    /// The Lulu home as the UI names it (`~/.lulu`).
    pub home: String,
}

impl SettingsBackend {
    pub(super) fn of(hub: &Hub, integrations: Option<Integrations>) -> Self {
        Self {
            saver: hub.link.saver.clone(),
            bridge: hub.link.bridge.clone(),
            // With no session left, no agent is behind the link.
            op_tx: hub.workspace.as_ref().map(|_| hub.link.op_tx.clone()),
            integrations,
            workspace: hub.workspace.clone(),
            home: crate::settings::home_label(),
        }
    }

    /// The conversation the agent reloads for.
    fn session_id(&self, cx: &App) -> String {
        self.workspace
            .as_ref()
            .and_then(|workspace| {
                workspace
                    .read_with(cx, |session_view, _| session_view.current.clone())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    }

    /// Hand the session in front the config that was just saved.
    pub(super) fn config_saved(&self, cfg: &agent::Config, cx: &mut App) {
        crate::settings::Editor::remember(cfg, cx);
        if let Some(workspace) = &self.workspace {
            let cfg = cfg.clone();
            let _ = workspace.update(cx, |session_view, cx| {
                session_view.facts.set_config(cfg);
                cx.notify();
            });
        }
    }

    /// The agent answered a reload: when it took the config, the tray follows
    /// it, as the TUI's status line does (the model it runs on, the efforts
    /// moved with a rename or forgotten with a deletion); a reload that failed
    /// moves nothing.
    fn land(&self, reloaded: &jobs::Reloaded, cx: &mut App) {
        let (Some(workspace), Some(Ok(model))) = (&self.workspace, &reloaded.agent) else {
            return;
        };
        let (config, renames, model) = (
            reloaded.config.clone(),
            reloaded.renames.clone(),
            model.clone(),
        );
        let _ = workspace.update(cx, |session_view, cx| {
            session_view.facts.reloaded(config, &renames, model);
            session_view.check_provider(cx);
            cx.notify();
        });
    }
}

/// What a finished save says: why it did not work, else `message`.
fn outcome_words(reloaded: &jobs::Reloaded, message: Option<String>) -> Option<(Tone, String)> {
    if let Err(why) = &reloaded.flushed {
        return Some((
            Tone::Err,
            agent::present::config_not_saved(&why.to_string()),
        ));
    }
    if let Some(Err(why)) = &reloaded.agent {
        return Some((Tone::Err, format!("The agent could not use it: {why}")));
    }
    message.map(|words| (Tone::Muted, words))
}

/// A key job ended (or its task was lost): tell the tray and, if the sheet
/// that started it is still up, the sheet.
fn land_key(
    outcome: Result<jobs::KeyRun, crate::bridge::Failed>,
    backend: &SettingsBackend,
    window: &WeakEntity<SettingsSheet>,
    cx: &mut App,
) {
    let run = match outcome {
        Ok(run) => run,
        Err(failed) => {
            let _ = window.update(cx, |settings, cx| {
                settings.say(Tone::Err, failed.to_string(), cx);
            });
            return;
        }
    };
    for settled in &run.settled {
        let _ = window.update(cx, |settings, cx| settings.key_settled(settled, cx));
    }
    let said = match run.end {
        jobs::KeyEnd::Reloaded { reloaded, message } => {
            backend.land(&reloaded, cx);
            outcome_words(&reloaded, message)
        }
        jobs::KeyEnd::Refused(words) => Some((Tone::Err, words)),
    };
    if let Some((tone, words)) = said {
        let _ = window.update(cx, |settings, cx| settings.say(tone, words, cx));
    }
}

impl SettingsSheet {
    /// Another session came to the front under the sheet: the sheet is for
    /// that one now, and what it read of the one before is read again (the
    /// same one again changes nothing). With `None`, no session is left (the
    /// last project closed): the sheet reaches no agent. What was half done
    /// for the one before goes: a limit being typed, a removal being asked. A
    /// save in flight finishes for the session it started for.
    pub(in crate::views) fn follow(
        &mut self,
        link: Option<&Link>,
        workspace: Option<WeakEntity<SessionView>>,
        cx: &mut Context<Self>,
    ) {
        let same = self.backend.workspace.as_ref().map(|weak| weak.entity_id());
        if same == workspace.as_ref().map(|weak| weak.entity_id()) {
            return;
        }
        let compacting_before = self.compacting_here();
        self.backend.op_tx = workspace.as_ref().and(link).map(|link| link.op_tx.clone());
        self.backend.workspace = workspace;
        self.context.expire();
        self.security.forget();
        self.skills.forget();
        self.plugins.forget();
        // A limit half typed was for the model of the session before: the
        // box shows the config's value again, so leaving it saves nothing
        // for the new front's model.
        self.resync_fields("m.");
        // A removal asked of the session before's lists is not this one's.
        self.skills.withdraw();
        self.plugins.withdraw();
        // A compaction the Context page started is kept waiting on: it goes
        // on under the sheet, in the agent of the session it started for,
        // and only its end lets that session's button go (a second press is
        // not started over it). A status line that still says
        // "Compacting…" says it of the session before: it goes.
        let compacting_said = self
            .status
            .as_ref()
            .is_some_and(|(_, words)| words == agent::present::COMPACTING_NOW);
        if compacting_before && compacting_said {
            self.status = None;
        }
        cx.notify();
    }

    /// A config change was handed to the writer: tell the tray, write the file
    /// off this thread, and rebuild the agent from it, saying `message` when it
    /// has. The work holds no sheet: it ends whether or not this one is up.
    pub(super) fn saved(
        &mut self,
        message: Option<String>,
        renames: Vec<(ProviderName, ProviderName)>,
        cx: &mut Context<Self>,
    ) {
        let config = self.backend.saver.config();
        self.security.forget();
        self.backend.config_saved(&config, cx);
        let work = self.backend.bridge.run(jobs::reload_agent(
            self.backend.saver.clone(),
            self.backend.op_tx.clone(),
            self.backend.session_id(cx),
            renames,
        ));
        let (backend, window, app) = (self.backend.clone(), cx.entity().downgrade(), cx.to_async());
        cx.foreground_executor()
            .spawn(async move {
                let outcome = work.await;
                app.update(|cx| match outcome {
                    Ok(reloaded) => {
                        backend.land(&reloaded, cx);
                        // What the agent reports follows what it was rebuilt on.
                        let _ = window.update(cx, |settings, cx| {
                            settings.context.expire();
                            settings.security.forget();
                            cx.notify();
                        });
                        if let Some((tone, words)) = outcome_words(&reloaded, message) {
                            let _ = window.update(cx, |settings, cx| settings.say(tone, words, cx));
                        }
                    }
                    Err(failed) => {
                        let _ = window.update(cx, |settings, cx| {
                            settings.say(Tone::Err, failed.to_string(), cx);
                        });
                    }
                });
            })
            .detach();
        cx.notify();
    }

    /// What a provider operation answered: say its words, rebuild the agent,
    /// or write a key off this thread.
    pub(super) fn effect(&mut self, effect: agent::provider_ops::Effect, cx: &mut Context<Self>) {
        use agent::provider_ops::Effect;
        match effect {
            Effect::Nothing => {}
            Effect::Reload => self.saved(None, Vec::new(), cx),
            Effect::ReloadWith(words) => self.saved(Some(words), Vec::new(), cx),
            Effect::Renamed { from, to, message } => {
                self.saved(Some(message), vec![(from, to)], cx);
            }
            Effect::WriteKey(job) => self.write_key(*job, cx),
            Effect::Say(words) => self.say(Tone::Err, words, cx),
        }
        cx.notify();
    }

    /// Run a key job to its end, whole: the keyring's step on a thread of its
    /// own (it can wait as long as the person does), the config's half, the
    /// steps the keyring still owes, the file and the agent's rebuild, all on
    /// the runtime holding no sheet (`jobs`). Nothing else changes meanwhile,
    /// in this sheet or one opened later (`Saver::begin_key`); the sheet, if
    /// it is up when the job ends, is told the outcome.
    fn write_key(&mut self, job: agent::provider_ops::KeyJob, cx: &mut Context<Self>) {
        if !self.backend.saver.begin_key(job.provider()) {
            self.say(
                Tone::Err,
                format!("Still waiting for API key save; {}", job.not_started()),
                cx,
            );
            if let Some(form) = self.providers.form.as_mut() {
                form.saving = false;
            }
            return;
        }
        let work = self.backend.bridge.run(jobs::run_key_job(
            self.backend.saver.clone(),
            self.backend.op_tx.clone(),
            self.backend.session_id(cx),
            job,
        ));
        let (backend, window, app) = (self.backend.clone(), cx.entity().downgrade(), cx.to_async());
        cx.foreground_executor()
            .spawn(async move {
                let outcome = work.await;
                app.update(|cx| land_key(outcome, &backend, &window, cx));
            })
            .detach();
        cx.notify();
    }

    /// A config change was handed to the writer and needs no rebuild of the
    /// agent (the app's own preferences, the logs): tell the tray
    /// and write the file off this thread, saying `message` when it is there.
    pub(super) fn written(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        let config = self.backend.saver.config();
        self.backend.config_saved(&config, cx);
        let saver = self.backend.saver.clone();
        let work = self.backend.bridge.run(async move {
            tokio::task::spawn_blocking(move || saver.flush())
                .await
                .map_err(SaveError::from)
                .and_then(|flushed| flushed.map_err(SaveError::from))
        });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| match outcome {
                Ok(Ok(())) => {
                    if let Some(words) = message {
                        settings.say(Tone::Muted, words, cx);
                    }
                }
                Ok(Err(why)) => {
                    settings.say(
                        Tone::Err,
                        agent::present::config_not_saved(&why.to_string()),
                        cx,
                    );
                }
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }
}

/// The servers' keys: the book, and what writes, forgets and allows a key.
impl SettingsSheet {
    /// The book of the keys servers are owed.
    pub(super) fn key_book(&self) -> KeyBook {
        self.backend.saver.server_keys()
    }

    /// Have the book wake the window when an answer lands (a read of a key
    /// finished), through the bridge's channel, so the page draws it.
    pub(super) fn watch_keys(&self, cx: &mut Context<Self>) {
        let (tx, mut rx) = crate::bridge::channel::<()>();
        self.key_book().on_change(move || {
            let _ = tx.send(());
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while rx.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The keys every server declares: those of the servers the user
    /// configured, then the plugins' (once each).
    pub(super) fn declared_keys(&mut self, cx: &App) -> Vec<ServerSecrets> {
        let mut declared = agent::mcp_config::server_secrets(&self.backend.saver.global());
        for entry in &self.plugins_found(cx).entries {
            for secrets in &entry.secrets {
                if !declared.iter().any(|held| held.server == secrets.server) {
                    declared.push(secrets.clone());
                }
            }
        }
        declared
    }

    /// The key rows of the servers `declared` lists, as the book knows them.
    pub(super) fn keys_of(&self, declared: &[ServerSecrets]) -> Vec<KeyRow> {
        key_rows(
            declared,
            &self.key_book(),
            &SecretEnv::of_config(&self.backend.saver.global()),
        )
    }

    /// A key written or forgotten: the keyring is answered off the window's
    /// thread, and the page says what happened.
    fn edit_key(&mut self, row_id: &str, typed: String, cx: &mut Context<Self>) {
        let declared = self.declared_keys(cx);
        let rows = self.keys_of(&declared);
        let Some(row) = find_row(&rows, row_id).cloned() else {
            return;
        };
        let book = self.key_book();
        let work = self
            .backend
            .bridge
            .run(async move { book.edit(&row, &typed).await });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| match outcome {
                Ok(said) if said.failed => settings.say(Tone::Err, said.text, cx),
                Ok(said) => settings.say(Tone::Muted, said.text, cx),
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }

    /// A key's box was left holding `typed`: write it (an empty box is no
    /// edit: the box is empty until a key is typed in it).
    pub(super) fn save_server_key(&mut self, row_id: &str, typed: &str, cx: &mut Context<Self>) {
        if typed.trim().is_empty() {
            return;
        }
        self.edit_key(row_id, typed.to_string(), cx);
    }

    /// **Use $VAR** (`allow`) or **Stop using $VAR** on a plugin's key where
    /// the keyring is off: the person's one act that lets lulu read the key
    /// from its environment, written to their own config; the servers start
    /// again with it.
    pub(super) fn use_server_key(&mut self, row_id: &str, allow: bool, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let declared = self.declared_keys(cx);
        let rows = self.keys_of(&declared);
        let Some(row) = find_row(&rows, row_id).cloned() else {
            return;
        };
        if allow && row.awaiting().is_none() || !allow && !row.can_stop_using() {
            return;
        }
        let said = if allow {
            row.allowed_words()
        } else {
            row.stopped_words()
        };
        self.backend.saver.change(|cfg| {
            if allow {
                row.allow(cfg);
            } else {
                row.stop_using(cfg);
            }
        });
        self.saved(Some(said), Vec::new(), cx);
    }

    /// **Forget** on a key that is kept.
    pub(super) fn forget_server_key(&mut self, row_id: &str, cx: &mut Context<Self>) {
        self.edit_key(row_id, String::new(), cx);
    }
}
