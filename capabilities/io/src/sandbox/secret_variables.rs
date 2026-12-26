//! Which environment variables hold a credential, told by their names, and so
//! which ones a command or a plugin's hook is not handed while
//! `sandbox_secrets` is on, with a sandbox or without. The fixed names every
//! command loses (`config::SECRET_ENV_VARS` and the providers') are removed
//! apart from this rule.

use std::ffi::OsString;

/// A name that is one of these, or ends in `_` and one of them, is a secret.
const SECRET_ENDINGS: &[&str] = &[
    "TOKEN",
    "AUTHTOKEN",
    "APITOKEN",
    "SECRET",
    "SECRET_KEY",
    "SECRET_KEY_BASE",
    "PASSWORD",
    "PASSWD",
    "PASSPHRASE",
    "PASS",
    "PAT",
    "CREDENTIALS",
    "API_KEY",
    "APIKEY",
    "ACCESS_KEY",
    "PRIVATE_KEY",
    "MASTER_KEY",
    "ENCRYPTION_KEY",
    "SIGNING_KEY",
    "DATABASE_URL",
    "DATABASE_URI",
    "REDIS_URL",
    "REDIS_URI",
    "POSTGRES_URL",
    "POSTGRES_URI",
    "POSTGRESQL_URL",
    "POSTGRESQL_URI",
    "MYSQL_URL",
    "MONGO_URL",
    "MONGO_URI",
    "MONGODB_URL",
    "MONGODB_URI",
    "AMQP_URL",
    "RABBITMQ_URL",
    "WEBHOOK_URL",
];

/// Secrets whose names no ending covers.
const SECRET_NAMES: &[&str] = &[
    "PGPASSWORD",
    "MYSQL_PWD",
    "REDISCLI_AUTH",
    "DOCKER_AUTH_CONFIG",
    "COMPOSER_AUTH",
    "NPM_CONFIG__AUTH",
    "SSHPASS",
];

/// Terraform's token for one host, as in `TF_TOKEN_app_terraform_io`.
const SECRET_PREFIX: &str = "TF_TOKEN_";

/// Whether the variable `name` holds a credential by the look of it, in any
/// ASCII case.
#[must_use]
pub fn is_secret_variable(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    SECRET_NAMES.contains(&name.as_str())
        || name.starts_with(SECRET_PREFIX)
        || SECRET_ENDINGS.iter().any(|ending| {
            name.strip_suffix(ending)
                .is_some_and(|before| before.is_empty() || before.ends_with('_'))
        })
}

/// The secret names among the `inherited` ones, but for those `passed` lists
/// (`bash_pass_env`), each matched whole in any ASCII case. A name that is not
/// UTF-8 is judged by its lossy text.
#[must_use]
pub fn secret_variables_among<I>(inherited: I, passed: &[String]) -> Vec<OsString>
where
    I: IntoIterator<Item = OsString>,
{
    inherited
        .into_iter()
        .filter(|name| {
            let name = name.to_string_lossy();
            is_secret_variable(&name)
                && !passed
                    .iter()
                    .any(|listed| listed.eq_ignore_ascii_case(&name))
        })
        .collect()
}

#[cfg(test)]
mod tests;
