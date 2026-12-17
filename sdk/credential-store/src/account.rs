//! Where a secret is kept: the keyring service of a Lulu home, and the
//! account of a provider's key or an MCP server's secret.

use std::path::Path;

/// The prefix of every keyring service lulu keeps secrets under (see
/// [`service_for_home`]); no home uses it bare.
pub const DEFAULT_SERVICE: &str = "lulu-coding-agent";

/// The keyring service for the Lulu home at `home`. Every home, the default
/// `~/.lulu` included, has a service of its own,
/// `lulu-coding-agent:<canonical absolute path>`, so a sandbox (made with
/// `--home`, `LULU_HOME` or only another `HOME`) starts with no keys, cannot
/// read the user's and never overwrites them. The path is canonicalised (a
/// symlink and its target are one home). A home that does not exist yet gets
/// the service it will have once it is created: its nearest existing ancestor
/// is canonicalised and the rest appended, so the first start (the folder is
/// made after the service is chosen) and every later one agree.
#[must_use]
pub fn service_for_home(home: &Path) -> String {
    format!("{DEFAULT_SERVICE}:{}", unambiguous(&canonical_home(home)))
}

/// `home` made absolute, with the nearest ancestor that exists canonicalised
/// (symlinks and the file system's own spelling, e.g. case on macOS) and the
/// missing tail appended as written. A tail with a `..` is left as given.
fn canonical_home(home: &Path) -> std::path::PathBuf {
    let absolute = std::path::absolute(home).unwrap_or_else(|_| home.to_path_buf());
    let mut tail = Vec::new();
    let mut current = absolute.as_path();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(current) {
            return tail
                .iter()
                .rev()
                .fold(canonical, |path, name| path.join(name));
        }
        match (current.file_name(), current.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                current = parent;
            }
            _ => return absolute,
        }
    }
}

/// `path` as text such that two different paths never give the same text: its
/// own characters when it is valid UTF-8 (and holds no U+FFFD, which the lossy
/// text of another path would also show), else the lossy text with the exact
/// bytes (units) in hex after a `#`, since `display()` would turn every invalid
/// byte into the same U+FFFD.
fn unambiguous(path: &Path) -> String {
    if let Some(text) = path.to_str().filter(|text| !text.contains('\u{FFFD}')) {
        return text.to_string();
    }
    use std::fmt::Write as _;

    let mut exact = String::new();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        for byte in path.as_os_str().as_bytes() {
            let _ = write!(exact, "{byte:02x}");
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        for unit in path.as_os_str().encode_wide() {
            let _ = write!(exact, "{unit:04x}");
        }
    }
    format!("{}#{exact}", path.display())
}

/// The account a provider's API key is kept under: `provider:<name>`. What the
/// entry holds is a [`BoundKey`]: the key with the address it was entered for.
#[must_use]
pub fn provider_account(name: &str) -> String {
    format!("provider:{name}")
}

/// The prefix of every account an MCP server's secret is kept under.
pub const MCP_ACCOUNT_PREFIX: &str = "mcp:";

/// The account an MCP server's secret is kept under:
/// `mcp:<full name>:<variable>`, where the full name is the server's id among
/// the configured servers (`<plugin>/<server>` for a plugin's) and the variable
/// is the environment variable the secret is set in when the server starts. A
/// server can hold one entry per variable. What the entry holds is the bare
/// secret, unlike a provider's [`BoundKey`]: it goes to one program, which
/// decides where to send it.
///
/// The variable is a name of letters, digits and `_`, so the last `:` always
/// ends the server's name, whatever that name holds
/// ([`parse_mcp_server_account`]).
#[must_use]
pub fn mcp_server_account(full_name: &str, env: &str) -> String {
    format!("{MCP_ACCOUNT_PREFIX}{full_name}:{env}")
}

/// The server and the variable of an account [`mcp_server_account`] made, or
/// `None` when `account` is not one: no `mcp:` prefix, an empty server name,
/// or a variable that is not a name of ASCII letters, digits and `_` that does
/// not start with a digit.
#[must_use]
pub fn parse_mcp_server_account(account: &str) -> Option<(&str, &str)> {
    let rest = account.strip_prefix(MCP_ACCOUNT_PREFIX)?;
    let (server, env) = rest.rsplit_once(':')?;
    let mut chars = env.chars();
    let named = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    (!server.is_empty() && named).then_some((server, env))
}
