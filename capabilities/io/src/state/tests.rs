use super::*;
use std::sync::Arc;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let mut temp_path = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        temp_path.push(format!("lulu-sandbox-test-{pid}-{nanos}-{seq}"));
        std::fs::create_dir_all(&temp_path).unwrap();
        Self(temp_path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_workspace() -> (PathBuf, TempDir) {
    let dir = TempDir::new();
    (dir.path().to_path_buf(), dir)
}

fn inner_at(root: PathBuf) -> Arc<Inner> {
    Arc::new(Inner::unsandboxed(vec![root]))
}

#[tokio::test]
async fn write_then_read_round_trip() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner
        .write(Path::new("hello.txt"), b"hello world")
        .await
        .unwrap();
    match inner
        .read(Path::new("hello.txt"), MAX_FILE_BYTES)
        .await
        .unwrap()
    {
        ReadOutput::File(content) => assert_eq!(content, b"hello world"),
        other => panic!("expected file, got {other:?}"),
    }
}

// Where a read may reach is the permission gate's to decide, before the call
// runs (a key asks in Manual and Auto, a read beyond the workspace asks in
// Manual): the tool reads a file outside the workspace as one inside it.
#[tokio::test]
async fn read_reaches_outside_the_workspace() {
    let (root, _g) = temp_workspace();
    let (outside, _g2) = temp_workspace();
    let notes = outside.join("notes.txt");
    std::fs::write(&notes, b"beside the project").unwrap();
    let inner = inner_at(root);
    match inner.read(&notes, MAX_FILE_BYTES).await.unwrap() {
        ReadOutput::File(bytes) => assert_eq!(bytes, b"beside the project"),
        other => panic!("expected file, got {other:?}"),
    }
}

// `~` is the home folder, as the gate reads it: the tool and the gate place
// `~/notes.md` in the same folder, never in a folder named `~` in the project.
#[test]
fn a_tilde_is_the_home_folder() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root.clone());
    let home = capabilities_core::guard_paths::tool_home().expect("a home folder");
    assert_eq!(
        inner.resolve(Path::new("~/notes.md")),
        home.join("notes.md")
    );
    assert_eq!(inner.resolve(Path::new("~")), home);
    // Another user's `~` is a name, as written.
    assert_eq!(
        inner.resolve(Path::new("~them/notes.md")),
        root.join("~them/notes.md")
    );
}

// A folder that is a link out of the workspace is followed: the write lands
// where the disk puts it, which is the place the gate judged on the disk
// (`policy::resolved_on_disk`) before the call ran.
#[cfg(unix)]
#[tokio::test]
async fn a_write_through_a_linked_folder_lands_where_it_leads() {
    let (root, _g) = temp_workspace();
    let (outside, _g2) = temp_workspace();
    std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
    let inner = inner_at(root);
    inner
        .write(Path::new("linked/notes.txt"), b"x")
        .await
        .unwrap();
    assert_eq!(std::fs::read(outside.join("notes.txt")).unwrap(), b"x");
}

// M12: a target file that is itself a symlink out of the workspace is
// rejected rather than silently following the link.
#[cfg(unix)]
#[tokio::test]
async fn write_rejects_symlinked_target_escape() {
    let (root, _g) = temp_workspace();
    let (outside, _g2) = temp_workspace();
    let secret = outside.join("secret.txt");
    std::fs::write(&secret, b"original").unwrap();
    std::os::unix::fs::symlink(&secret, root.join("link.txt")).unwrap();
    let inner = inner_at(root);
    inner
        .write(Path::new("link.txt"), b"tampered")
        .await
        .expect_err("write to a symlink escaping the workspace must be denied");
    assert_eq!(std::fs::read(&secret).unwrap(), b"original");
}

#[tokio::test]
async fn read_directory_lists_entries() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner.write(Path::new("a.txt"), b"").await.unwrap();
    inner.write(Path::new("b.txt"), b"").await.unwrap();
    match inner.read(Path::new("."), MAX_FILE_BYTES).await.unwrap() {
        ReadOutput::Dir(es) => {
            assert!(es.iter().any(|entry| entry == "a.txt"));
            assert!(es.iter().any(|entry| entry == "b.txt"));
        }
        other => panic!("expected dir, got {other:?}"),
    }
}

/// A directory listing still names a nested linked worktree's folder (the
/// walk of a search does not enter it).
#[tokio::test]
async fn read_directory_names_a_linked_worktree_folder() {
    let (root, _g) = temp_workspace();
    std::fs::create_dir_all(root.join("copies/one")).unwrap();
    // The workspace is a repository, and `copies/one` its linked worktree.
    let admin = root.join(".git/worktrees/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", root.join("copies/one/.git").display()),
    )
    .unwrap();
    std::fs::write(
        root.join("copies/one/.git"),
        "gitdir: ../../.git/worktrees/one\n",
    )
    .unwrap();
    let inner = inner_at(root);
    match inner
        .read(Path::new("copies"), MAX_FILE_BYTES)
        .await
        .unwrap()
    {
        ReadOutput::Dir(es) => assert!(es.iter().any(|entry| entry == "one/"), "{es:?}"),
        other => panic!("expected dir, got {other:?}"),
    }
}

/// What the `edit` tool does to a file: read it, plan the replacement, write.
async fn edit(inner: &Inner, path: &Path, old: &str, new: &str) -> SandboxResult<()> {
    let ReadOutput::File(bytes) = inner.read(path, MAX_FILE_BYTES).await? else {
        panic!("not a file");
    };
    inner
        .write(path, plan_edit(bytes, old, new)?.as_bytes())
        .await
}

#[tokio::test]
async fn edit_replaces_unique_occurrence() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner
        .write(Path::new("f.txt"), b"alpha beta gamma")
        .await
        .unwrap();
    edit(&inner, Path::new("f.txt"), "beta", "BETA")
        .await
        .unwrap();
    match inner
        .read(Path::new("f.txt"), MAX_FILE_BYTES)
        .await
        .unwrap()
    {
        ReadOutput::File(content) => assert_eq!(content, b"alpha BETA gamma"),
        other => panic!("expected file, got {other:?}"),
    }
}

#[tokio::test]
async fn edit_rejects_ambiguous() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner.write(Path::new("f.txt"), b"x x x").await.unwrap();
    let err = edit(&inner, Path::new("f.txt"), "x", "y")
        .await
        .unwrap_err();
    assert!(matches!(err, SandboxError::Ambiguous(3)));
}

#[tokio::test]
async fn edit_tolerates_whitespace_differences_when_the_match_is_unique() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let file = "fn f(v: &[i64]) -> i64 {\n    v.iter()\n        .min()\n        .unwrap_or(0)\n}\n";
    inner
        .write(Path::new("f.rs"), file.as_bytes())
        .await
        .unwrap();
    edit(
        &inner,
        Path::new("f.rs"),
        ".min().unwrap_or(0)",
        ".max().unwrap_or(0)",
    )
    .await
    .unwrap();
    match inner.read(Path::new("f.rs"), MAX_FILE_BYTES).await.unwrap() {
        ReadOutput::File(content) => assert_eq!(
            String::from_utf8(content).unwrap(),
            "fn f(v: &[i64]) -> i64 {\n    v.iter()\n        .max().unwrap_or(0)\n}\n"
        ),
        other => panic!("expected file, got {other:?}"),
    }
}

#[test]
fn locate_unique_prefers_the_exact_match_and_reports_ambiguity() {
    use super::edit_plan::locate_unique;
    use super::SandboxError;
    // Exact wins even when the whitespace-free form would also match elsewhere.
    let text = "a  b\na b\n";
    assert_eq!(locate_unique(text, "a b").unwrap(), (5, 8));
    // Ambiguity in the tolerant mode is reported, not resolved to a first hit.
    assert!(matches!(
        locate_unique("x\ny\nx y\nx  y", "x   y"),
        Err(SandboxError::Ambiguous(3))
    ));
    // Whitespace-only needles never match.
    assert!(matches!(
        locate_unique("abc", "  \n "),
        Err(SandboxError::PatternNotFound)
    ));
    // Multi-byte text keeps byte spans honest.
    let text = "let s = \"héllo\";\nlet t = 1;";
    let (start, end) = locate_unique(text, "\"héllo\"; let t").unwrap();
    assert_eq!(&text[start..end], "\"héllo\";\nlet t");
}

#[tokio::test]
async fn edit_rejects_missing_pattern() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner.write(Path::new("f.txt"), b"abc").await.unwrap();
    let err = edit(&inner, Path::new("f.txt"), "z", "y")
        .await
        .unwrap_err();
    assert!(matches!(err, SandboxError::PatternNotFound));
}

/// Whether the session's next command runs in `folder`: what it writes by a
/// relative name lands there, however the shell spells the folder.
async fn runs_in(inner: &Inner, ctx: &CapabilityContext, folder: &Path) -> bool {
    let marker = folder.join("here");
    let _ = std::fs::remove_file(&marker);
    inner
        .bash(ctx, "echo > here", Duration::from_secs(30))
        .await
        .unwrap();
    marker.exists()
}

#[tokio::test]
async fn bash_runs_and_returns_output() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let out = inner
        .bash(&ctx, "echo hi", Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(out.exit_code, 0);
    assert!(out.stdout.contains("hi"));
}

/// What a command starts by name is not taken from the folder it runs in.
#[cfg(windows)]
#[tokio::test]
async fn a_command_searches_no_current_folder_for_programs() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let line = "printenv NoDefaultCurrentDirectoryInExePath";
    let out = inner
        .bash(&ctx, line, Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(out.stdout.trim(), "1");
}

/// A line a command prints is reported while it still runs, whole lines only,
/// and never the wrapper's working-directory line; the result still holds all
/// of the output.
#[tokio::test]
async fn bash_reports_a_line_before_the_command_ends() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let (progress, mut chunks) = capabilities_core::ToolProgress::channel();
    let mut ctx = CapabilityContext::detached();
    ctx.call.progress = Some(progress);
    let command = "echo first; echo oops >&2; sleep 1; printf second";
    let run = tokio::spawn(async move { inner.bash(&ctx, command, Duration::from_secs(30)).await });

    let mut heard = String::new();
    while !heard.contains("first") || !heard.contains("oops") {
        let chunk = tokio::time::timeout(Duration::from_secs(30), chunks.recv())
            .await
            .expect("a line arrives while the command sleeps")
            .expect("the channel stays open while the command runs");
        heard.push_str(&chunk.text);
    }
    assert!(!run.is_finished(), "the command is still running");

    let out = run.await.unwrap().unwrap();
    while let Ok(chunk) = chunks.try_recv() {
        heard.push_str(&chunk.text);
    }
    assert_eq!(out.stdout, "first\nsecond");
    assert!(
        heard.contains("second\n"),
        "the last line comes at the end: {heard:?}"
    );
    assert!(!heard.contains(CWD_MARKER), "{heard:?}");
}

#[tokio::test]
async fn bash_times_out_on_long_command() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let outcome = tokio::time::timeout(
        Duration::from_secs(30),
        inner.bash(&ctx, "sleep 30", Duration::from_millis(150)),
    )
    .await
    .expect("bash timeout cleanup must not hang");
    let err = outcome.unwrap_err();
    assert!(
        matches!(&err, SandboxError::Io(io_error) if io_error.kind() == std::io::ErrorKind::TimedOut)
    );
}

#[tokio::test]
async fn bash_cd_persists_across_calls_internally() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    inner
        .bash(&ctx, "cd nested", Duration::from_secs(30))
        .await
        .unwrap();
    assert!(runs_in(&inner, &ctx, &subdir).await);
}

#[tokio::test]
async fn bash_cd_survives_inner_reinstantiation_for_same_session() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let ctx = CapabilityContext::detached();

    let first = inner_at(root.clone());
    first
        .bash(&ctx, "cd nested", Duration::from_secs(30))
        .await
        .unwrap();

    let rebuilt = inner_at(root);
    assert!(runs_in(&rebuilt, &ctx, &subdir).await);
}

#[tokio::test]
async fn bash_cd_does_not_affect_file_resolution() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let inner = inner_at(root.clone());
    let ctx = CapabilityContext::detached();
    inner
        .bash(&ctx, "cd nested", Duration::from_secs(30))
        .await
        .unwrap();
    inner.write(Path::new("at_root.txt"), b"top").await.unwrap();
    assert!(root.join("at_root.txt").exists());
    assert!(!root.join("nested/at_root.txt").exists());
}

#[tokio::test]
async fn absolute_paths_are_used_as_given() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root.clone());
    let absolute = root.join("explicit.txt");
    inner.write(&absolute, b"yes").await.unwrap();
    assert!(absolute.exists());
}

#[test]
fn normalize_collapses_parent_dirs() {
    assert_eq!(
        normalize_path(Path::new("/a/b/../c")),
        PathBuf::from("/a/c")
    );
    assert_eq!(normalize_path(Path::new("/a/./b")), PathBuf::from("/a/b"));
}

#[tokio::test]
async fn write_summary_flags_a_fragment_over_an_existing_file() {
    use crate::tools::write::run_write;
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let full = (1..=20)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let created = run_write(
        &inner,
        &crate::changes::ChangeRecord::default(),
        "f.rs".into(),
        full.clone(),
    )
    .await;
    assert!(
        created.summary.starts_with("CREATED f.rs (20 lines"),
        "{}",
        created.summary
    );
    let fragment = run_write(
        &inner,
        &crate::changes::ChangeRecord::default(),
        "f.rs".into(),
        "line 1\nline 2\n".into(),
    )
    .await;
    assert!(
        fragment.summary.contains("was 20 lines") && fragment.summary.contains("`edit`"),
        "{}",
        fragment.summary
    );
    let rewrite = run_write(
        &inner,
        &crate::changes::ChangeRecord::default(),
        "f.rs".into(),
        full,
    )
    .await;
    assert!(!rewrite.summary.contains("was"), "{}", rewrite.summary);
}

// The shell child must not see lulu's credentials: a model-run `env` would
// otherwise print every provider/search key into the transcript. Ordinary
// variables still pass through.
#[tokio::test]
async fn bash_child_does_not_inherit_secret_env_vars() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    // Values set in this process only for the duration of the call; no other
    // test in this crate reads these variables.
    let leaked = "lulu-leak-canary-3f9a";
    for variable in config::SECRET_ENV_VARS {
        std::env::set_var(variable, leaked);
    }
    std::env::set_var("LULU_PLAIN_VAR", "visible");
    let out = inner
        .bash(&ctx, "env", Duration::from_secs(30))
        .await
        .unwrap();
    for variable in config::SECRET_ENV_VARS {
        std::env::remove_var(variable);
    }
    std::env::remove_var("LULU_PLAIN_VAR");
    assert_eq!(out.exit_code, 0);
    assert!(
        out.stdout.contains("LULU_PLAIN_VAR=visible"),
        "ordinary variables pass through:\n{}",
        out.stdout
    );
    assert!(
        !out.stdout.contains(leaked),
        "a secret variable reached the child:\n{}",
        out.stdout
    );
    for variable in config::SECRET_ENV_VARS {
        assert!(
            !out.stdout.contains(&format!("{variable}=")),
            "{variable} reached the child"
        );
    }
}

// Where the keyring is off by choice a variable the user allowed a plugin's
// server to read (`secret_env`), and one an HTTP server of theirs takes its
// token from, hold credentials lulu hands on: a model-run `env` must not print
// them. A variable nothing reads stays, and with the keyring in force so
// does every one of them.
#[tokio::test]
async fn bash_child_does_not_inherit_the_variables_a_server_is_read_from() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let (allowed, token, plain) = (
        "LULU_IOTEST_ALLOWED_SOURCE",
        "LULU_IOTEST_GATEWAY_TOKEN",
        "LULU_IOTEST_NOT_READ_BY_ANY_SERVER",
    );
    let mut cfg = config::Config::default();
    capabilities_core::SecretEnv::allow(&mut cfg, "some-plugin/server", allowed);
    cfg.set_capability_config_value(
        "mcp",
        "servers",
        serde_json::json!({"gateway": {
            "transport": "http",
            "url": "https://gateway.example.test/mcp",
            "bearer_token_env": token,
        }}),
    );
    // Names only this test reads, set for the one call.
    for variable in [allowed, token, plain] {
        std::env::set_var(variable, "lulu-leak-canary-7b21");
    }
    let mut seen = Vec::new();
    for in_force in [
        config::KeysInForce::Keyring,
        config::KeysInForce::Env { by_variable: false },
    ] {
        cfg.set_keys_in_force(in_force);
        inner.set_secret_env(cfg.secret_env_vars());
        let out = inner
            .bash(&ctx, "env", Duration::from_secs(30))
            .await
            .unwrap();
        seen.push([allowed, token, plain].map(|name| out.stdout.contains(&format!("{name}="))));
    }
    for variable in [allowed, token, plain] {
        std::env::remove_var(variable);
    }
    assert_eq!(seen[0], [true, true, true], "the keyring is in force");
    assert_eq!(seen[1], [false, false, true], "under env");
}

// A `cd` out of the workspace is not remembered as the shell's home: the
// next call starts where the previous one did.
#[tokio::test]
async fn bash_cd_outside_the_workspace_is_not_remembered() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let inner = inner_at(root.clone());
    let ctx = CapabilityContext::detached();
    inner
        .bash(&ctx, "cd nested", Duration::from_secs(30))
        .await
        .unwrap();
    let escaped = inner
        .bash(&ctx, "cd / && pwd", Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(escaped.stdout.trim(), "/", "the command itself still ran");
    assert!(
        runs_in(&inner, &ctx, &subdir).await,
        "the cwd stays where the last in-workspace cd left it"
    );
    // `..` past the root is treated the same as an absolute escape.
    inner
        .bash(&ctx, "cd ../..", Duration::from_secs(30))
        .await
        .unwrap();
    assert!(runs_in(&inner, &ctx, &subdir).await);
}

/// `HOME` in the model's shell is the home the gate and the file tools read
/// `~` as, not the one Git's wrapper would make.
#[cfg(windows)]
#[tokio::test]
async fn bash_home_is_the_windows_home() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let out = inner
        .bash(&ctx, "cygpath -m \"$HOME\"", Duration::from_secs(30))
        .await
        .unwrap();
    let home = std::env::home_dir().expect("a home folder");
    assert_eq!(
        dunce::canonicalize(out.stdout.trim()).unwrap(),
        dunce::canonicalize(home).unwrap()
    );
}

/// A command that is never run: its environment is what is looked at.
fn unrun_command() -> tokio::process::Command {
    tokio::process::Command::new(capabilities_core::shell_program().expect("a shell"))
}

/// The variables a command's environment removes (`env_remove`), by name.
fn removed_variables(command: &tokio::process::Command) -> Vec<String> {
    command
        .as_std()
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}

// The variable a provider's `api_key_env` names is a credential too: once the
// capability is configured, no `bash` child inherits it, and the static list
// is still scrubbed. Before any config only the static list is. (The command's
// environment is inspected, not the process's: no variable is set here.)
#[test]
fn bash_also_scrubs_the_variables_providers_name() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let mut command = unrun_command();
    inner.scrub_secrets(&mut command);
    assert!(!removed_variables(&command).contains(&"GROQ_KEY".to_string()));

    let mut cfg = config::Config::default();
    cfg.providers.insert(
        config::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(config::BackendProtocol::OpenAi),
            api_key_env: Some("GROQ_KEY".to_string()),
            ..Default::default()
        },
    );
    inner.set_secret_env(cfg.secret_env_vars());
    let mut command = unrun_command();
    inner.scrub_secrets(&mut command);
    let removed = removed_variables(&command);
    assert!(removed.contains(&"GROQ_KEY".to_string()), "{removed:?}");
    for variable in config::SECRET_ENV_VARS {
        assert!(removed.contains(&(*variable).to_string()), "{variable}");
    }
}

// `Capability::configure` is what hands the capability the config's names, so a
// config-driven rebuild keeps them current.
#[test]
fn configure_takes_the_names_from_the_config() {
    use capabilities_core::Capability;
    let (root, _g) = temp_workspace();
    let io = crate::LocalIo::with_workspace(vec![root])
        .unwrap()
        .without_sandbox();
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        config::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(config::BackendProtocol::OpenAi),
            api_key_env: Some("GROQ_KEY".to_string()),
            ..Default::default()
        },
    );
    io.configure(&cfg);
    let mut command = unrun_command();
    io.inner.scrub_secrets(&mut command);
    assert!(removed_variables(&command).contains(&"GROQ_KEY".to_string()));
    // A later config that no longer names it stops scrubbing it.
    io.configure(&config::Config::default());
    let mut command = unrun_command();
    io.inner.scrub_secrets(&mut command);
    assert!(!removed_variables(&command).contains(&"GROQ_KEY".to_string()));
}

// A repository's `api_key_env: PATH` (or a user typing one) must never strip a
// process-essential variable from the shell tool's children: without PATH a shell
// falls back to a default that can end in `.`, the repo root, so the repo's own
// `./rg` would run in place of the real one.
#[test]
fn a_project_naming_path_leaves_it_in_the_childs_environment() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        config::ProviderName::new("Mine").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(config::BackendProtocol::OpenAi),
            // What the user's own file says (invalid: a system variable) ...
            api_key_env: Some("PATH".to_string()),
            // ... and what a project asked for (never honoured).
            project_api_key_env: Some(config::schema::ProjectKeyVariable {
                name: "HOME".to_string(),
                file: None,
            }),
            ..Default::default()
        },
    );
    inner.set_secret_env(cfg.secret_env_vars());
    let mut command = unrun_command();
    inner.scrub_secrets(&mut command);
    let removed = removed_variables(&command);
    for kept in ["PATH", "HOME"] {
        assert!(!removed.contains(&kept.to_string()), "{kept}: {removed:?}");
    }
}

/// A program that never called `capability_io::sandbox::enter()` (this
/// libtest binary) has no launcher: with the sandbox on, a command is refused
/// and does not run, rather than running bare.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[tokio::test]
async fn without_a_launcher_a_command_is_refused_not_run_bare() {
    let dir = tempfile::tempdir().unwrap();
    let inner = Inner::new(vec![dir.path().to_path_buf()]);
    let ctx = CapabilityContext::detached();
    let refused = inner
        .bash(&ctx, "touch ran", Duration::from_secs(30))
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, SandboxError::SandboxUnavailable(refusal) if refusal.why.contains("launcher")),
        "{refused:?}"
    );
    assert!(!dir.path().join("ran").exists());
}

/// A refusal shown as an error is its reason alone: an error's words can
/// reach the model, and the fix is the person's.
#[test]
fn a_refused_command_reads_as_its_reason_without_the_fix() {
    let refused = SandboxError::SandboxUnavailable(Refusal {
        brief: "a few words".to_string(),
        why: "the whole reason".to_string(),
        fix: Some("Run an installed lulu (`cargo install --path clients/cli`).".to_string()),
    });
    assert_eq!(refused.to_string(), "the whole reason");
}
