//! The start-up helpers: the raw stream sink, the boot notices and the io capability.

use super::*;

#[test]
fn raw_stream_capture_is_wired_only_when_opted_in() {
    assert!(raw_stream_sink(&agent::config::LoggerSettings::default()).is_none());
    let on = agent::config::LoggerSettings {
        capture_raw_streams: Some(true),
        ..Default::default()
    };
    assert!(raw_stream_sink(&on).is_some());
}

#[test]
fn boot_notices_leave_main_without_terminal_controls() {
    let notices = clean_notices(vec![
        "/tmp/a\x1b]0;x\x07b/.lulu/config.yaml sets telemetry.enabled".to_string(),
        "plain notice".to_string(),
    ]);
    assert_eq!(
        notices,
        [
            "/tmp/a]0;xb/.lulu/config.yaml sets telemetry.enabled",
            "plain notice"
        ]
    );
}

/// The io capability works in the start folder's project: the folder
/// first, then the project's other sources; a folder no entry names
/// works alone, as before projects.
#[test]
fn the_io_capability_works_in_the_start_folders_sources() {
    let (primary, source) = (
        tempfile::tempdir().expect("a primary"),
        tempfile::tempdir().expect("a source"),
    );
    let mut global = agent::Config::default();
    global.projects.push(agent::config::ProjectConfig {
        name: "lulu".to_string(),
        folders: vec![primary.path().to_path_buf(), source.path().to_path_buf()],
        guides: None,
    });
    let dirs = |cwd: &std::path::Path| {
        project_io(&global, cwd)
            .expect("an io capability")
            .workspace_dirs()
            .expect("io names its folders")
    };
    assert_eq!(
        dirs(primary.path()),
        [primary.path().to_path_buf(), source.path().to_path_buf()]
    );
    let alone = tempfile::tempdir().expect("a folder with no project");
    assert_eq!(dirs(alone.path()), [alone.path().to_path_buf()]);
    assert_eq!(
        dirs(source.path()),
        [source.path().to_path_buf()],
        "another project's source finds nothing"
    );
}
