//! The start-up helpers: the io capability.

use super::*;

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
        let io = project_io(&global, cwd).expect("an io capability");
        agent::capabilities_core::Provided::of(io.as_ref())
            .take::<agent::capabilities_core::WorkspaceDirs>()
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
