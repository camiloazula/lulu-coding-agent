//! The settings ACP keeps and shows, a part of the state each: the config
//! files, the model in use, the keys the MCP servers are owed, and the
//! config options an editor was sent. A conversation's own settings (its
//! mode, effort, thinking and profile) are `session_settings`'s.

mod config_files;
mod model_choice;
mod sent_options;
mod server_key_books;

pub(crate) use config_files::{ConfigFiles, GlobalConfig};
pub(crate) use model_choice::ModelChoice;
pub(crate) use sent_options::SentOptions;
pub(crate) use server_key_books::ServerKeyBooks;
