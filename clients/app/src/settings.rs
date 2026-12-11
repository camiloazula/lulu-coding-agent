//! The config the window saves defaults to (`app.md` §9.12: `⌘S` makes a
//! choice the default). The documents the agent started from — the merged
//! config and the user's own file's — and the writer that puts a change in
//! the user's file, through the SDK's one path for it
//! (`agent::config_writer::apply_config_change`), the way the TUI's
//! `persist_config` does. The client picks the file (`agent::config`), the
//! SDK picks no location.

use std::sync::{Arc, Mutex, PoisonError};

use agent::config::ProjectFile;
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
    /// Every agent running (one per open session): a saved config is handed
    /// to all of them, not only the one in front.
    agents: Mutex<Vec<AgentEntry>>,
    /// The folder whose project config the merged document holds: the one the
    /// app was started in. An agent in any other folder runs on the user's own
    /// file with that folder's own project config over it, never the first
    /// folder's, so a cloned repository's config does not follow a session
    /// into another one.
    project: Mutex<Option<std::path::PathBuf>>,
    /// The project config file of each other folder an agent works in, by the
    /// folder resolved, each laid over the user's own file whenever it is asked
    /// for ([`Self::config_in`]).
    projects: Mutex<Vec<(std::path::PathBuf, ProjectFile)>>,
    /// Where the answers of the agents that rebuilt in the background go, to
    /// move their sessions' trays.
    landed: Mutex<Option<crate::bridge::Sender<Landed>>>,
    /// The user's file, as the writer writes it: a project save reads its
    /// `projects:` again ([`Self::save_project`]). `None` reads nothing.
    file: Option<std::path::PathBuf>,
}

/// Why [`Saver::save_project`] saved nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectSave {
    /// The SDK refused the record (`agent::project::set`).
    Refused(agent::project::ProjectError),
    /// The file could not be written: the writer's words.
    NotWritten(String),
}

impl std::fmt::Display for ProjectSave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(error) => error.fmt(f),
            Self::NotWritten(why) => f.write_str(&agent::present::config_not_saved(why)),
        }
    }
}

/// An agent the saver hands config to.
#[derive(Clone)]
pub struct AgentEntry {
    pub op_tx: tokio::sync::mpsc::Sender<agent::AgentOp>,
    /// The folder it works in, resolved.
    pub folder: std::path::PathBuf,
    /// The session it is on now (empty: none yet): the conversation whose
    /// gauge a reload republishes.
    pub session: String,
}

/// What a background agent answered to a config handed to it.
pub struct Landed {
    pub op_tx: tokio::sync::mpsc::Sender<agent::AgentOp>,
    pub config: Config,
    pub renames: Vec<(ProviderName, ProviderName)>,
    pub answer: Result<Option<agent::ModelRef>, String>,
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
            project: Mutex::new(None),
            projects: Mutex::new(Vec::new()),
            landed: Mutex::new(None),
            file: None,
        }
    }

    /// The saver of the user's file at `path`, the one its writer writes: a
    /// project save reads the file's `projects:` first.
    #[must_use]
    pub fn reading(mut self, path: std::path::PathBuf) -> Self {
        self.file = Some(path);
        self
    }

    /// The folder whose project config the merged document holds.
    pub fn set_project_folder(&self, folder: std::path::PathBuf) {
        *self.project.lock().unwrap_or_else(PoisonError::into_inner) = Some(folder);
    }

    /// The config an agent working in `folder` (resolved) runs on: the merged
    /// one in the folder the app started in; in any other the user's own file
    /// with that folder's project config over it, if it has one
    /// ([`Self::set_project`]).
    pub fn config_in(&self, folder: &std::path::Path) -> Config {
        let first = {
            let project = self.project.lock().unwrap_or_else(PoisonError::into_inner);
            project.as_deref().is_none_or(|first| first == folder)
        };
        if first {
            return self.config();
        }
        let global = self.global();
        let projects = self.projects.lock().unwrap_or_else(PoisonError::into_inner);
        projects
            .iter()
            .find(|(known, _)| known == folder)
            .and_then(|(_, file)| file.over(&global).ok())
            .unwrap_or(global)
    }

    /// The config the agent on `op_tx` runs on: its own folder's
    /// ([`Self::config_in`]), the merged one when the saver does not know the
    /// agent.
    pub fn config_of(&self, op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>) -> Config {
        self.agent(op_tx)
            .map_or_else(|| self.config(), |own| self.config_in(&own.folder))
    }

    /// The project config of `folder` (resolved) as it was read now: `None`
    /// when it has none, or the file could not be read.
    pub fn set_project(&self, folder: std::path::PathBuf, file: Option<ProjectFile>) {
        let mut projects = self.projects.lock().unwrap_or_else(PoisonError::into_inner);
        projects.retain(|(known, _)| *known != folder);
        if let Some(file) = file {
            projects.push((folder, file));
        }
    }

    /// The folder `folder` (resolved) has no agent in any more: its project
    /// config is forgotten.
    pub fn forget_folder(&self, folder: &std::path::Path) {
        self.set_project(folder.to_path_buf(), None);
    }

    /// The agent on `op_tx` stopped: a saved config is no longer handed to it.
    pub fn remove_agent(&self, op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>) {
        self.agents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|known| !known.op_tx.same_channel(op_tx));
    }

    /// An agent started in `folder` (resolved): a saved config reaches it too.
    pub fn add_agent(
        &self,
        op_tx: tokio::sync::mpsc::Sender<agent::AgentOp>,
        folder: std::path::PathBuf,
    ) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        agents.retain(|known| !known.op_tx.is_closed());
        if !agents.iter().any(|known| known.op_tx.same_channel(&op_tx)) {
            agents.push(AgentEntry {
                op_tx,
                folder,
                session: String::new(),
            });
        }
    }

    /// The agent on `op_tx` is on the session `id` now.
    pub fn set_agent_session(&self, op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>, id: &str) {
        let mut agents = self.agents.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = agents
            .iter_mut()
            .find(|known| known.op_tx.same_channel(op_tx))
        {
            entry.session = id.to_string();
        }
    }

    /// The agent running on `op_tx`, if the saver knows it.
    pub fn agent(&self, op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>) -> Option<AgentEntry> {
        self.agents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|known| known.op_tx.same_channel(op_tx))
            .cloned()
    }

    /// The agents running, other than the one on `op_tx`.
    pub fn other_agents(
        &self,
        op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>,
    ) -> Vec<AgentEntry> {
        self.agents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|known| !known.op_tx.is_closed() && !known.op_tx.same_channel(op_tx))
            .cloned()
            .collect()
    }

    /// Send what the background agents answer to `to`.
    pub fn landed_to(&self, to: crate::bridge::Sender<Landed>) {
        *self.landed.lock().unwrap_or_else(PoisonError::into_inner) = Some(to);
    }

    /// A background agent answered a reload.
    pub fn land(&self, landed: Landed) {
        if let Some(to) = &*self.landed.lock().unwrap_or_else(PoisonError::into_inner) {
            let _ = to.send(landed);
        }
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

    /// The same config, shared: every change puts a new one in its place, so
    /// a reader that kept this one can tell, by [`Arc::ptr_eq`], that nothing
    /// changed since, without cloning the config to look.
    pub fn config_shared(&self) -> Arc<Config> {
        Arc::clone(&self.docs().runtime)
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

    /// Add `project` to the user's projects, or replace the one with its
    /// primary (`agent::project::set`), and write the file; the user's own
    /// config as it now is comes back. Blocks (it waits for the writer), so
    /// the window calls it off its own thread.
    ///
    /// The window has no watch on the file, so the list it holds may be
    /// older than the file's: an entry taken out of `config.yaml` by hand
    /// while the app runs. The list is read from the file again (through the
    /// SDK's loader, after what was handed to the writer has reached it) and
    /// the project set on that, so a save never brings back what the person
    /// removed, and both documents take the file's list. A refusal changes
    /// nothing and writes nothing.
    pub fn save_project(
        &self,
        project: &agent::config::ProjectConfig,
    ) -> Result<Config, ProjectSave> {
        self.flush().map_err(ProjectSave::NotWritten)?;
        self.with_docs(|runtime, global, writer| {
            let mut config = (**global).clone();
            if let Some(file) = &self.file {
                // An unreadable file keeps the list held: the writer will
                // say what is wrong with the file when it writes.
                if let Ok(read) = agent::config::load_config_files(file, None) {
                    config.projects = read.projects;
                }
            }
            agent::project::set(&mut config, project.clone()).map_err(ProjectSave::Refused)?;
            apply_config_change(runtime, global, writer, |cfg| {
                cfg.projects.clone_from(&config.projects);
            });
            Ok(())
        })?;
        self.flush().map_err(ProjectSave::NotWritten)?;
        Ok(self.global())
    }

    /// Run `f` with both documents and the writer: what the SDK's provider
    /// operations take (`agent::provider_ops`). The documents are the ones every
    /// other save builds on, so what `f` changes is saved with the next flush.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// The keys MCP servers are owed from the credential store, over the same
    /// store (`agent::server_keys`).
    pub fn server_keys(&self) -> agent::server_keys::KeyBook {
        self.writer.server_keys().clone()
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
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    fn a_project_is_saved_to_the_file_and_a_refused_one_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let saver = saver(&path).reading(path.clone());
        let refused = saver.save_project(&agent::config::ProjectConfig {
            name: "  ".to_string(),
            folders: vec![dir.path().to_path_buf()],
            guides: None,
        });
        assert_eq!(
            refused.map(|_| ()),
            Err(ProjectSave::Refused(agent::project::ProjectError::NoName))
        );
        assert!(saver.global().projects.is_empty(), "nothing changed");
        let project = agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![dir.path().to_path_buf()],
            guides: None,
        };
        let global = saver.save_project(&project).unwrap();
        assert_eq!(global.projects, std::slice::from_ref(&project));
        assert_eq!(saver.global().projects, std::slice::from_ref(&project));
        assert_eq!(saver.config().projects, [project]);
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("projects:") && written.contains("lulu"),
            "written by the save itself: {written}"
        );
    }

    /// The window holds the list it read; a project taken out of the file by
    /// hand meanwhile stays out after the next save, and both documents take
    /// the file's list.
    #[test]
    fn a_save_reads_the_files_projects_so_one_removed_by_hand_stays_removed() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let path = dir.path().join("config.yaml");
        let saver = saver(&path).reading(path.clone());
        let project = |name: &str, folder: &std::path::Path| agent::config::ProjectConfig {
            name: name.to_string(),
            folders: vec![folder.to_path_buf()],
            guides: None,
        };
        saver.save_project(&project("first", &a)).unwrap();
        // The person takes it out of the file by hand while the app runs.
        std::fs::write(&path, "projects: []\n").unwrap();
        assert_eq!(
            saver.global().projects.len(),
            1,
            "the window still holds it"
        );
        let global = saver.save_project(&project("second", &b)).unwrap();
        assert_eq!(global.projects, [project("second", &b)], "not brought back");
        assert_eq!(saver.config().projects, [project("second", &b)]);
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("first"), "{written}");
        assert!(written.contains("second"), "{written}");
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
