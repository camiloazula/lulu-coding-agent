//! Where a server's secret comes from when the OS keyring is off by choice
//! (`key_store: env`).
//!
//! Under the keyring a server's secret is read from the credential store
//! (`mcp:<server>:<variable>`). Where the person left the keyring off there is
//! no store to read, so each declared secret `VAR` is read from lulu's own
//! environment instead: the variable of the same name, or the one the person
//! mapped it to in their own config file,
//!
//! ```yaml
//! capabilities:
//!   mcp:
//!     configurations:
//!       secret_env:
//!         lulu-brave/lulu-brave:      # the server's id, as `/status` names it
//!           BRAVE_API_KEY: WORK_BRAVE_KEY
//! ```
//!
//! The map is keyed by the server's id, then by the variable the server
//! declares, so it covers a plugin's server (which has no entry of its own in
//! the config) and one the user configured alike, and the mapping of one
//! server never reaches another's. It is read from the user's own config
//! only: a project's is dropped by the merge, and named in its notice
//! (`GLOBAL_ONLY`), because it chooses which variable of the user's
//! environment a server is handed.
//!
//! The rules are here once, so the MCP capability that reads the variable and
//! every frontend that says where a key comes from agree
//! ([`SecretEnv::variable`], [`from_env_words`], [`export_words`]).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::plain_text::sanitize_text;
use crate::SecretFromStore;

/// The capability whose configuration holds the map.
const MCP_CAPABILITY: &str = "mcp";

/// The setting of the `mcp` capability that holds the map: server id, then
/// the variable the server declares, then the variable of lulu's environment
/// it is read from.
pub const CONFIG_SECRET_ENV: &str = "secret_env";

/// How many characters of a mapped name a sentence shows: the name is from a
/// file.
const SHOWN_NAME: usize = 40;

/// The variables of lulu's own environment each server's secrets are read
/// from, as the user's config maps them: what is not mapped is read from the
/// variable of the same name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretEnv {
    /// By server id, then declared variable: what the config says, as it was
    /// written (judged when asked for, so a bad name is said where it is
    /// used).
    mapped: BTreeMap<String, BTreeMap<String, String>>,
}

impl SecretEnv {
    /// The map `cfg` holds: its `mcp` capability's `secret_env`. A project
    /// config never has one (the merge drops it); an entry that is not a
    /// mapping of names is kept as a name that fails [`Self::variable`], so
    /// the secret reads as not set and says why, never as the default.
    #[must_use]
    pub fn of_config(cfg: &config::Config) -> Self {
        cfg.capability_config_value(MCP_CAPABILITY, CONFIG_SECRET_ENV)
            .map(Self::from_value)
            .unwrap_or_default()
    }

    /// The map `value` (the setting's value) holds.
    #[must_use]
    pub fn from_value(value: &Value) -> Self {
        let mut mapped = BTreeMap::new();
        for (server, variables) in value.as_object().into_iter().flatten() {
            let Some(variables) = variables.as_object() else {
                continue;
            };
            mapped.insert(
                server.clone(),
                variables
                    .iter()
                    .map(|(declared, source)| {
                        (
                            declared.clone(),
                            source.as_str().unwrap_or_default().to_owned(),
                        )
                    })
                    .collect(),
            );
        }
        Self { mapped }
    }

    /// The part of the map that is the server `server`'s: declared variable to
    /// the variable it is read from.
    #[must_use]
    pub fn for_server(&self, server: &str) -> BTreeMap<String, String> {
        self.mapped.get(server).cloned().unwrap_or_default()
    }

    /// The variable of lulu's environment the secret `declared` of the server
    /// `server` is read from.
    ///
    /// # Errors
    ///
    /// Why the config's mapping cannot be used, in words for the row that
    /// shows it: the secret then reads as not set.
    pub fn variable(&self, server: &str, declared: &str) -> Result<String, String> {
        source_variable(declared, self.mapped.get(server).unwrap_or(&NONE))
    }

    /// [`Self::variable`] for a declared secret.
    ///
    /// # Errors
    ///
    /// As [`Self::variable`].
    pub fn variable_of(&self, server: &str, secret: &SecretFromStore) -> Result<String, String> {
        self.variable(server, &secret.env)
    }

    /// Every variable the config maps a secret to, for the places that must
    /// not hand them to a command the model runs. Names that cannot be used
    /// are left out.
    #[must_use]
    pub fn mapped_variables(&self) -> Vec<String> {
        self.mapped
            .values()
            .flat_map(BTreeMap::values)
            .filter(|name| mapped_problem(name).is_none())
            .cloned()
            .collect()
    }
}

static NONE: BTreeMap<String, String> = BTreeMap::new();

/// The variable of lulu's environment the secret `declared` is read from, given
/// what the config maps for its server: the mapped name when there is one
/// (judged by the rules of a secret's variable, [`mapped_problem`]), else the
/// declared name itself.
///
/// # Errors
///
/// The mapped name cannot be used, in words that name the secret and the
/// name (cut and made safe to show).
pub fn source_variable(
    declared: &str,
    mapped: &BTreeMap<String, String>,
) -> Result<String, String> {
    match mapped.get(declared) {
        None => Ok(declared.to_owned()),
        Some(name) => match mapped_problem(name) {
            None => Ok(name.clone()),
            Some(why) => {
                let shown: String = sanitize_text(name).chars().take(SHOWN_NAME).collect();
                Err(format!(
                    "secret_env maps {declared} to {shown:?}, which cannot be used: {why}"
                ))
            }
        },
    }
}

/// Why `name` cannot be the variable a secret is read from, by the rules a
/// declared secret's variable keeps ([`SecretFromStore::check`]) except its
/// capital letters: it is a name in the person's own environment.
fn mapped_problem(name: &str) -> Option<String> {
    if !config::schema::is_variable_name(name) {
        return Some(
            "it must be a variable name of letters, digits and _, not starting with a digit"
                .to_owned(),
        );
    }
    crate::secret_from_store::reserved_problem(name)
}

/// What a key row says of a secret read from the environment, where the label
/// is named beside it: `From $BRAVE_API_KEY · set`, or what to do about it.
#[must_use]
pub fn from_env_words(variable: &str, set: bool, optional: bool) -> String {
    if set {
        format!("From ${variable} · set")
    } else if optional {
        format!("From ${variable} · not set (optional)")
    } else {
        format!("From ${variable} · not set — export it before starting lulu")
    }
}

/// What to do about secrets that are not set, as a refusal says it: `export
/// BRAVE_API_KEY before you start lulu`.
#[must_use]
pub fn export_words(variables: &[String]) -> String {
    let joined = match variables {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    format!("export {joined} before you start lulu (it is read once, when the server starts)")
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(value: &Value) -> SecretEnv {
        SecretEnv::from_value(value)
    }

    #[test]
    fn a_secret_is_read_from_the_variable_of_its_own_name_unless_mapped() {
        let env = map(&json!({"p/s": {"BRAVE_API_KEY": "WORK_BRAVE"}}));
        assert_eq!(env.variable("p/s", "BRAVE_API_KEY").unwrap(), "WORK_BRAVE");
        // Another variable of the same server, and another server's, are not.
        assert_eq!(env.variable("p/s", "OTHER").unwrap(), "OTHER");
        assert_eq!(
            env.variable("q/s", "BRAVE_API_KEY").unwrap(),
            "BRAVE_API_KEY"
        );
        assert_eq!(
            SecretEnv::default()
                .variable("p/s", "BRAVE_API_KEY")
                .unwrap(),
            "BRAVE_API_KEY"
        );
        assert_eq!(
            env.for_server("p/s")
                .get("BRAVE_API_KEY")
                .map(String::as_str),
            Some("WORK_BRAVE")
        );
        assert!(env.for_server("q/s").is_empty());
    }

    #[test]
    fn a_mapping_that_cannot_be_used_reads_nothing_and_says_why() {
        for (bad, says) in [
            (json!("PATH"), "needs to run"),
            (json!("HOME"), "needs to run"),
            (json!("PLUGIN_ROOT"), "lulu sets it"),
            (json!("2KEY"), "variable name"),
            (json!("A-B"), "variable name"),
            (json!(""), "variable name"),
            (json!(7), "variable name"),
            (json!(true), "variable name"),
            (json!("x\u{1b}[31m"), "variable name"),
        ] {
            let env = map(&json!({"p/s": {"KEY": bad.clone()}}));
            let why = env.variable("p/s", "KEY").unwrap_err();
            assert!(why.starts_with("secret_env maps KEY to"), "{bad}: {why}");
            assert!(why.contains(says), "{bad}: {why}");
            assert!(!why.contains('\u{1b}'), "{why:?}");
        }
        // A name from a file is cut before it is shown.
        let long = "A".repeat(500) + "-";
        let why = map(&json!({"p/s": {"KEY": long}}))
            .variable("p/s", "KEY")
            .unwrap_err();
        assert!(why.len() < 200, "{why}");
        // A lower-case name in the person's own environment is fine.
        assert_eq!(
            map(&json!({"p/s": {"KEY": "work_key"}}))
                .variable("p/s", "KEY")
                .unwrap(),
            "work_key"
        );
    }

    #[test]
    fn what_is_not_a_map_of_maps_maps_nothing() {
        for value in [json!(null), json!("x"), json!([1]), json!({"p/s": "X"})] {
            assert_eq!(map(&value), SecretEnv::default(), "{value}");
        }
    }

    #[test]
    fn the_mapped_variables_are_the_usable_ones() {
        let env = map(&json!({"a/b": {"K": "ONE", "L": "PATH"}, "c/d": {"K": "TWO"}}));
        let mut names = env.mapped_variables();
        names.sort();
        assert_eq!(names, ["ONE", "TWO"]);
    }

    #[test]
    fn the_words_say_where_the_key_comes_from_and_what_to_do() {
        assert_eq!(
            from_env_words("BRAVE_API_KEY", true, false),
            "From $BRAVE_API_KEY · set"
        );
        assert_eq!(
            from_env_words("BRAVE_API_KEY", false, false),
            "From $BRAVE_API_KEY · not set — export it before starting lulu"
        );
        assert_eq!(
            from_env_words("BRAVE_API_KEY", false, true),
            "From $BRAVE_API_KEY · not set (optional)"
        );
        assert_eq!(
            export_words(&["A".to_owned()]),
            "export A before you start lulu (it is read once, when the server starts)"
        );
        assert!(
            export_words(&["A".to_owned(), "B".to_owned(), "C".to_owned()])
                .starts_with("export A, B and C before")
        );
    }
}
