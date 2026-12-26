//! The content hash people's trust pins hold: it must not change.

use tempfile::TempDir;

use super::*;

/// A folder of every kind of entry: a file, a folder, a file in it, an empty
/// folder and a link.
#[test]
fn the_content_hash_of_a_folder_is_what_it_always_was() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("plugin.json"), "{}").unwrap();
    std::fs::create_dir_all(dir.path().join("a/empty")).unwrap();
    std::fs::write(dir.path().join("a/note"), "note\n").unwrap();
    std::os::unix::fs::symlink("plugin.json", dir.path().join("link")).unwrap();
    assert_eq!(
        content_hash(dir.path()).as_deref(),
        Some("f920ac857073167989be9b25defec149cc1e10015bfcbbd3d8915d809a08951d")
    );
}
