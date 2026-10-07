pub mod credentials;
pub mod loader;
pub mod schema;
mod storage;

pub use loader::{
    load_config, load_global_config, project_plaintext_keys, read_config_file, save_config_to_path,
    save_config_to_path_removing, save_user_config, try_load_config, try_load_config_pair,
    try_load_global_config, user_config_path, ConfigError, LoadedConfig, Removal,
};
pub use loader::{project_telemetry, IgnoredProjectTelemetry};
pub use schema::{
    api_key_env_var, Config, DiffPalette, LoggerSettings, Profile, TelemetrySettings, ThemeChoice,
    UiSettings, AGENT_DEFAULT_TEMPERATURE, DEFAULT_EFFORT, DEFAULT_PROFILE, SECRET_ENV_VARS,
};
pub use storage::{HomeAlreadySet, StorageDirs};

/// Re-exported so config consumers (e.g. the CLI's model-settings editor) can
/// name the per `provider:model` sampling bag without depending on `model`.
pub use model::{BackendProtocol, ModelRef, ModelSettings, ProviderName};
