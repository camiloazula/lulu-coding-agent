//! Permission-owned access to the generic capability configuration document.

use crate::Mode;

const CAPABILITY_ID: &str = "permission";
const MODE_KEY: &str = "mode";

/// Permission-specific configuration access layered over
/// [`config::Config`]'s generic capability configuration primitives.
pub trait PermissionConfigExt {
    /// Read the persisted permission mode, if one was configured.
    fn permission_mode(&self) -> Option<String>;

    /// The mode a session starts in: the configured one, [`Mode::Auto`] (the
    /// enum's default) when none is configured, or [`Mode::Manual`] for a
    /// spelling it does not know.
    fn default_permission_mode(&self) -> Mode {
        self.permission_mode()
            .map_or_else(Mode::default, |mode| Mode::from_config_str(&mode))
    }

    /// Persist the permission mode in the permission capability configuration.
    fn set_permission_mode(&mut self, mode: &str);
}

impl PermissionConfigExt for config::Config {
    fn permission_mode(&self) -> Option<String> {
        self.capabilities
            .get(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get(MODE_KEY))
            .and_then(serde_json::Value::as_str)
            .map(String::from)
    }

    fn set_permission_mode(&mut self, mode: &str) {
        self.set_capability_config_str(CAPABILITY_ID, MODE_KEY, mode);
    }
}
