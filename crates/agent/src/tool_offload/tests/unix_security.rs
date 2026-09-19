use super::*;
use tempfile::TempDir;

#[cfg(unix)]
#[tokio::test]
async fn symlinked_cache_component_is_rejected() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    symlink(outside.path(), workspace.path().join(".lulu")).unwrap();
    let input = "x".repeat(OFFLOAD_THRESHOLD + 1);
    let out = offload_if_large_to(
        workspace.path(),
        "call-link-dir",
        "bash",
        input.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;

    assert_eq!(out, input);
    assert!(!outside.path().join("tool-cache").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_spill_and_manifest_targets_are_not_followed() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let cache = workspace
        .path()
        .join(spill::cache_subdir("test-session").unwrap());
    std::fs::create_dir_all(&cache).unwrap();

    let spill_victim = outside.path().join("spill-victim.txt");
    std::fs::write(&spill_victim, "KEEP SPILL").unwrap();
    symlink(
        &spill_victim,
        cache.join(spill_filename("test-run", "call-link-file")),
    )
    .unwrap();
    let input = "x".repeat(OFFLOAD_THRESHOLD + 1);
    let out = offload_if_large_to(
        workspace.path(),
        "call-link-file",
        "bash",
        input.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_eq!(out, input);
    assert_eq!(
        std::fs::read_to_string(&spill_victim).unwrap(),
        "KEEP SPILL"
    );

    let manifest_victim = outside.path().join("manifest-victim.txt");
    let max_manifest_bytes =
        spill::manifest_write_options(std::time::Duration::from_millis(250)).max_bytes;
    let original = "M".repeat(max_manifest_bytes as usize + 1);
    std::fs::write(&manifest_victim, &original).unwrap();
    let session_root = workspace
        .path()
        .join(spill::session_root("test-session").unwrap());
    symlink(&manifest_victim, session_root.join("manifest.jsonl")).unwrap();
    let _ = offload_if_large_to(
        workspace.path(),
        "call-safe",
        "bash",
        "y".repeat(OFFLOAD_THRESHOLD + 1),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_eq!(std::fs::read_to_string(&manifest_victim).unwrap(), original);
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_artifacts_component_is_rejected() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let session_root = workspace
        .path()
        .join(spill::session_root("test-session").unwrap());
    std::fs::create_dir_all(&session_root).unwrap();
    symlink(outside.path(), session_root.join("artifacts")).unwrap();
    let answer = "report ".repeat(OFFLOAD_THRESHOLD);

    assert!(
        spill_deliverable_to(workspace.path(), &answer, OFFLOAD_THRESHOLD)
            .await
            .is_none()
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_manifest_lock_is_not_followed() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let session_root = workspace
        .path()
        .join(spill::session_root("test-session").unwrap());
    std::fs::create_dir_all(&session_root).unwrap();
    let victim = outside.path().join("lock-victim.txt");
    std::fs::write(&victim, "KEEP LOCK").unwrap();
    symlink(&victim, session_root.join("manifest.lock")).unwrap();

    let _ = offload_if_large_to(
        workspace.path(),
        "call-lock-link",
        "bash",
        "z".repeat(OFFLOAD_THRESHOLD + 1),
        OFFLOAD_THRESHOLD,
    )
    .await;

    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "KEEP LOCK");
    assert!(!session_root.join("manifest.jsonl").exists());
}
