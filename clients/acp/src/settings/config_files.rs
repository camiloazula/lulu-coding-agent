//! The config files ACP reads and writes: the config in force, the
//! user-global one and its file, and the lock a settings change holds
//! ([`ConfigFiles`]); a change is saved as the default and the agent rebuilt
//! from it.

use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::Mutex;

use crate::{AcpState, AgentOp, Config, Result, SettingsError};

/// The config in force, the user-global config ACP edits and the file it
/// is saved to, and the lock a settings change holds. Each keeps its own
/// lock.
pub(crate) struct ConfigFiles {
    /// Serialize settings transactions that rebuild the bundle or update a
    /// process-global capability knob. This is separate from `prompt`: mode,
    /// effort and profile changes (per-session live settings, no rebuild) are
    /// allowed during a turn, while model changes wait for the prompt
    /// boundary. An effort change takes this lock alone: its levels and its
    /// per-provider slot follow the model, so it waits out a switch.
    pub(crate) settings: Mutex<()>,
    /// The runtime config, used to enumerate the configured models for the
    /// model dropdown.
    pub(crate) config: StdMutex<Config>,
    /// The writable user-global config. ACP settings persist here without
    /// leaking project-local overlays into the Lulu home's `config.yaml`.
    pub(crate) global_config: StdMutex<Config>,
    /// Where [`Self::global_config`] is saved: the client's choice, the
    /// user's `config.yaml` in the Lulu home for `lulu acp`.
    pub(crate) config_file: std::path::PathBuf,
    /// The homes the server's plugins and skills live under: the machine's
    /// for `lulu acp`.
    pub(crate) homes: capability_skills::SkillHomes,
}

/// The user-global config ACP edits, and the file it is saved to: the
/// client's choice (`lulu acp` passes the Lulu home's `config.yaml`).
pub(crate) struct GlobalConfig {
    pub(crate) config: Arc<Config>,
    pub(crate) file: std::path::PathBuf,
    /// The homes the server's plugins and skills live under.
    pub(crate) homes: capability_skills::SkillHomes,
}

impl GlobalConfig {
    pub(crate) fn new(cfg: Arc<Config>, file: std::path::PathBuf) -> Self {
        Self {
            config: cfg,
            file,
            homes: capability_skills::SkillHomes::machine(),
        }
    }
}

impl AcpState {
    /// Where the plugins of a session in `workspace_dirs` are: the server's
    /// home, and the session's project.
    pub(crate) fn plugin_roots(
        &self,
        workspace_dirs: &[std::path::PathBuf],
    ) -> capability_plugins::Roots {
        capability_plugins::Roots::in_storage(&self.config_files.homes.lulu, workspace_dirs)
    }

    pub(crate) fn current_config(&self) -> Config {
        self.config_files
            .config
            .lock()
            .map(|cfg| cfg.clone())
            .unwrap_or_default()
    }

    /// Save the user-global config after `edit`. The save may wait up to a second
    /// for another process's save of the file, so it runs on a blocking thread,
    /// never on a runtime worker. A failure is logged: a setting that is only a
    /// default for the next thread is not worth a message
    /// ([`Self::try_persist_global_config`] says it, for the one that is).
    pub(crate) async fn persist_global_config(&self, edit: impl FnOnce(&mut Config)) {
        let _ = self.try_persist_global_config(edit).await;
    }

    /// [`Self::persist_global_config`] saying how it went: the words of the
    /// failure, for a command whose answer must not claim a save that did not
    /// happen.
    async fn try_persist_global_config(
        &self,
        edit: impl FnOnce(&mut Config),
    ) -> Result<(), SettingsError> {
        let mut saved = None;
        if let Ok(mut cfg) = self.config_files.global_config.lock() {
            edit(&mut cfg);
            saved = Some(cfg.clone());
        }
        let Some(cfg) = saved else {
            return Err(SettingsError::Unavailable);
        };
        let path = self.config_files.config_file.clone();
        let saving = tokio::task::spawn_blocking(move || {
            agent::config::save_config_to_path_settling(&path, &cfg, agent::config::Removal::NONE)
        });
        match saving.await {
            // The document takes what the write put on disk.
            Ok(Ok(settled)) => {
                if let Ok(mut cfg) = self.config_files.global_config.lock() {
                    cfg.settle(&settled);
                }
                Ok(())
            }
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "failed to save ACP command setting");
                Err(SettingsError::Save(error))
            }
            Err(error) => {
                tracing::warn!(error = %error, "the ACP command setting save did not finish");
                Err(SettingsError::Unfinished)
            }
        }
    }

    /// Save where provider keys are kept, in the user's own config, and say
    /// how it went. A save that fails changes nothing here either: both
    /// documents go back to what they held, so the answer never claims a choice
    /// the file does not have, and a later save does not write it unasked.
    /// Nothing is rebuilt: the choice applies at the next start. The servers'
    /// key book is told, so no server key is written to the keyring this run
    /// still has.
    pub(crate) async fn save_key_store(
        &self,
        conversation: &str,
        store: agent::config::KeyStore,
    ) -> Result<(), SettingsError> {
        let _settings = self.config_files.settings.lock().await;
        let before = (
            self.config_files.config.lock().ok().map(|cfg| cfg.clone()),
            self.config_files
                .global_config
                .lock()
                .ok()
                .map(|cfg| cfg.clone()),
        );
        if let Ok(mut cfg) = self.config_files.config.lock() {
            agent::commands::security::apply_key_store(&mut cfg, store);
        }
        let saved = self
            .try_persist_global_config(|cfg| {
                agent::commands::security::apply_key_store(cfg, store);
            })
            .await;
        if saved.is_err() {
            if let (Some(config), Ok(mut held)) = (before.0, self.config_files.config.lock()) {
                *held = config;
            }
            if let (Some(global), Ok(mut held)) = (before.1, self.config_files.global_config.lock())
            {
                *held = global;
            }
            return saved;
        }
        if let Some(book) = self.server_key_book() {
            book.keyring_chosen_off(store == agent::config::KeyStore::Env);
        }
        // The agent's own copy of the config, for the words a key typed in this
        // run is refused in ([`agent::provider_ops::keyring_refusal`]).
        let _ = self
            .op_tx
            .send(AgentOp::RefreshConfig {
                cfg: self.current_config(),
                session_id: conversation.to_string(),
            })
            .await;
        Ok(())
    }

    /// Make a setting the configured default, as the TUI does: every switch
    /// of a mode, profile, effort or thinking is saved, so a new thread
    /// starts with it. `edit` writes it into the runtime config and the user-global one, which
    /// is saved, and the agent takes the new config at its next idle
    /// boundary, so later sessions start with it. `conversation` is the
    /// thread whose gauge the agent republishes. Waits out a model switch in
    /// flight, as the TUI's save waits out a rebuild, so the config it hands
    /// the agent carries the model the agent is switching to.
    pub(crate) async fn save_default(&self, conversation: &str, edit: impl Fn(&mut Config)) {
        let _settings = self.config_files.settings.lock().await;
        self.save_default_holding(conversation, edit).await;
    }

    /// [`Self::save_default`] for a caller that already holds `settings`.
    pub(crate) async fn save_default_holding(
        &self,
        conversation: &str,
        edit: impl Fn(&mut Config),
    ) {
        if let Ok(mut cfg) = self.config_files.config.lock() {
            edit(&mut cfg);
        }
        self.persist_global_config(&edit).await;
        let _ = self
            .op_tx
            .send(AgentOp::RefreshConfig {
                cfg: self.current_config(),
                session_id: conversation.to_string(),
            })
            .await;
    }
}
