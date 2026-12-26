//! The install record: written, read back, and what reads as no record.

use tempfile::TempDir;

use super::*;

const COMMIT: &str = "98b9d7a3c991cdff360b146cdb2f7b0fe23e8f59";

fn record() -> InstallRecord {
    InstallRecord {
        plugin: "/home/me/.lulu/plugins/lulu-chrome".to_owned(),
        installed_at: 1,
        origin: Origin::Registry {
            registry: "https://github.com/me/plugins.git".to_owned(),
            name: "lulu-chrome".to_owned(),
        },
        url: Some("https://github.com/me/plugins.git".to_owned()),
        subdir: Some("lulu-chrome".to_owned()),
        requested: None,
        commit: Some(COMMIT.to_owned()),
        version: Some("0.4.0".to_owned()),
        content_hash: "aa".to_owned(),
    }
}

#[test]
fn a_record_is_read_back_by_its_own_plugin_only() {
    let root = TempDir::new().unwrap();
    let record = record();
    record.write(root.path()).unwrap();
    assert_eq!(
        InstallRecord::read(root.path(), &record.plugin),
        Some(record.clone())
    );
    // The file of one plugin, read as another's.
    let other = InstallRecord::path(root.path(), "other");
    std::fs::copy(InstallRecord::path(root.path(), &record.plugin), other).unwrap();
    assert_eq!(InstallRecord::read(root.path(), "other"), None);
    InstallRecord::forget(root.path(), &record.plugin);
    assert_eq!(InstallRecord::read(root.path(), &record.plugin), None);
}

#[test]
fn what_is_not_a_whole_record_reads_as_none() {
    let root = TempDir::new().unwrap();
    let file = InstallRecord::path(root.path(), &record().plugin);
    let kept = |text: &str| {
        std::fs::write(&file, text).unwrap();
        InstallRecord::read(root.path(), &record().plugin)
    };
    assert_eq!(kept("not json"), None);
    for commit in ["main", "98b9d7a3c991", ""] {
        let odd = InstallRecord {
            commit: Some(commit.to_owned()),
            ..record()
        };
        assert_eq!(
            kept(&serde_json::to_string(&odd).unwrap()),
            None,
            "{commit}"
        );
    }
    let large = InstallRecord {
        content_hash: "a".repeat(70 * 1024),
        ..record()
    };
    assert_eq!(kept(&serde_json::to_string(&large).unwrap()), None);
}

#[cfg(unix)]
#[test]
fn a_linked_record_reads_as_none() {
    let root = TempDir::new().unwrap();
    let elsewhere = root.path().join("elsewhere");
    std::fs::write(&elsewhere, serde_json::to_string(&record()).unwrap()).unwrap();
    let file = InstallRecord::path(root.path(), &record().plugin);
    std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
    assert_eq!(InstallRecord::read(root.path(), &record().plugin), None);
}

#[test]
fn an_origin_is_said_by_where_the_bytes_came_from() {
    let registry = "https://github.com/me/plugins.git";
    let listed = Origin::Registry {
        registry: registry.to_owned(),
        name: "a".to_owned(),
    };
    assert_eq!(listed.words(Some(registry), Some("a")), "me/plugins#a");
    // A repository the registry names elsewhere is said too.
    assert_eq!(
        listed.words(Some("https://elsewhere.com/me/plugins.git"), Some("b")),
        "me/plugins#a (repository https://elsewhere.com/me/plugins.git#b)"
    );
    assert_eq!(
        Origin::Repository.words(Some("git@github.com:me/x.git"), None),
        "me/x"
    );
    let folder = Origin::Folder {
        path: PathBuf::from("/tmp/x\u{1b}[31m"),
    };
    assert_eq!(
        folder.words(None, None),
        "/tmp/x\u{fffd}[31m (a folder, copied)"
    );
}
