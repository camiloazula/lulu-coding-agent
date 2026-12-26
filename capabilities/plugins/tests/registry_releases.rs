//! `lulu plugin add <name>` from a registry that is a local git repository:
//! the pinned commit is what is installed, and what the registry does not
//! vouch for is refused with nothing installed.
#![expect(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]

mod agreed;
#[expect(dead_code, reason = "each test target uses its own part of it")]
mod registry_repo;

use capability_plugins::install::{self, AddReport, InstallError, InstallRecord, Origin, Pending};
use capability_plugins::ops::Place;
use capability_plugins::sheet::{self, Entry};
use capability_plugins::{switch_key, Scope, Source};
use config::{Config, Profile, StorageDirs};
use registry_repo::Registry;
use serde_json::json;

async fn add(registry: &Registry, name: &str) -> Result<AddReport, InstallError> {
    agreed::install(install::PrepareRequest {
        source: &Source::Name {
            name: name.to_owned(),
            tag: None,
        },
        registry: &registry.address(),
        roots: &registry.roots,
        scope: Scope::Global,
        force: false,
        sandbox: None,
        pins: &std::collections::HashMap::new(),
    })
    .await
}

/// `alpha` 0.1.0, listed, committed and tagged; its commit.
fn released() -> (Registry, String) {
    let registry = Registry::new();
    registry.plugin("alpha", "0.1.0");
    registry.file("alpha/note", "released");
    registry.index(&json!({"alpha": {"versions": ["0.1.0"]}}));
    let commit = registry.commit();
    registry.tag("alpha/v0.1.0");
    (registry, commit)
}

fn installed_note(registry: &Registry) -> Option<String> {
    std::fs::read_to_string(registry.home.join("plugins/alpha/note")).ok()
}

#[tokio::test]
async fn the_pinned_commit_is_installed_though_its_tag_and_branch_moved() {
    let (registry, commit) = released();
    registry.pins(&json!({"alpha": {"0.1.0": commit}}));
    registry.file("alpha/note", "moved");
    registry.commit();
    registry.tag("alpha/v0.1.0");

    add(&registry, "alpha").await.unwrap();
    assert_eq!(installed_note(&registry).as_deref(), Some("released"));
}

#[tokio::test]
async fn a_registry_without_pins_installs_the_release_tag() {
    let (registry, _) = released();
    registry.file("alpha/note", "after the tag");
    registry.commit();

    add(&registry, "alpha").await.unwrap();
    assert_eq!(installed_note(&registry).as_deref(), Some("released"));
}

#[tokio::test]
async fn a_pin_to_another_versions_commit_installs_nothing() {
    let (registry, old) = released();
    registry.plugin("alpha", "0.2.0");
    registry.index(&json!({"alpha": {"versions": ["0.2.0", "0.1.0"]}}));
    registry.pins(&json!({"alpha": {"0.2.0": old}}));
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "alpha 0.2.0 was asked for, and the plugin.json fetched says 0.1.0: nothing was installed"
    );
    assert_eq!(installed_note(&registry), None);
}

#[tokio::test]
async fn a_listed_release_with_no_pin_is_not_installed_from_its_tag() {
    let (registry, _) = released();
    registry.pins(&json!({}));
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert!(error
        .to_string()
        .starts_with("the registry lists alpha 0.1.0"));
    assert_eq!(installed_note(&registry), None);
}

#[tokio::test]
async fn a_broken_pins_file_is_an_error_and_not_a_fall_back_to_the_tag() {
    let (registry, _) = released();
    registry.file("pins.json", "{");
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert!(
        error.to_string().starts_with("pins.json is not a list"),
        "{error}"
    );
    assert_eq!(installed_note(&registry), None);
}

#[tokio::test]
async fn a_listed_repository_over_an_unchecked_transport_is_refused() {
    let (registry, _) = released();
    registry.index(&json!({"alpha": {"repository": "git://example.com/a.git"}}));
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert!(
        error.to_string().contains("which is fetched over git"),
        "{error}"
    );
    assert_eq!(installed_note(&registry), None);
}

/// The row the sheet shows of `alpha`.
fn row(registry: &Registry) -> Entry {
    let entries = sheet::entries_in(&Config::default(), &registry.roots);
    sheet::find(&entries, "alpha").cloned().unwrap()
}

#[tokio::test]
async fn an_install_is_recorded_shown_and_forgotten_with_its_folder() {
    let (registry, commit) = released();
    registry.pins(&json!({"alpha": {"0.1.0": commit}}));
    registry.commit();
    add(&registry, "alpha").await.unwrap();

    let folder = registry.home.join("plugins").join("alpha");
    let installs = &registry.roots.installs_root;
    let record = InstallRecord::read(installs, &switch_key(&folder)).unwrap();
    assert_eq!(
        record.origin,
        Origin::Registry {
            registry: registry.address(),
            name: "alpha".to_owned()
        }
    );
    assert_eq!(record.commit.as_deref(), Some(commit.as_str()));
    assert_eq!(record.version.as_deref(), Some("0.1.0"));
    assert_eq!(record.subdir.as_deref(), Some("alpha"));
    assert_eq!(
        Some(record.content_hash),
        capability_plugins::content_hash(&folder)
    );
    let words = format!(
        "{}#alpha · 0.1.0 · commit {}",
        registry.address(),
        &commit[..12]
    );
    assert_eq!(row(&registry).from_words(), words);
    let listing = sheet::listing(&[row(&registry)], "");
    assert!(listing.contains(&format!("from: {words}")), "{listing}");

    std::fs::write(folder.join("note"), "edited by hand").unwrap();
    assert_eq!(
        row(&registry).from_words(),
        format!("{words} · changed since it was installed")
    );

    let config = Config::default();
    let place = Place {
        config: &config,
        home: StorageDirs::at(&registry.home),
        profile: Profile::Off,
        workspace_dirs: std::slice::from_ref(&registry.work),
        skill_names: None,
    };
    Pending::of("alpha", &place)
        .unwrap()
        .confirm(&place, &registry.roots, false)
        .unwrap();
    assert!(!InstallRecord::path(installs, &switch_key(&folder)).exists());
}

#[tokio::test]
async fn a_folder_copied_is_recorded_as_a_folder() {
    let (registry, _) = released();
    let source = registry.repo.join("alpha");
    agreed::install(install::PrepareRequest {
        source: &Source::Path(source.clone()),
        registry: &registry.address(),
        roots: &registry.roots,
        scope: Scope::Project,
        force: false,
        sandbox: None,
        pins: &std::collections::HashMap::new(),
    })
    .await
    .unwrap();

    let folder = registry.work.join(".lulu").join("plugins").join("alpha");
    // A project plugin's record is in the home, where no repository ships one.
    let record = InstallRecord::read(&registry.roots.installs_root, &switch_key(&folder)).unwrap();
    assert_eq!(record.commit, None);
    let real = dunce::canonicalize(source).unwrap();
    assert_eq!(
        row(&registry).from_words(),
        format!("{} (a folder, copied)", real.display())
    );
}
