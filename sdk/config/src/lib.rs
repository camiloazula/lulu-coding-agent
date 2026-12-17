mod address;
pub mod credentials;
pub mod loader;
pub mod schema;
mod storage;

pub use address::plain_address;
pub use loader::{
    ignored_api_keys, load_config, load_config_files, load_global_config, lock_path,
    read_config_file, save_config_to_path, save_config_to_path_removing,
    save_config_to_path_settling, save_user_config, try_load_config, try_load_config_pair,
    try_load_global_config, user_config_path, ConfigError, IgnoredApiKeys, LoadedConfig, Removal,
};
pub use loader::{
    is_global_only, project_forbids, project_may_set, project_settings, IgnoredProjectSettings,
    ProjectForbids, GLOBAL_ENABLED, GLOBAL_ONLY, PROJECT_MAY_SET, SWITCHABLE_TOOLS,
};
pub use loader::{project_telemetry, IgnoredProjectTelemetry};
pub use loader::{saved_global_key_store, saved_key_store, SavedKeyStore, SavedKeyStoreProblem};
pub use loader::{Ignored, ProjectFile};
pub use schema::{
    api_key_env_var, is_key_variable_name, switched_off, AgentSettings, AppSettings,
    AppearanceSettings, ColourSettings, Config, DiffPalette, FromProject, GuideScope, HeldKeys,
    KeyStore, KeysInForce, LoggerSettings, Profile, ProjectConfig, TelemetrySettings, ThemeChoice,
    ThemePreset, ToolSwitch, UiSettings, AGENT_DEFAULT_TEMPERATURE, DEFAULT_EFFORT,
    DEFAULT_PROFILE, DEFAULT_THINKING, SECRET_ENV_VARS,
};
pub use secure_storage::FileStamp;
pub use storage::{HomeAlreadySet, StorageDirs};

/// Re-exported so config consumers (e.g. the CLI's model-settings editor) can
/// name the per `provider:model` sampling bag without depending on `model`.
pub use model::{BackendProtocol, ModelRef, ModelSettings, ProviderName};
