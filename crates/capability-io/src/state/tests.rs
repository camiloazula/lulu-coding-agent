use super::*;
use std::sync::Arc;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let mut p = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        p.push(format!("lulu-sandbox-test-{pid}-{nanos}-{seq}"));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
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
    Arc::new(Inner {
        workspace: vec![root],
    })
}

#[tokio::test]
async fn write_then_read_round_trip() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner
        .write(Path::new("hello.txt"), b"hello world")
        .await
        .unwrap();
    match inner.read(Path::new("hello.txt")).await.unwrap() {
        ReadOutput::File(b) => assert_eq!(b, b"hello world"),
        ReadOutput::Dir(_) => panic!("expected file"),
    }
}

// Reads are confined to the workspace, exactly like the search tools: an
// existing file outside the workspace is refused, not returned. This is
// what lets `read` auto-allow (never prompt) without becoming an
// exfiltration hole.
#[tokio::test]
async fn read_is_confined_to_workspace() {
    let (root, _g) = temp_workspace();
    let (outside, _g2) = temp_workspace();
    let secret = outside.join("secret.txt");
    std::fs::write(&secret, b"top secret").unwrap();
    let inner = inner_at(root);
    inner
        .read(&secret)
        .await
        .expect_err("read outside the workspace must be denied");
}

// M12: a symlinked path component pointing outside the workspace must not
// let the atomic rename publish bytes outside the sandbox.
#[cfg(unix)]
#[tokio::test]
async fn write_rejects_symlinked_dir_escape() {
    let (root, _g) = temp_workspace();
    let (outside, _g2) = temp_workspace();
    // `<root>/escape` -> `<outside>` (a real directory outside the sandbox).
    std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
    let inner = inner_at(root);
    let err = inner
        .write(Path::new("escape/pwned.txt"), b"x")
        .await
        .expect_err("write through a symlinked dir escape must be denied");
    assert!(matches!(err, SandboxError::Io(_)));
    // Nothing was written into the out-of-workspace directory.
    assert!(!outside.join("pwned.txt").exists());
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
    match inner.read(Path::new(".")).await.unwrap() {
        ReadOutput::Dir(es) => {
            assert!(es.iter().any(|e| e == "a.txt"));
            assert!(es.iter().any(|e| e == "b.txt"));
        }
        ReadOutput::File(_) => panic!("expected dir"),
    }
}

#[tokio::test]
async fn edit_replaces_unique_occurrence() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner
        .write(Path::new("f.txt"), b"alpha beta gamma")
        .await
        .unwrap();
    inner
        .edit(Path::new("f.txt"), "beta", "BETA")
        .await
        .unwrap();
    match inner.read(Path::new("f.txt")).await.unwrap() {
        ReadOutput::File(b) => assert_eq!(b, b"alpha BETA gamma"),
        ReadOutput::Dir(_) => panic!("expected file"),
    }
}

#[tokio::test]
async fn edit_rejects_ambiguous() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner.write(Path::new("f.txt"), b"x x x").await.unwrap();
    let err = inner.edit(Path::new("f.txt"), "x", "y").await.unwrap_err();
    assert!(matches!(err, SandboxError::Ambiguous(3)));
}

#[tokio::test]
async fn edit_rejects_missing_pattern() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner.write(Path::new("f.txt"), b"abc").await.unwrap();
    let err = inner.edit(Path::new("f.txt"), "z", "y").await.unwrap_err();
    assert!(matches!(err, SandboxError::PatternNotFound));
}

#[tokio::test]
async fn bash_runs_and_returns_output() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let out = inner
        .bash(&ctx, "echo hi", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(out.exit_code, 0);
    assert!(out.stdout.contains("hi"));
}

#[tokio::test]
async fn bash_times_out_on_long_command() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    let err = inner
        .bash(&ctx, "sleep 30", Duration::from_millis(150))
        .await
        .unwrap_err();
    assert!(matches!(err, SandboxError::Timeout(_)));
}

#[tokio::test]
async fn bash_cd_persists_across_calls_internally() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    inner
        .bash(&ctx, "cd nested", Duration::from_secs(5))
        .await
        .unwrap();
    let out = inner
        .bash(&ctx, "pwd", Duration::from_secs(5))
        .await
        .unwrap();
    let normalized_subdir = normalize_path(&subdir);
    assert!(out.stdout.contains(normalized_subdir.to_str().unwrap()));
}

#[tokio::test]
async fn bash_cd_survives_inner_reinstantiation_for_same_session() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let ctx = CapabilityContext::detached();

    let first = inner_at(root.clone());
    first
        .bash(&ctx, "cd nested", Duration::from_secs(5))
        .await
        .unwrap();

    let rebuilt = inner_at(root);
    let out = rebuilt
        .bash(&ctx, "pwd", Duration::from_secs(5))
        .await
        .unwrap();
    let normalized_subdir = normalize_path(&subdir);
    assert!(out.stdout.contains(normalized_subdir.to_str().unwrap()));
}

#[tokio::test]
async fn bash_cd_does_not_affect_file_resolution() {
    let (root, _g) = temp_workspace();
    let subdir = root.join("nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let inner = inner_at(root.clone());
    let ctx = CapabilityContext::detached();
    inner
        .bash(&ctx, "cd nested", Duration::from_secs(5))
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
