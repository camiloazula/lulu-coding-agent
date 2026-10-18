//! The config the window saves defaults to (`app.md` §9.12: `⌘S` makes a
//! choice the default). The documents the agent started from — the merged
//! config and the user's own file's — and the writer that puts a change in
//! the user's file, through the SDK's one path for it
//! (`agent::config_writer::apply_config_change`), the way the TUI's
//! `persist_config` does. The client picks the file (`agent::config`), the
//! SDK picks no location.

use std::sync::{Arc, Mutex, PoisonError};

use agent::config_writer::{apply_config_change, ConfigWriter};
use agent::Config;

/// The two config documents and the writer for the user's file.
pub struct Saver {
    writer: ConfigWriter,
    docs: Mutex<Docs>,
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
        }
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
