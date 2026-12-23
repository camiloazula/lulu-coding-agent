//! Homes besides the one `~` is: on Windows a network `HOMEDRIVE` (`H:`) or a
//! `HOME` of its own may hold keys, while lulu's home is the profile folder.
//! The guards read no environment, so the key folders of each are named to
//! them. A write or delete there needs no name to be found: it is outside the
//! workspace. The guards find a share home's keys only where a line spells
//! them with `\`.

use std::ffi::OsString;

use milo_guards::{Paths, Secret};

/// The keys and logins a home holds, and what a question calls each.
const KEY_PLACES: [(&str, &str); 38] = [
    (".ssh", "your SSH keys"),
    (".gnupg", "your GPG keys"),
    (".aws", "your AWS credentials"),
    (".azure", "your Azure credentials"),
    (".kube", "your Kubernetes credentials"),
    (".docker", "your Docker credentials"),
    (".oci", "your Oracle Cloud credentials"),
    (".netrc", "your saved logins"),
    (".git-credentials", "your git credentials"),
    (".config/git/credentials", "your git credentials"),
    (".config/gh", "your GitHub login"),
    (".config/hub", "your GitHub login"),
    (".config/gcloud", "your Google Cloud credentials"),
    (".npmrc", "your npm login"),
    (".pypirc", "your PyPI login"),
    (".cargo/credentials", "your crates.io login"),
    (".cargo/credentials.toml", "your crates.io login"),
    (".gem/credentials", "your RubyGems login"),
    (".m2/settings.xml", "your Maven logins"),
    (".terraform.d/credentials.tfrc.json", "your Terraform login"),
    (".vault-token", "your Vault login"),
    (".password-store", "your saved passwords"),
    (".pgpass", "your saved database logins"),
    (".my.cnf", "your saved database logins"),
    (".s3cfg", "your S3 credentials"),
    (".config/rclone", "your rclone logins"),
    (".config/op", "your 1Password login"),
    (".config/sops/age", "your encryption keys"),
    (".local/share/keyrings", "your keyrings"),
    ("Library/Keychains", "your keychains"),
    (
        "AppData/Roaming/Microsoft/Credentials",
        "your saved Windows logins",
    ),
    (
        "AppData/Local/Microsoft/Credentials",
        "your saved Windows logins",
    ),
    (
        "AppData/Roaming/Microsoft/Protect",
        "your Windows encryption keys",
    ),
    (
        "AppData/Roaming/Microsoft/Vault",
        "your saved Windows logins",
    ),
    ("AppData/Local/Microsoft/Vault", "your saved Windows logins"),
    ("AppData/Roaming/GitHub CLI", "your GitHub login"),
    ("AppData/Roaming/gcloud", "your Google Cloud credentials"),
    ("AppData/Roaming/gnupg", "your GPG keys"),
];

/// `paths` with the keys of every other home that `variable` names:
/// `HOMEDRIVE` with `HOMEPATH`, and `HOME`.
pub(super) fn with_other_homes(paths: Paths, variable: impl Fn(&str) -> Option<OsString>) -> Paths {
    let text = |name: &str| variable(name).and_then(|value| value.into_string().ok());
    let on_drive = text("HOMEDRIVE")
        .zip(text("HOMEPATH"))
        .map(|(drive, path)| drive + &path);
    let own = comparable(&paths.home.to_string_lossy());
    let secrets: Vec<Secret> = [on_drive, text("HOME")]
        .into_iter()
        .flatten()
        .filter(|home| is_absolute(home) && comparable(home) != own)
        .flat_map(|home| {
            let folder = home.trim_end_matches(['/', '\\']).to_string();
            KEY_PLACES.map(|(name, words)| Secret::folder(format!("{folder}/{name}"), words))
        })
        .collect();
    paths.with_secrets(secrets)
}

/// One spelling of a folder: Windows takes either separator and either case.
fn comparable(folder: &str) -> String {
    folder
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// Whether `folder` starts from a root or a drive, as this platform or
/// Windows spells one.
fn is_absolute(folder: &str) -> bool {
    folder.starts_with(['/', '\\']) || matches!(folder.as_bytes(), [_, b':', b'/' | b'\\', ..])
}

#[cfg(test)]
mod tests;
