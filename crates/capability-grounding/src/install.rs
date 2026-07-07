// ── R7: install-command parsing + registries ─────────────────────────────────

/// A package registry lulu can existence-check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ecosystem {
    Pypi,
    Npm,
    Crates,
}

impl Ecosystem {
    pub(super) fn registry_name(self) -> &'static str {
        match self {
            Ecosystem::Pypi => "PyPI",
            Ecosystem::Npm => "npm",
            Ecosystem::Crates => "crates.io",
        }
    }

    pub(super) fn url(self, name: &str) -> String {
        match self {
            Ecosystem::Pypi => format!("https://pypi.org/pypi/{name}/json"),
            Ecosystem::Npm => format!("https://registry.npmjs.org/{name}"),
            Ecosystem::Crates => format!("https://crates.io/api/v1/crates/{name}"),
        }
    }
}

/// Flags that consume the FOLLOWING token as a value (a path/url/registry), so
/// that value isn't mistaken for a package name.
fn is_value_flag(flag: &str) -> bool {
    matches!(
        flag,
        "-r" | "--requirement"
            | "-c"
            | "--constraint"
            | "-e"
            | "--editable"
            | "-i"
            | "--index-url"
            | "--extra-index-url"
            | "--registry"
    )
}

/// Parse `(ecosystem, package-name)` pairs from a shell command's install/add
/// subcommands. Best-effort and conservative: it collects the contiguous
/// package block right after the verb (skipping leading flags) and stops at the
/// first trailing flag, so flag *values* (`--features derive`) and non-package
/// args (paths, URLs, requirements files) are not mistaken for packages.
pub(super) fn parse_install_packages(command: &str) -> Vec<(Ecosystem, String)> {
    let mut out = Vec::new();
    // Split into subcommands on shell separators (`;`/`|`/`&`/newline). Single
    // chars suffice — "&&"/"||" just yield empty pieces, which parse to nothing.
    for sub in command.split([';', '\n', '|', '&']) {
        let tokens: Vec<&str> = sub.split_whitespace().collect();
        let Some((eco, start)) = detect_install(&tokens) else {
            continue;
        };
        let args = &tokens[start..];
        let mut i = 0;
        // Skip leading flags (and the values of value-taking flags).
        while i < args.len() && args[i].starts_with('-') {
            i += if is_value_flag(args[i]) { 2 } else { 1 };
        }
        // Collect the contiguous package block; stop at the next flag.
        while i < args.len() && !args[i].starts_with('-') {
            if let Some(name) = extract_name(args[i]) {
                out.push((eco, name));
            }
            i += 1;
        }
    }
    out
}

/// Recognize an install/add subcommand from its tokens; return the ecosystem and
/// the index where package arguments begin. `None` if not an install command.
fn detect_install(tokens: &[&str]) -> Option<(Ecosystem, usize)> {
    let prog = tokens.first()?;
    let base = prog.rsplit('/').next().unwrap_or(prog); // strip any path prefix
    let after = |verb_at: usize| Some(verb_at + 1);
    match base {
        "pip" | "pip3" | "pipx" => {
            after(tokens.iter().position(|t| *t == "install")?).map(|i| (Ecosystem::Pypi, i))
        }
        "uv" => after(tokens.iter().position(|t| *t == "install" || *t == "add")?)
            .map(|i| (Ecosystem::Pypi, i)),
        "poetry" => after(tokens.iter().position(|t| *t == "add")?).map(|i| (Ecosystem::Pypi, i)),
        "python" | "python3" if tokens.contains(&"pip") => {
            after(tokens.iter().position(|t| *t == "install")?).map(|i| (Ecosystem::Pypi, i))
        }
        "npm" | "pnpm" => after(
            tokens
                .iter()
                .position(|t| matches!(*t, "install" | "i" | "add"))?,
        )
        .map(|i| (Ecosystem::Npm, i)),
        "yarn" => after(tokens.iter().position(|t| *t == "add")?).map(|i| (Ecosystem::Npm, i)),
        "cargo" => after(tokens.iter().position(|t| *t == "add")?).map(|i| (Ecosystem::Crates, i)),
        _ => None,
    }
}

/// Extract a bare package name from an install argument, stripping version specs
/// and extras (`foo==1`, `foo@1`, `foo[extra]`, `pkg>=1`). Returns `None` for
/// anything that isn't a plain registry name — paths, URLs, git sources, etc.
fn extract_name(tok: &str) -> Option<String> {
    // Strip surrounding shell quotes the tokenizer leaves on (e.g. `'flask>=2'`).
    let tok = tok.trim_matches(|c| c == '\'' || c == '"');
    if tok.is_empty() || tok.starts_with('.') || tok.starts_with("git+") || tok.contains("://") {
        return None;
    }
    // npm scoped package `@scope/name[@version]`: keep `@scope/name`.
    if let Some(rest) = tok.strip_prefix('@') {
        let scope_name = rest.split_once('@').map_or(rest, |(n, _ver)| n);
        return scope_name.contains('/').then(|| format!("@{scope_name}"));
    }
    // Plain name: cut at the first version/extra delimiter.
    let end = tok
        .find(['=', '<', '>', '~', '!', '@', '['])
        .unwrap_or(tok.len());
    let name = &tok[..end];
    // A '/' here means a path (plain registry names have none); skip it.
    (!name.is_empty() && !name.contains('/')).then(|| name.to_string())
}
