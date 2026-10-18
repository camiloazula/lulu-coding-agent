//! The config the window saves defaults to (`app.md` §9.12: `⌘S` makes a
//! choice the default). The documents the agent started from — the merged
//! config and the user's own file's — and the writer that puts a change in
//! the user's file, through the SDK's one path for it
//! (`agent::config_writer::apply_config_change`), the way the TUI's
//! `persist_config` does. The client picks the file (`agent::config`), the
//! SDK picks no location.

use std::sync::{Arc, Mutex, PoisonError};

use agent::config_writer::{apply_config_change, ConfigWriter};
use agent::credentials::{CredentialError, CredentialStore};
use agent::provider_ops::{Finished, KeyAnswer, KeyJob};
use agent::{Config, ProviderName};
use gpui_kit::{App, Global};

/// The application a path opens in (`app.editor`), as the config last said:
/// the transcript's links and the review pane read it where no window state
/// reaches them. `None` is the default text editor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editor(pub Option<String>);

impl Global for Editor {}

impl Editor {
    /// The editor `config` names.
    #[must_use]
    pub fn of(config: &Config) -> Self {
        Self(config.app.editor().map(str::to_string))
    }

    /// The editor paths open in now, `None` for the default text editor.
    #[must_use]
    pub fn current(cx: &App) -> Option<String> {
        cx.try_global::<Self>().and_then(|editor| editor.0.clone())
    }

    /// Take `config`'s editor as the one paths open in.
    pub fn remember(config: &Config, cx: &mut App) {
        cx.set_global(Self::of(config));
    }
}

/// Whether the window draws dark under `choice` (`ui.theme`), where the system
/// is in `appearance`: `auto` follows the system.
#[must_use]
pub fn dark_for(choice: agent::config::ThemeChoice, system_dark: bool) -> bool {
    match choice {
        agent::config::ThemeChoice::Auto => system_dark,
        agent::config::ThemeChoice::Dark => true,
        agent::config::ThemeChoice::Light => false,
    }
}

/// The Lulu home as the UI names it (`~/.lulu`, or wherever `LULU_HOME` put
/// it, shortened with `~` under the real home).
#[must_use]
pub fn home_label() -> String {
    agent::present::folder(
        agent::StorageDirs::lulu_home().root(),
        std::env::home_dir().as_deref(),
    )
}

/// The two config documents and the writer for the user's file.
pub struct Saver {
    writer: ConfigWriter,
    docs: Mutex<Docs>,
    /// The provider whose key a job is writing to the keyring right now. A job
    /// runs whole whether or not the window that started it is open, and a
    /// window opened meanwhile sees it here: no second job overlaps the first.
    keying: Mutex<Option<ProviderName>>,
    /// The channel of every agent running (one per open session): a saved
    /// config is handed to all of them, not only the one in front.
    agents: Mutex<Vec<tokio::sync::mpsc::Sender<agent::AgentOp>>>,
}

struct Docs {
    /// The merged config the agent runs on.
    runtime: Arc<Config>,
    /// The user's own file, which is all a save writes.
    global: Arc<Config>,
}

impl std::fmt::Debug for Saver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Saver")
    }
}

impl Saver {
    pub fn new(runtime: Config, global: Config, writer: ConfigWriter) -> Self {
        Self {
            writer,
            docs: Mutex::new(Docs {
                runtime: Arc::new(runtime),
                global: Arc::new(global),
            }),
            keying: Mutex::new(None),
            agents: Mutex::new(Vec::new()),
        }
    }

    /// An agent started: a saved config reaches it too.
    pub fn add_agent(&self, op_tx: tokio::sync::mpsc::Sender<agent::AgentOp>) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        agents.retain(|known| !known.is_closed());
        if !agents.iter().any(|known| known.same_channel(&op_tx)) {
            agents.push(op_tx);
        }
    }

    /// The agents running, other than the one on `op_tx`.
    pub fn other_agents(
        &self,
        op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>,
    ) -> Vec<tokio::sync::mpsc::Sender<agent::AgentOp>> {
        self.agents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|known| !known.is_closed() && !known.same_channel(op_tx))
            .cloned()
            .collect()
    }

    /// Claim the keyring for `provider`'s key write: false when another write
    /// holds it (nothing else changes until the keyring answers, §9.12).
    pub fn begin_key(&self, provider: &ProviderName) -> bool {
        let mut keying = self.keying.lock().unwrap_or_else(PoisonError::into_inner);
        if keying.is_some() {
            return false;
        }
        *keying = Some(provider.clone());
        true
    }

    /// The key write ended, whole.
    pub fn end_key(&self) {
        *self.keying.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The provider whose key is being written, if one is.
    pub fn key_busy(&self) -> Option<ProviderName> {
        self.keying
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn docs(&self) -> std::sync::MutexGuard<'_, Docs> {
        self.docs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The config the agent runs on, as it stands now.
    pub fn config(&self) -> Config {
        (*self.docs().runtime).clone()
    }

    /// Change both documents with `mutate` and hand the change to the writer;
    /// the config the agent should be given is the answer. The file is
    /// written by [`Self::flush`], off the window's thread.
    pub fn change(&self, mutate: impl Fn(&mut Config)) -> Config {
        let mut docs = self.docs();
        let Docs { runtime, global } = &mut *docs;
        apply_config_change(runtime, global, &self.writer, mutate);
        (**runtime).clone()
    }

    /// Run `f` with both documents and the writer: what the SDK's provider
    /// operations take (`agent::provider_ops`). The documents are the ones every
    /// other save builds on, so what `f` changes is saved with the next flush.
    pub fn with_docs<R>(
        &self,
        f: impl FnOnce(&mut Arc<Config>, &mut Arc<Config>, &ConfigWriter) -> R,
    ) -> R {
        let mut docs = self.docs();
        let Docs { runtime, global } = &mut *docs;
        f(runtime, global, &self.writer)
    }

    /// The user's own file's config, as it stands now.
    pub fn global(&self) -> Config {
        (*self.docs().global).clone()
    }

    /// Where provider keys are kept: what a key write runs against, off the
    /// window's thread.
    pub fn credentials(&self) -> Arc<dyn CredentialStore> {
        Arc::clone(self.writer.credentials())
    }

    /// The window's half of a key write, once the keyring has answered: the
    /// config changes as the job says and the file is handed to the writer.
    pub fn finish_key(&self, job: KeyJob, result: Result<KeyAnswer, CredentialError>) -> Finished {
        self.with_docs(|runtime, global, writer| job.finish(result, runtime, global, writer))
    }

    /// Wait for what was handed to the writer to reach the file. Blocks, so
    /// the window calls it from a blocking task, never on its own thread.
    pub fn flush(&self) -> Result<(), String> {
        let flushed = self.writer.flush();
        let mut docs = self.docs();
        let Docs { runtime, global } = &mut *docs;
        match &flushed {
            // The live documents take what the write put on disk.
            Ok(()) => self.writer.settle_documents(global, runtime),
            Err(_) => self.writer.abandon_claims(global, runtime),
        }
        flushed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saver(path: &std::path::Path) -> Saver {
        Saver::new(
            Config::default(),
            Config::default(),
            ConfigWriter::new(path.to_path_buf()),
        )
    }

    #[test]
    fn a_change_reaches_both_documents_and_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let saver = saver(&path);
        let changed = saver.change(|cfg| cfg.model = Some("openai:nemotron".parse().unwrap()));
        assert_eq!(
            changed.model.as_ref().map(ToString::to_string).as_deref(),
            Some("openai:nemotron")
        );
        assert_eq!(saver.config().model, changed.model);
        saver.flush().unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("nemotron"), "{written}");
    }

    #[test]
    fn a_second_change_builds_on_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let saver = saver(&path);
        saver.change(|cfg| cfg.model = Some("openai:a".parse().unwrap()));
        let second = saver.change(|cfg| cfg.set_profile(agent::config::Profile::Off));
        assert_eq!(second.model.as_ref().unwrap().id, "a");
        assert_eq!(second.profile(), agent::config::Profile::Off);
        saver.flush().unwrap();
    }
}
